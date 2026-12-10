use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use anyhow::Result;

use crate::repository::IgnorePolicy;
use crate::{AdapterMode, AdapterRequest, Analysis, FACT_SCHEMA_VERSION, FactHeader};

use super::contract::Facts;
use super::model::Context;
use super::{
    dataflow, dependencies, discovery, extractor, parser, semantic_facts, semantic_outcomes,
};

pub(crate) fn analyze(repo: &Path, request: &AdapterRequest) -> Result<Analysis> {
    let policy = IgnorePolicy::load(repo)?;
    let phase = crate::perf::start();
    let metadata = discovery::load_metadata(repo, &policy)?;
    if let Some(phase) = phase {
        crate::perf::emit(
            "rust.metadata",
            phase.elapsed(),
            &[("projects", metadata.len() as u64)],
        );
    }
    let repository = discovery::repository_identity(repo, &metadata);
    let phase = crate::perf::start();
    let sources = parser::parse_sources(
        repo,
        &policy,
        request.workers,
        request.shards,
        request.merge_fan_in,
    )?;
    if let Some(phase) = phase {
        crate::perf::emit(
            "rust.parse",
            phase.elapsed(),
            &[("files", sources.len() as u64)],
        );
    }
    let incremental = request.mode == AdapterMode::Incremental;
    let mut context = Context {
        workers: request.workers.min(request.shards).max(1),
        incremental,
        repo: repo.to_path_buf(),
        repository: repository.clone(),
        sources,
        facts: Facts::new(),
        crates: Vec::new(),
        modules: BTreeMap::new(),
        symbols: BTreeMap::new(),
        short_names: BTreeMap::new(),
        types: BTreeMap::new(),
        traits: BTreeMap::new(),
        macros: BTreeMap::new(),
        constructors: BTreeMap::new(),
        constructor_types: BTreeMap::new(),
        type_aliases: BTreeMap::new(),
        value_types: BTreeMap::new(),
        type_qn_by_id: BTreeMap::new(),
        trait_qn_by_id: BTreeMap::new(),
        function_qn_by_id: BTreeMap::new(),
        functions: BTreeMap::new(),
        methods: Vec::new(),
        method_index: BTreeMap::new(),
        trait_method_index: BTreeMap::new(),
        trait_method_ids: Default::default(),
        type_traits: BTreeMap::new(),
        fields: BTreeMap::new(),
        field_ids: BTreeMap::new(),
        pending_impls: Vec::new(),
        pending_imports: Vec::new(),
        imports: BTreeMap::new(),
        closure_ids: BTreeMap::new(),
        propagated_parameters: BTreeMap::new(),
        propagated_captures: BTreeMap::new(),
        return_values: BTreeMap::new(),
        processed: HashSet::new(),
    };

    let phase = crate::perf::start();
    discovery::add_repository_and_files(&mut context);
    discovery::add_crates(&mut context, &metadata);
    if !incremental {
        dependencies::add_dependencies(&mut context, &metadata);
    }
    if let Some(phase) = phase {
        crate::perf::emit("rust.discovery", phase.elapsed(), &[]);
    }
    let phase = crate::perf::start();
    extractor::extract(&mut context);
    let effective_changed = incremental.then(|| {
        close_changed_files(
            &context.facts,
            &request.changed_files,
            &request.removed_files,
        )
    });
    super::relationships::finalize_semantic(&mut context, effective_changed.as_ref());
    if let Some(phase) = phase {
        crate::perf::emit(
            "rust.extract",
            phase.elapsed(),
            &[("functions", context.functions.len() as u64)],
        );
    }
    let phase = crate::perf::start();
    semantic_facts::emit(&mut context, effective_changed.as_ref());
    if let Some(phase) = phase {
        crate::perf::emit("rust.semantic_facts", phase.elapsed(), &[]);
    }
    let phase = crate::perf::start();
    semantic_outcomes::emit(&mut context, effective_changed.as_ref());
    if let Some(phase) = phase {
        crate::perf::emit("rust.semantic_outcomes", phase.elapsed(), &[]);
    }
    let phase = crate::perf::start();
    dataflow::emit(&mut context, effective_changed.as_ref());
    if let Some(phase) = phase {
        crate::perf::emit("rust.dataflow", phase.elapsed(), &[]);
    }

    Ok(Analysis::new(
        FactHeader {
            adapter_version: super::ADAPTER_VERSION.into(),
            changed_files: effective_changed.map(|files| files.into_iter().collect()),
            language: "rust".into(),
            mode: incremental.then(|| "incremental".into()),
            record: "lexicon".into(),
            removed_files: incremental.then(|| normalized(&request.removed_files)),
            repository,
            schema_version: FACT_SCHEMA_VERSION,
            shared_complete: incremental.then_some(true),
        },
        context.facts.into_records(),
    ))
}

fn close_changed_files(facts: &Facts, changed: &[String], removed: &[String]) -> BTreeSet<String> {
    let removed_set: BTreeSet<String> = normalized(removed).into_iter().collect();
    let mut allowed: BTreeSet<String> = normalized(changed).into_iter().collect();
    let mut node_owners: BTreeMap<&str, &str> = BTreeMap::new();
    for node in facts.nodes.values() {
        let owner = node
            .owner
            .as_deref()
            .or_else(|| node.span.as_ref().map(|span| span.path.as_str()))
            .or_else(|| (node.kind == "file").then_some(node.path.as_str()));
        if let Some(owner) = owner {
            node_owners.insert(node.id.as_str(), owner);
        }
    }
    loop {
        let mut added = Vec::new();
        for edge in facts.edges.values() {
            let direct = edge
                .owner
                .as_deref()
                .or_else(|| edge.span.as_ref().map(|span| span.path.as_str()));
            let retained = direct
                .or_else(|| node_owners.get(edge.source.as_str()).copied())
                .is_none_or(|owner| allowed.contains(owner));
            if retained
                && let Some(&source_owner) = node_owners.get(edge.source.as_str())
                && !allowed.contains(source_owner)
                && !removed_set.contains(source_owner)
            {
                added.push(source_owner.to_owned());
            }
        }
        for item in facts.unresolved.values() {
            let direct = item
                .owner
                .as_deref()
                .or_else(|| item.span.as_ref().map(|span| span.path.as_str()));
            let retained = direct
                .or_else(|| node_owners.get(item.source.as_str()).copied())
                .is_none_or(|owner| allowed.contains(owner));
            if retained
                && let Some(&source_owner) = node_owners.get(item.source.as_str())
                && !allowed.contains(source_owner)
                && !removed_set.contains(source_owner)
            {
                added.push(source_owner.to_owned());
            }
        }
        if added.is_empty() {
            break;
        }
        allowed.extend(added);
    }
    allowed
}

fn normalized(paths: &[String]) -> Vec<String> {
    let mut values = paths
        .iter()
        .map(|path| path.replace('\\', "/"))
        .collect::<Vec<_>>();
    values.sort();
    values.dedup();
    values
}
