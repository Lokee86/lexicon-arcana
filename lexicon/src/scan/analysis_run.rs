use std::path::Path;

use crate::{AdapterHost, AdapterMode, AdapterRequest, Analysis};

use super::{AnalysisPlan, ExecutionPlan, ScanExecutionError};

pub(crate) fn run_analysis(
    host: &AdapterHost,
    request: &AdapterRequest,
) -> Result<Analysis, ScanExecutionError> {
    let started = crate::perf::start();
    let result = host.analyze(request);
    if let Some(started) = started {
        let mode = match request.mode {
            crate::AdapterMode::Full => "full",
            crate::AdapterMode::Incremental => "incremental",
        };
        crate::perf::emit(
            &format!("scan.adapter.{}.{}", request.language, mode),
            started.elapsed(),
            &[
                (
                    "requested_changed_files",
                    request.changed_files.len() as u64,
                ),
                (
                    "requested_removed_files",
                    request.removed_files.len() as u64,
                ),
                ("failed", u64::from(result.is_err())),
            ],
        );
    }
    result.map_err(ScanExecutionError::from)
}

pub(crate) fn retry_full(
    host: &AdapterHost,
    request: &AdapterRequest,
    source_root: &Path,
    scoped_error: Option<&ScanExecutionError>,
) -> Result<Analysis, ScanExecutionError> {
    let mut full = request.clone();
    full.repository = source_root.to_path_buf();
    full.mode = AdapterMode::Full;
    full.changed_files.clear();
    full.removed_files.clear();
    let full_plan = AnalysisPlan {
        language: request.language.clone(),
        full: true,
        known_present: true,
        changed_files: Vec::new(),
        added_files: Vec::new(),
        removed_files: Vec::new(),
        context_files: Vec::new(),
    };
    if let Ok(execution) = super::execution_plan(source_root, &full_plan) {
        full.workers = execution.active_workers;
        full.shards = execution.logical_shards;
        full.merge_fan_in = execution.merge_fan_in;
    }

    let analysis = run_analysis(host, &full).map_err(|error| {
        if let Some(scoped) = scoped_error {
            ScanExecutionError::new(format!(
                "scoped {} analysis failed: {scoped}; full retry failed: {error}",
                request.language
            ))
        } else {
            error
        }
    })?;
    if analysis.is_incremental() {
        return Err(ScanExecutionError::new(format!(
            "full {} retry emitted incremental output",
            request.language
        )));
    }
    Ok(analysis)
}

pub(crate) fn request_for_plan(
    plan: &AnalysisPlan,
    execution: &ExecutionPlan,
    repository: std::path::PathBuf,
) -> AdapterRequest {
    AdapterRequest {
        language: plan.language.clone(),
        mode: if plan.full {
            AdapterMode::Full
        } else {
            AdapterMode::Incremental
        },
        repository,
        changed_files: plan.changed_files.clone(),
        removed_files: plan.removed_files.clone(),
        workers: execution.active_workers,
        shards: execution.logical_shards,
        merge_fan_in: execution.merge_fan_in,
    }
}
