use super::ast::{Ast, Span};
use crate::adapters::rust::model::{Context, SourceFile};
use crate::adapters::rust::paths::{span_start, span_value};
use std::collections::{BTreeMap, BTreeSet};

struct Operation {
    span: Span,
    consumed: bool,
}

pub(crate) fn emit(context: &mut Context, emit_files: Option<&BTreeSet<String>>) {
    let proven_spans = proven_fallible_call_spans(context);
    if proven_spans.is_empty() {
        return;
    }
    let sources: Vec<SourceFile> = context
        .sources
        .values()
        .filter(|source| emit_files.is_none_or(|allowed| allowed.contains(&source.relative)))
        .cloned()
        .collect();
    for source in sources {
        if crate::adapters::rust::semantic_facts::is_generated_semantic_source(&source) {
            continue;
        }
        let mut collector = OutcomeCollector {
            path: &source.relative,
            proven_spans: &proven_spans,
            operations: Vec::new(),
        };
        collector.visit(source.syntax.root());
        for operation in collector.operations {
            emit_operation(context, &source, operation);
        }
    }
}

fn proven_fallible_call_spans(context: &Context) -> BTreeSet<String> {
    let fallible_ids: BTreeSet<_> = context
        .functions
        .values()
        .filter(|function| function.return_type.as_deref().is_some_and(is_result_type))
        .map(|function| function.id.as_str())
        .collect();
    context
        .facts
        .edges
        .values()
        .filter_map(|edge| {
            if edge.relation != "calls" || !fallible_ids.contains(edge.target.as_str()) {
                return None;
            }
            edge.span
                .as_ref()
                .and_then(|span| serde_json::to_string(span).ok())
        })
        .collect()
}

fn is_result_type(value: &str) -> bool {
    let compact = value.replace(' ', "");
    compact.starts_with("Result<") || compact.contains("::Result<")
}

fn emit_operation(context: &mut Context, source: &SourceFile, operation: Operation) {
    let (line, column) = span_start(operation.span);
    let identity = format!(
        "@semantic/outcome-operation/rust/{}:{line}:{column}",
        source.relative
    );
    let operation_span = span_value(operation.span, &source.relative);
    let operation_id = context.facts.add_node(
        "rust",
        "protocol",
        &identity,
        "outcome-operation:rust:fallible",
        &source.relative,
        &identity,
        None,
        operation_span.clone(),
        BTreeMap::new(),
    );
    if !operation.consumed {
        return;
    }
    let action_identity = format!("{identity}/consume:{line}:{column}");
    let action_id = context.facts.add_node(
        "rust",
        "protocol",
        &action_identity,
        "outcome-action:consume",
        &source.relative,
        &action_identity,
        None,
        operation_span.clone(),
        BTreeMap::new(),
    );
    context
        .facts
        .add_edge(&operation_id, &action_id, "contains", operation_span);
}

struct OutcomeCollector<'a> {
    path: &'a str,
    proven_spans: &'a BTreeSet<String>,
    operations: Vec<Operation>,
}

impl OutcomeCollector<'_> {
    fn is_fallible_span(&self, span: Span) -> bool {
        span_value(span, self.path)
            .map(|value| self.proven_spans.contains(&value.to_string()))
            .unwrap_or(false)
    }
}

impl OutcomeCollector<'_> {
    fn visit(&mut self, node: Ast<'_>) {
        if node.kind() == "call_expression" && self.is_fallible_span(node.span()) {
            let consumed = !node.parent().is_some_and(|parent| {
                parent.kind() == "expression_statement"
                    && parent.tokens().any(|token| token.text() == ";")
            });
            self.operations.push(Operation {
                span: node.span(),
                consumed,
            });
        }
        for child in node.children() {
            self.visit(child);
        }
    }
}
