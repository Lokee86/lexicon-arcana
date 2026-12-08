use super::ast::Span;
use crate::adapters::rust::model::Context;
use crate::adapters::rust::paths::span_value;
use std::collections::BTreeSet;

pub(crate) fn finalize_structure(context: &mut Context) {
    let phase = crate::perf::start();
    super::resolve::index_symbols(context);
    if let Some(phase) = phase {
        crate::perf::emit("rust.index_symbols", phase.elapsed(), &[]);
    }
    let phase = crate::perf::start();
    crate::adapters::rust::imports::resolve_all(context);
    if let Some(phase) = phase {
        crate::perf::emit("rust.imports", phase.elapsed(), &[]);
    }
    let phase = crate::perf::start();
    crate::adapters::rust::implementations::finalize(context);
    if let Some(phase) = phase {
        crate::perf::emit("rust.implementations", phase.elapsed(), &[]);
    }
}

pub(crate) fn finalize_semantic(context: &mut Context, emit_files: Option<&BTreeSet<String>>) {
    let phase = crate::perf::start();
    crate::adapters::rust::semantic::analyze(context, emit_files);
    if let Some(phase) = phase {
        crate::perf::emit("rust.semantic", phase.elapsed(), &[]);
    }
}

pub(crate) fn define_and_contain(
    context: &mut Context,
    owner: &str,
    target: &str,
    span: Span,
    path: &str,
) {
    let span = span_value(span, path);
    context
        .facts
        .add_edge(owner, target, "contains", span.clone());
    context.facts.add_edge(owner, target, "defines", span);
}
