use crate::adapters::rust::ast::Ast;
use crate::adapters::rust::model::{Context, FunctionInfo};
use crate::adapters::rust::paths::span_value;
use crate::adapters::rust::resolve;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn emit(context: &mut Context, emit_files: Option<&BTreeSet<String>>) {
    let functions: Vec<FunctionInfo> = context
        .functions
        .values()
        .filter(|function| emit_files.is_none_or(|allowed| allowed.contains(&function.source_path)))
        .cloned()
        .collect();
    for function in functions {
        emit_function(context, &function);
    }
}

fn emit_function(context: &mut Context, function: &FunctionInfo) {
    let mut symbols = BTreeMap::new();
    for parameter in &function.parameters {
        if parameter.name == "_" {
            continue;
        }
        let qn = format!("{}::parameter::{}", function.qn, parameter.name);
        let id = context.facts.add_node(
            "rust",
            "parameter",
            &qn,
            &parameter.name,
            &function.source_path,
            &qn,
            None,
            None,
            BTreeMap::new(),
        );
        context.facts.add_edge(&function.id, &id, "defines", None);
        symbols.insert(parameter.name.clone(), id);
    }

    let module_prefix = format!("{}::", function.module_qn);
    for (qualified_name, id) in context.symbols.range(module_prefix.clone()..) {
        if !qualified_name.starts_with(&module_prefix) {
            break;
        }
        if context.value_types.contains_key(qualified_name)
            && let Some(name) = qualified_name.rsplit("::").next()
        {
            symbols
                .entry(name.to_string())
                .or_insert_with(|| id.clone());
        }
    }

    let self_type = function.self_type.as_deref().and_then(|text| {
        resolve::resolve_type_ids(context, text, function)
            .into_iter()
            .next()
    });
    let mut visitor = DataflowVisitor {
        context,
        function,
        scopes: vec![symbols],
        self_type,
    };
    visitor.visit(function.body.node());
}

struct DataflowVisitor<'a> {
    context: &'a mut Context,
    function: &'a FunctionInfo,
    scopes: Vec<BTreeMap<String, String>>,
    self_type: Option<String>,
}

