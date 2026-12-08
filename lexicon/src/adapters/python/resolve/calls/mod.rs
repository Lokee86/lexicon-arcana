mod annotation;
mod callback_values;
mod callbacks;
mod dispatch;
mod expression;
mod hierarchy;
mod parameter_flow;
mod scope;

use std::collections::{BTreeSet, HashMap, HashSet};

use rustpython_parser::ast;

use super::super::facts::Facts;
use super::super::model::CallInfo;
use super::super::source::dotted;
use super::bindings::BindingResolver;
use super::shapes::TypeShape;

pub fn resolve_calls(facts: &mut Facts) {
    let calls = std::mem::take(&mut facts.calls);
    let resolutions = {
        let mut resolver = Resolver::new(facts, &calls);
        calls
            .iter()
            .map(|call| resolver.resolve_call(call))
            .collect::<Vec<_>>()
    };

    for (call, (targets, reason)) in calls.iter().zip(resolutions) {
        if targets.len() == 1 {
            let target = targets.first().expect("single call target");
            facts.add_edge(&call.owner_id, target, "calls", call.span.clone(), None);
        } else if !targets.is_empty() {
            let attributes = Some(serde_json::json!({"candidate_count": targets.len()}));
            for target in targets {
                facts.add_edge(
                    &call.owner_id,
                    &target,
                    "possible-calls",
                    call.span.clone(),
                    attributes.clone(),
                );
            }
        } else {
            facts.add_unresolved(
                &call.owner_id,
                "calls",
                &call.expression,
                &reason,
                call.span.clone(),
                dotted(&call.callee),
            );
        }
    }
    facts.calls = calls;
}

#[derive(Default)]
struct Indexes {
    assignments: HashMap<(String, String), Vec<usize>>,
    loops: HashMap<(String, String), Vec<usize>>,
    imports: HashMap<(String, String), Vec<usize>>,
    field_assignments: HashMap<(String, String), Vec<usize>>,
    direct_class_fields: HashMap<(String, String), Vec<usize>>,
}

impl Indexes {
    fn build(facts: &Facts) -> Self {
        let mut value = Self::default();
        for (index, assignment) in facts.local_assignments.iter().enumerate() {
            value
                .assignments
                .entry((assignment.scope_id.clone(), assignment.name.clone()))
                .or_default()
                .push(index);
            if let Some(class) = &assignment.class_qname {
                if assignment.direct_class_field {
                    value
                        .direct_class_fields
                        .entry((class.clone(), assignment.name.clone()))
                        .or_default()
                        .push(index);
                }
                if let Some((owner, field)) = assignment.name.split_once('.')
                    && matches!(owner, "self" | "cls")
                {
                    value
                        .field_assignments
                        .entry((class.clone(), field.to_owned()))
                        .or_default()
                        .push(index);
                }
            }
        }
        for values in value.assignments.values_mut() {
            values.sort_by_key(|index| facts.local_assignments[*index].start);
        }
        for (index, binding) in facts.loop_bindings.iter().enumerate() {
            value
                .loops
                .entry((binding.scope_id.clone(), binding.name.clone()))
                .or_default()
                .push(index);
        }
        for values in value.loops.values_mut() {
            values.sort_by_key(|index| facts.loop_bindings[*index].start);
        }
        for (index, info) in facts.imports.iter().enumerate() {
            if let Some(binding) = &info.binding {
                value
                    .imports
                    .entry((info.owner_id.clone(), binding.clone()))
                    .or_default()
                    .push(index);
            }
        }
        value
    }
}

struct Resolver<'a> {
    facts: &'a Facts,
    calls: &'a [CallInfo],
    bindings: BindingResolver,
    indexes: Indexes,
    return_cache: HashMap<String, TypeShape>,
    return_active: HashSet<String>,
    parameter_cache: HashMap<(String, String), TypeShape>,
    parameter_active: HashSet<(String, String)>,
    field_cache: HashMap<(String, String), TypeShape>,
    base_cache: HashMap<String, Vec<String>>,
    mro_cache: HashMap<String, Vec<String>>,
    descendant_cache: HashMap<String, BTreeSet<String>>,
    children_by_base: Option<HashMap<String, Vec<String>>>,
    decorator_argument_shapes: HashMap<(String, String), TypeShape>,
    effective_targets: HashMap<String, BTreeSet<String>>,
    direct_callers: HashMap<String, Vec<usize>>,
}

impl<'a> Resolver<'a> {
    fn new(facts: &'a Facts, calls: &'a [CallInfo]) -> Self {
        let mut value = Self {
            facts,
            calls,
            bindings: BindingResolver::new(facts),
            indexes: Indexes::build(facts),
            return_cache: HashMap::new(),
            return_active: HashSet::new(),
            parameter_cache: HashMap::new(),
            parameter_active: HashSet::new(),
            field_cache: HashMap::new(),
            base_cache: HashMap::new(),
            mro_cache: HashMap::new(),
            descendant_cache: HashMap::new(),
            children_by_base: None,
            decorator_argument_shapes: HashMap::new(),
            effective_targets: HashMap::new(),
            direct_callers: HashMap::new(),
        };
        value.index_decorators();
        value.return_cache.clear();
        value.parameter_cache.clear();
        value.direct_callers = value.index_direct_callers();
        value
    }

    fn resolve_call(&mut self, call: &CallInfo) -> (BTreeSet<String>, String) {
        let reference = dotted(&call.callee);
        if matches!(
            reference.as_deref(),
            Some("importlib.import_module" | "import_module" | "__import__")
        ) {
            return (BTreeSet::new(), "dynamic-target".into());
        }
        if let ast::Expr::Call(callee) = &call.callee
            && dotted(&callee.func).as_deref() == Some("getattr")
            && !matches!(
                callee.args.get(1),
                Some(ast::Expr::Constant(value)) if matches!(value.value, ast::Constant::Str(_))
            )
        {
            return (BTreeSet::new(), "dynamic-target".into());
        }
        self.callable_targets(
            &call.callee,
            &call.module_name,
            call.class_qname.as_deref(),
            Some(&call.scope_id),
            u32::from(call.expression_node.range.start()),
            &mut BTreeSet::new(),
        )
    }

    fn kind(&self, id: &str) -> Option<&str> {
        self.facts.nodes.get(id).map(|node| node.kind.as_str())
    }

    fn effective_target_ids(&self, id: &str) -> BTreeSet<String> {
        self.effective_targets
            .get(id)
            .cloned()
            .unwrap_or_else(|| BTreeSet::from([id.to_owned()]))
    }

    fn shape_for_reference(&self, id: Option<String>) -> TypeShape {
        let Some(id) = id else {
            return TypeShape::default();
        };
        match self.kind(&id) {
            Some("type" | "interface" | "trait") => {
                TypeShape::direct(id.clone()).merge(TypeShape::callable(id))
            }
            Some("function" | "method") => TypeShape {
                callables: self.effective_target_ids(&id),
                ..TypeShape::default()
            },
            _ => TypeShape::default(),
        }
    }

    fn reference(
        &mut self,
        module: &str,
        class_qname: Option<&str>,
        reference: Option<&str>,
        scope: Option<&str>,
    ) -> (Option<String>, String) {
        self.bindings
            .resolve_reference(self.facts, module, class_qname, reference, scope)
    }
}
