use super::ast::{Ast, ParsedSource};
use crate::adapters::rust::model::{Context, FunctionInfo, ValueSet};
use crate::adapters::rust::resolve::{
    clean_path, resolve_qns, resolve_trait_ids, resolve_type_ids,
};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

thread_local! {
    static TYPE_PARSER: RefCell<Option<tree_sitter::Parser>> = const { RefCell::new(None) };
    static TYPE_SHAPE_CACHE: RefCell<HashMap<String, Rc<TypeShape>>> = RefCell::new(HashMap::new());
}

#[derive(Clone)]
pub(crate) enum TypeShape {
    Unknown,
    Builtin,
    Callable,
    Reference(Box<TypeShape>),
    Container(Box<TypeShape>),
    Pointer(Box<TypeShape>),
    Tuple(Vec<TypeShape>),
    Bounds(Vec<String>),
    Path(String, Vec<TypeShape>),
}
fn lower(node: Ast<'_>) -> TypeShape {
    match node.kind() {
        "reference_type" | "parenthesized_type" => node
            .field("type")
            .or_else(|| node.children().next())
            .map(|n| TypeShape::Reference(Box::new(lower(n))))
            .unwrap_or(TypeShape::Unknown),
        "array_type" => node
            .field("element")
            .map(|n| TypeShape::Container(Box::new(lower(n))))
            .unwrap_or(TypeShape::Unknown),
        "pointer_type" => node
            .field("type")
            .map(|n| TypeShape::Pointer(Box::new(lower(n))))
            .unwrap_or(TypeShape::Unknown),
        "tuple_type" if !node.tokens().any(|token| token.text() == ",") => node
            .children()
            .next()
            .map(|n| TypeShape::Reference(Box::new(lower(n))))
            .unwrap_or(TypeShape::Unknown),
        "tuple_type" | "unit_type" => TypeShape::Tuple(node.children().map(lower).collect()),
        "function_type" if node.field("trait").is_none() => TypeShape::Callable,
        "never_type" => TypeShape::Builtin,
        "abstract_type" | "dynamic_type" | "bounded_type" => {
            fn bounds(node: Ast<'_>, out: &mut Vec<String>) {
                match node.kind() {
                    "abstract_type" | "dynamic_type" => {
                        if let Some(t) = node.field("trait") {
                            bounds(t, out);
                        }
                    }
                    "bounded_type" => {
                        for c in node.children() {
                            bounds(c, out);
                        }
                    }
                    "lifetime" | "removed_trait_bound" => {}
                    _ => out.push(node.normalized()),
                }
            }
            let mut values = Vec::new();
            bounds(node, &mut values);
            TypeShape::Bounds(values)
        }
        "generic_type"
        | "type_identifier"
        | "scoped_type_identifier"
        | "primitive_type"
        | "identifier"
        | "scoped_identifier" => {
            let mut args = Vec::new();
            fn collect_args(node: Ast<'_>, out: &mut Vec<TypeShape>) {
                if node.kind() == "type_arguments" {
                    for c in node.children() {
                        if !matches!(
                            c.kind(),
                            "lifetime"
                                | "type_binding"
                                | "trait_bounds"
                                | "block"
                                | "integer_literal"
                                | "boolean_literal"
                                | "char_literal"
                                | "string_literal"
                        ) {
                            out.push(lower(c));
                        }
                    }
                } else {
                    for c in node.children() {
                        collect_args(c, out);
                    }
                }
            }
            collect_args(node, &mut args);
            TypeShape::Path(node.normalized(), args)
        }
        _ => TypeShape::Unknown,
    }
}
fn parse_type(text: &str) -> TypeShape {
    let source = format!("type __Lexicon = {text};");
    let tree = TYPE_PARSER.with(|cell| {
        let mut slot = cell.borrow_mut();
        let parser = slot.get_or_insert_with(|| {
            let mut parser = tree_sitter::Parser::new();
            let _ = parser.set_language(&tree_sitter_rust::LANGUAGE.into());
            parser
        });
        parser.parse(&source, None)
    });
    let Some(tree) = tree else {
        return TypeShape::Unknown;
    };
    if tree.root_node().has_error() {
        return TypeShape::Unknown;
    }
    let parsed = ParsedSource::new(source, tree);
    lower_type_item(parsed.root())
}
fn lower_type_item(root: Ast<'_>) -> TypeShape {
    root.children()
        .next()
        .and_then(|n| n.field("type"))
        .map(lower)
        .unwrap_or(TypeShape::Unknown)
}