impl DataflowVisitor<'_> {
    fn span(&self, node: Ast<'_>) -> Option<serde_json::Value> {
        span_value(node.span(), &self.function.source_path)
    }

    fn resolve(&self, name: &str) -> Option<String> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
    }

    fn read(&mut self, id: &str, node: Ast<'_>) {
        let span = self.span(node);
        self.context
            .facts
            .add_dataflow_edge(&self.function.id, id, "reads", span);
    }

    fn write(&mut self, id: &str, node: Ast<'_>) {
        let span = self.span(node);
        self.context
            .facts
            .add_dataflow_edge(&self.function.id, id, "writes", span);
    }

    fn bind_pattern(&mut self, pattern: Ast<'_>) {
        match pattern.kind() {
            "identifier" | "shorthand_field_identifier" => {
                let name = pattern.text().to_string();
                if name == "_" {
                    return;
                }
                let qn = format!(
                    "{}::local::{}::{}",
                    self.function.qn,
                    self.scopes.len(),
                    name
                );
                let mut location = pattern.span();
                if let Some(qualifier) = pattern
                    .parent()
                    .filter(|parent| matches!(parent.kind(), "mut_pattern" | "ref_pattern"))
                    .or_else(|| {
                        pattern
                            .previous_named_sibling()
                            .filter(|node| node.kind() == "mutable_specifier")
                    })
                {
                    location.start = qualifier.span().start;
                }
                let span = span_value(location, &self.function.source_path);
                let id = self.context.facts.add_node(
                    "rust",
                    "variable",
                    &qn,
                    &name,
                    &self.function.source_path,
                    &qn,
                    None,
                    span.clone(),
                    BTreeMap::new(),
                );
                self.context
                    .facts
                    .add_edge(&self.function.id, &id, "defines", span.clone());
                self.context
                    .facts
                    .add_dataflow_edge(&self.function.id, &id, "writes", span);
                self.scopes.last_mut().unwrap().insert(name, id);
            }
            "typed_pattern" => {
                if let Some(inner) = pattern.field("pattern") {
                    self.bind_pattern(inner);
                }
            }
            "mut_pattern" | "ref_pattern" | "reference_pattern" | "captured_pattern"
            | "tuple_pattern" | "slice_pattern" => {
                for child in pattern.children() {
                    self.bind_pattern(child);
                }
            }
            "tuple_struct_pattern" => {
                for child in pattern
                    .children()
                    .filter(|child| child.field_name() != Some("type"))
                {
                    self.bind_pattern(child);
                }
            }
            "struct_pattern" => {
                for field in pattern
                    .children()
                    .filter(|child| child.kind() == "field_pattern")
                {
                    if let Some(value) = field.field("pattern") {
                        self.bind_pattern(value);
                    } else if let Some(name) = field
                        .field("name")
                        .filter(|name| name.kind() == "shorthand_field_identifier")
                    {
                        self.bind_pattern(name);
                    }
                }
                for rest in pattern
                    .children()
                    .filter(|child| child.kind() == "remaining_field_pattern")
                {
                    for child in rest.children() {
                        self.bind_pattern(child);
                    }
                }
            }
            "or_pattern" => {
                if let Some(first) = pattern.children().next() {
                    self.bind_pattern(first);
                }
            }
            _ => {}
        }
    }

    fn field_type_qn(&self, field: Ast<'_>) -> Option<String> {
        let base = field.field("value")?;
        let type_id = match base.kind() {
            "identifier" => {
                let name = base.text();
                if name == "self" {
                    self.self_type.clone()
                } else {
                    self.function
                        .parameters
                        .iter()
                        .find(|parameter| parameter.name == name)
                        .and_then(|parameter| parameter.type_text.as_deref())
                        .and_then(|type_text| {
                            resolve::resolve_type_ids(self.context, type_text, self.function)
                                .into_iter()
                                .next()
                        })
                }
            }
            "self" => self.self_type.clone(),
            _ => None,
        }?;
        self.context.type_qn_by_id.get(&type_id).cloned()
    }

    fn field_edge(&mut self, field: Ast<'_>, relation: &str) {
        let Some(type_qn) = self.field_type_qn(field) else {
            return;
        };
        let Some(member) = field.field("field") else {
            return;
        };
        let name = member.text().to_string();
        if let Some(id) = self.context.field_ids.get(&(type_qn, name)).cloned() {
            let span = self.span(field);
            self.context
                .facts
                .add_dataflow_edge(&self.function.id, &id, relation, span);
        }
    }

    fn target(&mut self, expression: Ast<'_>, compound: bool) {
        match expression.kind() {
            "identifier" | "self" => {
                if let Some(id) = self.resolve(expression.text()) {
                    if compound {
                        self.read(&id, expression);
                    }
                    self.write(&id, expression);
                }
            }
            "field_expression" => {
                if let Some(base) = expression.field("value") {
                    self.visit(base);
                }
                if compound {
                    self.field_edge(expression, "reads");
                }
                self.field_edge(expression, "writes");
            }
            _ => self.visit(expression),
        }
    }

    fn visit_block(&mut self, block: Ast<'_>) {
        self.scopes.push(BTreeMap::new());
        for statement in block.children() {
            self.visit(statement);
        }
        self.scopes.pop();
    }

    fn visit_local(&mut self, local: Ast<'_>) {
        if let Some(value) = local.field("value") {
            self.visit(value);
        }
        if let Some(alternative) = local.field("alternative") {
            self.visit(alternative);
        }
        if let Some(pattern) = local.field("pattern") {
            self.bind_pattern(pattern);
        }
    }

    fn visit(&mut self, expression: Ast<'_>) {
        match expression.kind() {
            "block" => self.visit_block(expression),
            "let_declaration" => self.visit_local(expression),
            "assignment_expression" => {
                if let Some(right) = expression.field("right") {
                    self.visit(right);
                }
                if let Some(left) = expression.field("left") {
                    self.target(left, false);
                }
            }
            "compound_assignment_expr" | "compound_assignment_expression" => {
                if let Some(left) = expression.field("left") {
                    self.target(left, true);
                }
                if let Some(right) = expression.field("right") {
                    self.visit(right);
                }
            }
            "call_expression" => {
                if let Some(callee) = expression.field("function") {
                    let callable = if callee.kind() == "generic_function" {
                        callee.field("function").unwrap_or(callee)
                    } else {
                        callee
                    };
                    if callable.kind() == "field_expression" {
                        if let Some(receiver) = callable.field("value") {
                            self.visit(receiver);
                        }
                    } else {
                        self.visit(callee);
                    }
                }
                if let Some(arguments) = expression.field("arguments") {
                    for argument in arguments.children() {
                        self.visit(argument);
                    }
                }
            }
            "field_expression" => {
                if let Some(base) = expression.field("value") {
                    self.visit(base);
                }
                self.field_edge(expression, "reads");
            }
            "macro_invocation" | "token_tree" => {}
            "identifier" | "self" => {
                if let Some(id) = self.resolve(expression.text()) {
                    self.read(&id, expression);
                }
            }
            "scoped_identifier" | "scoped_type_identifier" | "type_identifier" => {}
            "closure_expression" => {
                if let Some(body) = expression.field("body") {
                    self.visit(body);
                }
            }
            "match_arm" => {
                if let Some(guard) = expression
                    .field("pattern")
                    .and_then(|pattern| pattern.field("condition"))
                {
                    self.visit(guard);
                }
                if let Some(value) = expression.field("value") {
                    self.visit(value);
                }
            }
            "let_condition" => {
                if let Some(value) = expression.field("value") {
                    self.visit(value);
                }
            }
            "for_expression" => {
                if let Some(value) = expression.field("value") {
                    self.visit(value);
                }
                if let Some(body) = expression.field("body") {
                    self.visit(body);
                }
            }
            "function_item" | "struct_item" | "enum_item" | "trait_item" | "impl_item"
            | "type_item" | "const_item" | "static_item" => {}
            _ => {
                for child in expression.children() {
                    if matches!(child.field_name(), Some("type" | "pattern" | "parameters")) {
                        continue;
                    }
                    self.visit(child);
                }
            }
        }
    }
}
