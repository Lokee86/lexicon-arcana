use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::config::ANALYSIS_CONFIG_ID;
use crate::repository::SourceState;
use crate::{AdapterHost, Analysis, LanguageEntry, SnapshotManifest, Store, build_analysis_scope};

use super::analysis_run::{request_for_plan, retry_full, run_analysis};
use super::execution::execution_plan_from_counts;
use super::sources::{language_present, language_sources, selected_sources};
use super::{
    AnalysisPlan, ExecutionBudget, LanguageResult, ScanExecutionError, assemble_manifest,
    execution_plan,
};

pub(crate) fn execute_analysis_plans_with_state(
    store: &Store,
    host: &AdapterHost,
    source_root: &Path,
    temporary_root: &Path,
    manifest: SnapshotManifest,
    plans: &[AnalysisPlan],
    source_state: Option<&SourceState>,
) -> Result<(SnapshotManifest, Vec<Analysis>), ScanExecutionError> {
    fs::create_dir_all(temporary_root)?;
    let exec_plan_started = crate::perf::start();
    let prepared = plans
        .iter()
        .map(|plan| {
            let execution = if plan.full
                && let Some(state) = source_state
            {
                let hashes = state.language_hashes(&plan.language);
                let bytes = hashes.values().map(|(_, size)| *size).sum();
                execution_plan_from_counts(plan, hashes.len(), bytes)
            } else {
                execution_plan(source_root, plan)?
            };
            Ok::<_, std::io::Error>((plan.clone(), execution))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(started) = exec_plan_started {
        crate::perf::emit(
            "scan.execution_plan",
            started.elapsed(),
            &[("plans", prepared.len() as u64)],
        );
    }
    let capacity = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    let budget = ExecutionBudget::new(capacity);

    let results = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(prepared.len());
        for (plan, execution) in prepared {
            let previous = &manifest;
            let budget = &budget;
            handles.push(scope.spawn(move || {
                let _permit = budget.acquire(execution.reserved_weight);
                execute_plan(
                    store,
                    host,
                    source_root,
                    temporary_root,
                    previous,
                    &plan,
                    &execution,
                    source_state,
                )
            }));
        }
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .map_err(|_| ScanExecutionError::new("analysis worker panicked"))?
            })
            .collect::<Result<Vec<_>, _>>()
    })?;

    let mut language_results = Vec::with_capacity(results.len());
    let mut deferred_drops = Vec::new();
    for (result, deferred) in results {
        language_results.push(result);
        deferred_drops.extend(deferred);
    }
    let manifest =
        assemble_manifest(manifest, language_results).map_err(ScanExecutionError::from)?;
    Ok((manifest, deferred_drops))
}

pub fn execute_analysis_plans(
    store: &Store,
    host: &AdapterHost,
    source_root: &Path,
    temporary_root: &Path,
    manifest: SnapshotManifest,
    plans: &[AnalysisPlan],
) -> Result<SnapshotManifest, ScanExecutionError> {
    let (manifest, deferred) = execute_analysis_plans_with_state(
        store,
        host,
        source_root,
        temporary_root,
        manifest,
        plans,
        None,
    )?;
    drop(deferred);
    Ok(manifest)
}

#[allow(clippy::too_many_arguments)]
fn execute_plan(
    store: &Store,
    host: &AdapterHost,
    source_root: &Path,
    temporary_root: &Path,
    manifest: &SnapshotManifest,
    plan: &AnalysisPlan,
    execution: &super::ExecutionPlan,
    source_state: Option<&SourceState>,
) -> Result<(LanguageResult, Vec<Analysis>), ScanExecutionError> {
    if !plan.known_present && !language_present(source_root, &plan.language)? {
        return Ok((
            LanguageResult {
                language: plan.language.clone(),
                entry: None,
            },
            Vec::new(),
        ));
    }

    let scope_started = crate::perf::start();
    let repository = if plan.full {
        source_root.to_path_buf()
    } else {
        let mut context: BTreeSet<String> = plan.context_files.iter().cloned().collect();
        if plan.language == "python" && !plan.changed_files.is_empty() {
            context.extend(super::python_scope::changed_context(
                source_root,
                &plan.changed_files,
            )?);
        }
        let context = context.into_iter().collect::<Vec<_>>();
        build_analysis_scope(
            source_root,
            &temporary_root.join("scopes"),
            &plan.language,
            &context,
        )?
    };
    if let Some(scope_started) = scope_started {
        crate::perf::emit(
            "scan.scope_construction",
            scope_started.elapsed(),
            &[
                ("full", u64::from(plan.full)),
                ("context_files", plan.context_files.len() as u64),
            ],
        );
    }
    let request = request_for_plan(plan, execution, repository);

    let (entry, deferred) = if plan.full {
        let analysis = run_analysis(host, &request)?;
        let entry = apply_full(
            store,
            host,
            source_root,
            &plan.language,
            &analysis,
            source_state,
        )?;
        (entry, vec![analysis])
    } else {
        execute_incremental(
            store,
            host,
            source_root,
            manifest,
            plan,
            &request,
            source_state,
        )?
    };
    Ok((
        LanguageResult {
            language: plan.language.clone(),
            entry: Some(entry),
        },
        deferred,
    ))
}