pub(crate) fn value_from_type(context: &Context, text: &str, function: &FunctionInfo) -> ValueSet {
    value_from_type_inner(context, text, function, &mut BTreeSet::new())
}
fn value_from_type_inner(
    context: &Context,
    text: &str,
    function: &FunctionInfo,
    aliases: &mut BTreeSet<String>,
) -> ValueSet {
    let shape = TYPE_SHAPE_CACHE.with(|cache| {
        if let Some(existing) = cache.borrow().get(text) {
            return Rc::clone(existing);
        }
        let parsed = Rc::new(parse_type(text));
        cache
            .borrow_mut()
            .insert(text.to_owned(), Rc::clone(&parsed));
        parsed
    });
    value_from_shape(context, &shape, function, aliases)
}
fn value_from_shape(
    context: &Context,
    value: &TypeShape,
    function: &FunctionInfo,
    aliases: &mut BTreeSet<String>,
) -> ValueSet {
    match value {
        TypeShape::Unknown => ValueSet {
            unknown: true,
            ..Default::default()
        },
        TypeShape::Builtin => ValueSet {
            builtin: true,
            ..Default::default()
        },
        TypeShape::Callable => ValueSet {
            dynamic_callable: true,
            unknown: true,
            ..Default::default()
        },
        TypeShape::Reference(inner) => value_from_shape(context, inner, function, aliases),
        TypeShape::Container(inner) | TypeShape::Pointer(inner) => {
            let inner = value_from_shape(context, inner, function, aliases);
            ValueSet {
                contained_types: inner.types.union(&inner.contained_types).cloned().collect(),
                dynamic_callable: matches!(value, TypeShape::Container(_))
                    && inner.dynamic_callable,
                contained_values: vec![inner],
                builtin: true,
                ..Default::default()
            }
        }
        TypeShape::Tuple(items) => {
            let mut result = ValueSet {
                builtin: true,
                ..Default::default()
            };
            for item in items {
                let inner = value_from_shape(context, item, function, aliases);
                result
                    .contained_types
                    .extend(inner.types.iter().chain(&inner.contained_types).cloned());
                result.callables.extend(inner.callables.iter().cloned());
                result.dynamic_callable |= inner.dynamic_callable;
                result.external |= inner.external;
                result.tuple_elements.push(inner);
            }
            result
        }
        TypeShape::Bounds(bounds) => {
            let mut result = ValueSet::default();
            for bound in bounds {
                result
                    .traits
                    .extend(resolve_trait_ids(context, bound, function));
                result.dynamic_callable |= bound.contains("Fn");
            }
            result.unknown = result.traits.is_empty();
            result
        }
        TypeShape::Path(text, args) => {
            if let Some(bounds) = function.generic_bounds.get(text) {
                let mut result = ValueSet {
                    dynamic_callable: bounds.iter().any(|b| b.contains("Fn")),
                    ..Default::default()
                };
                for bound in bounds {
                    result
                        .traits
                        .extend(resolve_trait_ids(context, bound, function));
                }
                result.unknown = result.traits.is_empty();
                return result;
            }
            let mut result = ValueSet::default();
            result
                .types
                .extend(resolve_type_ids(context, text, function));
            for arg in args {
                let inner = value_from_shape(context, arg, function, aliases);
                result
                    .contained_types
                    .extend(inner.types.iter().chain(&inner.contained_types).cloned());
                result.callables.extend(inner.callables.iter().cloned());
                result.dynamic_callable |= inner.dynamic_callable;
                result.contained_values.push(inner);
            }
            if result.types.is_empty() {
                if let Some(qn) = resolve_qns(context, text, function)
                    .into_iter()
                    .find(|qn| context.type_aliases.contains_key(qn))
                {
                    if !aliases.insert(qn.clone()) {
                        return ValueSet {
                            unknown: true,
                            ..Default::default()
                        };
                    }
                    let value = value_from_type_inner(
                        context,
                        &context.type_aliases[&qn],
                        function,
                        aliases,
                    );
                    aliases.remove(&qn);
                    return value;
                }
                result.builtin = is_builtin_path(context, text, function);
                result.external = !result.builtin && is_external_path(context, text, function);
                result.unknown = !result.builtin && !result.external;
            }
            result
        }
    }
}

pub(crate) fn is_builtin_path(context: &Context, raw: &str, function: &FunctionInfo) -> bool {
    let path = clean_path(raw);
    let root = path.split("::").next().unwrap_or_default();
    if matches!(
        root,
        "std"
            | "core"
            | "alloc"
            | "proc_macro"
            | "test"
            | "bool"
            | "char"
            | "str"
            | "String"
            | "Vec"
            | "Option"
            | "Result"
            | "Box"
            | "usize"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "f32"
            | "f64"
    ) {
        return true;
    }
    context
        .imports
        .get(&function.module_qn)
        .is_some_and(|scope| scope.builtin_aliases.contains(root))
}

pub(crate) fn is_external_path(context: &Context, raw: &str, function: &FunctionInfo) -> bool {
    let path = clean_path(raw);
    let root = path.split("::").next().unwrap_or_default();
    if is_builtin_path(context, raw, function) {
        return false;
    }
    if context
        .crates
        .iter()
        .find(|item| item.qn == function.crate_qn)
        .is_some_and(|item| item.external_crates.contains(root))
    {
        return true;
    }
    context
        .imports
        .get(&function.module_qn)
        .is_some_and(|scope| scope.external_aliases.contains(root))
}
