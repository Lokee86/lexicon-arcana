use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::contract::stable_id;
use super::items::{self, ModuleScope};
use super::model::{Context, CrateContext};
use super::paths::{relative_path, span_value};

pub(crate) fn extract(context: &mut Context) {
    let crates = context.crates.clone();
    let mut active = HashSet::new();
    for crate_context in &crates {
        if context.sources.contains_key(&crate_context.root) {
            process_file(
                context,
                &crate_context.root,
                &crate_context.node_id,
                &crate_context.qn,
                crate_context,
                true,
                &mut active,
            );
        }
    }
    let processed: HashSet<_> = context.processed.iter().map(|(path, _)| path).collect();
    let remaining: Vec<PathBuf> = context
        .sources
        .keys()
        .filter(|path| !processed.contains(path))
        .cloned()
        .collect();
    for path in remaining {
        if let Some(crate_context) = crates
            .iter()
            .filter(|candidate| path.starts_with(&candidate.package_root))
            .max_by_key(|candidate| candidate.package_root.as_os_str().len())
        {
            process_file(
                context,
                &path,
                &crate_context.node_id,
                &crate_context.qn,
                crate_context,
                false,
                &mut active,
            );
        } else {
            context.facts.add_unresolved(
                &stable_id("rust", "repository", &context.repository),
                "contains",
                &relative_path(&context.repo, &path),
                "unsupported-form",
                None,
            );
        }
    }
    crate::adapters::rust::relationships::finalize_structure(context);
}

pub(crate) fn process_file(
    context: &mut Context,
    path: &Path,
    owner: &str,
    module: &str,
    crate_context: &CrateContext,
    directory_is_parent: bool,
    active: &mut HashSet<PathBuf>,
) {
    if active.contains(path) {
        context.facts.add_unresolved(
            owner,
            "contains",
            &relative_path(&context.repo, path),
            "unsupported-form",
            None,
        );
        return;
    }
    if !context
        .processed
        .insert((path.to_path_buf(), module.to_string()))
    {
        return;
    }
    let Some(source) = context.sources.get(path).cloned() else {
        if !context.incremental {
            context.facts.add_unresolved(
                owner,
                "contains",
                &relative_path(&context.repo, path),
                "missing-target",
                None,
            );
        }
        return;
    };
    let file_id = stable_id("rust", "file", &source.relative);
    context.facts.add_edge(owner, &file_id, "contains", None);
    let root = source.syntax.root();
    if root.has_error() {
        context.facts.add_unresolved(
            &file_id,
            "contains",
            "Rust syntax could not be fully parsed",
            "unsupported-form",
            span_value(root.span(), &source.relative),
        );
    }
    active.insert(path.to_owned());
    items::process_items(
        context,
        root,
        &file_id,
        module,
        &ModuleScope::for_file(&source, crate_context, directory_is_parent),
        active,
    );
    active.remove(path);
}