fn execute_incremental(
    store: &Store,
    host: &AdapterHost,
    source_root: &Path,
    manifest: &SnapshotManifest,
    plan: &AnalysisPlan,
    request: &crate::AdapterRequest,
    source_state: Option<&SourceState>,
) -> Result<(LanguageEntry, Vec<Analysis>), ScanExecutionError> {
    let analysis = match run_analysis(host, request) {
        Ok(analysis) => analysis,
        Err(scoped) => {
            if crate::perf::enabled() {
                eprintln!(
                    "[lexicon-perf] scoped_fallback language={} reason={scoped}",
                    request.language
                );
            }
            let full = retry_full(host, request, source_root, Some(&scoped))?;
            let entry = apply_full(
                store,
                host,
                source_root,
                &plan.language,
                &full,
                source_state,
            )?;
            return Ok((entry, vec![full]));
        }
    };
    if !analysis.is_incremental() {
        drop(analysis);
        let full = retry_full(host, request, source_root, None)?;
        let entry = apply_full(
            store,
            host,
            source_root,
            &plan.language,
            &full,
            source_state,
        )?;
        return Ok((entry, vec![full]));
    }
    let effective_changed: Vec<String> = analysis
        .header
        .changed_files
        .clone()
        .unwrap_or_else(|| plan.changed_files.clone());
    if store.requires_full_analysis(&plan.language, &effective_changed, &analysis)? {
        drop(analysis);
        let full = retry_full(host, request, source_root, None)?;
        let entry = apply_full(
            store,
            host,
            source_root,
            &plan.language,
            &full,
            source_state,
        )?;
        return Ok((entry, vec![full]));
    }
    let Some(previous) = manifest.language(&plan.language) else {
        drop(analysis);
        let full = retry_full(host, request, source_root, None)?;
        let entry = apply_full(
            store,
            host,
            source_root,
            &plan.language,
            &full,
            source_state,
        )?;
        return Ok((entry, vec![full]));
    };
    let fingerprint = host.fingerprint(&plan.language)?;
    let sources = selected_sources(source_root, &effective_changed)?;
    let storage_started = if plan.language == "go" {
        crate::perf::start()
    } else {
        None
    };
    let replace_shared = analysis.header.shared_complete.unwrap_or(false);
    let materialize_started = crate::perf::start();
    let result = store.build_incremental_language(
        previous,
        &analysis,
        &sources,
        ANALYSIS_CONFIG_ID,
        &fingerprint,
        &effective_changed,
        &plan.removed_files,
        replace_shared,
    );
    if let Some(materialize_started) = materialize_started {
        crate::perf::emit(
            "scan.materialize_incremental",
            materialize_started.elapsed(),
            &[
                ("changed_files", effective_changed.len() as u64),
                ("removed_files", plan.removed_files.len() as u64),
                ("shared_replacement", u64::from(replace_shared)),
                ("failed", u64::from(result.is_err())),
            ],
        );
    }
    if let Some(storage_started) = storage_started {
        crate::perf::emit(
            "go.final_serialization_storage",
            storage_started.elapsed(),
            &[("final_fact_count", analysis.records.len() as u64)],
        );
    }
    match result {
        Err(crate::StorageError::UnsafeIndexDelta(_)) => {
            drop(analysis);
            let full = retry_full(host, request, source_root, None)?;
            let entry = apply_full(
                store,
                host,
                source_root,
                &plan.language,
                &full,
                source_state,
            )?;
            Ok((entry, vec![full]))
        }
        other => other
            .map(|entry| (entry, vec![analysis]))
            .map_err(ScanExecutionError::from),
    }
}

fn apply_full(
    store: &Store,
    host: &AdapterHost,
    source_root: &Path,
    language: &str,
    analysis: &Analysis,
    source_state: Option<&SourceState>,
) -> Result<LanguageEntry, ScanExecutionError> {
    let fingerprint = host.fingerprint(language)?;
    let storage_started = if language == "go" {
        crate::perf::start()
    } else {
        None
    };
    let (result, source_count) = if let Some(state) = source_state {
        let hashes = state.language_hashes(language);
        let count = hashes.len() as u64;
        let materialize_started = crate::perf::start();
        let result = store.build_full_language_with_hashes(
            analysis,
            &hashes,
            language,
            ANALYSIS_CONFIG_ID,
            &fingerprint,
        );
        if let Some(materialize_started) = materialize_started {
            crate::perf::emit(
                "scan.materialize_full",
                materialize_started.elapsed(),
                &[
                    ("source_files", count),
                    ("fact_records", analysis.records.len() as u64),
                    ("failed", u64::from(result.is_err())),
                ],
            );
        }
        (result, count)
    } else {
        let sources_started = crate::perf::start();
        let sources = language_sources(source_root, language)?;
        let count = sources.len() as u64;
        if let Some(started) = sources_started {
            crate::perf::emit(
                "scan.language_sources",
                started.elapsed(),
                &[("source_files", count)],
            );
        }
        let materialize_started = crate::perf::start();
        let result = store.build_full_language(
            analysis,
            &sources,
            language,
            ANALYSIS_CONFIG_ID,
            &fingerprint,
        );
        if let Some(materialize_started) = materialize_started {
            crate::perf::emit(
                "scan.materialize_full",
                materialize_started.elapsed(),
                &[
                    ("source_files", count),
                    ("fact_records", analysis.records.len() as u64),
                    ("failed", u64::from(result.is_err())),
                ],
            );
        }
        (result, count)
    };
    let _ = source_count;
    if let Some(storage_started) = storage_started {
        crate::perf::emit(
            "go.final_serialization_storage",
            storage_started.elapsed(),
            &[("final_fact_count", analysis.records.len() as u64)],
        );
    }
    result.map_err(ScanExecutionError::from)
}
