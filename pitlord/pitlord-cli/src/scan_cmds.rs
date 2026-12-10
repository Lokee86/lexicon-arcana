use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pitlord_arcana::{RepositoryGraphSource, resolve_snapshot};
use pitlord_calibrate::{
    GitRevisionResolver, VerifyMutationRequest, evaluate_calibration, load_reference,
    verify_mutation, verify_revision, verify_worktree_diff, write_calibration_json,
    write_calibration_text, write_mutation_json, write_mutation_text,
};
use pitlord_core::{GraphSource, InspectOptions, PitlordError};
#[cfg(feature = "docs")]
use pitlord_docguard::{
    ChangeDetector, CodemapProvider, DdocsCliProvider, GitCliChangeDetector, load_code_files,
};
use pitlord_scan::{
    Analyzer, AnalyzerGroup, AnalyzerRegistry, ScanEngine, ScanInput, analyzers_require_graph,
};

use crate::args::{ParsedArgs, parse_go_duration, split_comma_list, validate_format};

pub fn run_scan(
    args: &[String],
    stdout: &mut dyn Write,
    version: &str,
) -> Result<u8, PitlordError> {
    let parsed = ParsedArgs::parse(args, &[])?;
    let repo = parsed.get_or("repo", ".");
    let explicit_snap = parsed.opt_non_empty("snapshot").map(Path::new);
    let path_prefix = parsed.get_or("path-prefix", ".");
    let analyzers_spec = parsed.get_or("analyzers", "architecture");
    let guard_analyzers = parsed
        .opt_non_empty("guard-analyzers")
        .map(split_comma_list)
        .unwrap_or_default();
    let format = parsed.get_or("format", "text");
    let default_jobs = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, 8);
    let jobs = parsed.positive_usize("jobs", default_jobs)?;
    let _arcana = parsed.opt_non_empty("arcana");
    let timeout = parse_go_duration(&parsed.get_or("timeout", "4m"))?;

    validate_format(&format, &["text", "json", "sarif"])?;

    let registry = AnalyzerRegistry::built_in();
    let analyzers = resolve_analyzers(&registry, &analyzers_spec)?;
    let repo_path = Path::new(&repo);
    let snapshot_path = if analyzers_require_graph(&analyzers) {
        resolve_snapshot(repo_path, explicit_snap)?
    } else {
        PathBuf::new()
    };

    let source = RepositoryGraphSource::new();
    let engine = ScanEngine {
        loader: Some(&source),
        analyzers: Some(analyzers),
    };
    let result = engine.run(&ScanInput {
        repo_root: repo_path.to_path_buf(),
        snapshot_path,
        path_prefix,
        guard_analyzers,
        jobs,
        timeout: Some(timeout),
    })?;

    match format.as_str() {
        "text" => pitlord_report::write_scan_text(&mut *stdout, &result)?,
        "json" => pitlord_report::write_scan_json(&mut *stdout, &result)?,
        "sarif" => pitlord_report::write_scan_sarif(&mut *stdout, &result, version)?,
        _ => unreachable!(),
    }

    Ok(u8::from(result.summary.guard > 0))
}

pub fn run_inspect(args: &[String], stdout: &mut dyn Write) -> Result<u8, PitlordError> {
    let parsed = ParsedArgs::parse(args, &[])?;
    let repo = parsed.get_or("repo", ".");
    let explicit_snap = parsed.opt_non_empty("snapshot").map(Path::new);
    let path_prefix = parsed.get_or("path-prefix", ".");
    let relations = parsed
        .opt_non_empty("relations")
        .map(split_comma_list)
        .unwrap_or_default();
    let min_community_size = parsed.positive_usize("min-community-size", 2)?;
    let limit = parsed.positive_usize("limit", 20)?;
    let format = parsed.get_or("format", "text");
    let _arcana = parsed.opt_non_empty("arcana");
    let _timeout = parse_go_duration(&parsed.get_or("timeout", "2m"))?;

    validate_format(&format, &["text", "json"])?;

    let snapshot = resolve_snapshot(Path::new(&repo), explicit_snap)?;
    let source = RepositoryGraphSource::new();
    let summary = source.inspect_architecture(
        &snapshot,
        &InspectOptions {
            path_prefix,
            relations,
            min_community_size,
            limit,
        },
    )?;

    match format.as_str() {
        "text" => pitlord_report::write_architecture_text(&mut *stdout, &summary)?,
        "json" => pitlord_report::write_architecture_json(&mut *stdout, &summary)?,
        _ => unreachable!(),
    }
    Ok(0)
}

#[cfg(feature = "docs")]
pub fn run_docs(args: &[String], stdout: &mut dyn Write) -> Result<u8, PitlordError> {
    let parsed = ParsedArgs::parse(args, &[])?;
    let repo = parsed.get_or("repo", ".");
    let explicit_snap = parsed.opt_non_empty("snapshot").map(Path::new);
    let docs_root = parsed
        .opt_non_empty("docs-root")
        .or_else(|| parsed.opt_non_empty("ddocs-root"))
        .map(Path::new);
    let changed_from = parsed.opt_non_empty("changed-from");
    let format = parsed.get_or("format", "text");
    let ddocs_cmd = parsed.opt_non_empty("ddocs").map(PathBuf::from);
    let arcana_override = parsed.opt_non_empty("arcana").map(Path::new);
    let timeout = parse_go_duration(&parsed.get_or("timeout", "2m"))?;

    validate_format(&format, &["text", "json"])?;
    let Some(changed_from) = changed_from else {
        return Err(PitlordError::invalid("--changed-from is required"));
    };

    let repo_path = Path::new(&repo);
    let snapshot = resolve_snapshot(repo_path, explicit_snap)?;
    let source = RepositoryGraphSource::new();
    let code_files = load_code_files(&source, &snapshot)?;
    let provider = DdocsCliProvider::new(ddocs_cmd, timeout);
    let dataset = provider.load_dataset(repo_path, docs_root, arcana_override)?;
    let changes = GitCliChangeDetector::new(timeout).load_changes(repo_path, changed_from)?;
    let report = pitlord_docguard::evaluate(&code_files, &dataset, &changes, changed_from);

    match format.as_str() {
        "text" => pitlord_report::write_docs_text(&mut *stdout, &report)?,
        "json" => pitlord_report::write_docs_json(&mut *stdout, &report)?,
        _ => unreachable!(),
    }

    Ok(u8::from(report.has_findings()))
}

pub fn run_calibrate(args: &[String], stdout: &mut dyn Write) -> Result<u8, PitlordError> {
    let parsed = ParsedArgs::parse(args, &["fail-on-mismatch", "skip-revision-check"])?;
    let repo = parsed.get_or("repo", ".");
    let explicit_snap = parsed.opt_non_empty("snapshot").map(Path::new);
    let reference_raw = parsed.opt_non_empty("reference");
    let fail_on_mismatch = parsed.flag_bool("fail-on-mismatch");
    let skip_revision_check = parsed.flag_bool("skip-revision-check");
    let format = parsed.get_or("format", "text");
    let _arcana = parsed.opt_non_empty("arcana");
    let timeout = parse_go_duration(&parsed.get_or("timeout", "4m"))?;

    validate_format(&format, &["text", "json"])?;
    let Some(reference_path) = reference_raw else {
        return Err(PitlordError::invalid("--reference is required"));
    };

    let reference = load_reference(Path::new(reference_path))?;
    let repo_path = Path::new(&repo);
    if !skip_revision_check {
        let resolver = GitRevisionResolver::new(timeout);
        verify_revision(&resolver, repo_path, &reference.source_revision)?;
        if !reference.worktree_diff_sha256.is_empty() {
            verify_worktree_diff(&resolver, repo_path, &reference.worktree_diff_sha256)?;
        }
    }

    let registry = AnalyzerRegistry::built_in();
    let target = reference.target_analyzer_id();
    let analyzers = resolve_analyzers(&registry, target)?;
    let snapshot_path = if analyzers_require_graph(&analyzers) {
        resolve_snapshot(repo_path, explicit_snap)?
    } else {
        PathBuf::new()
    };

    let path_prefix = if reference.path_prefix.trim().is_empty() {
        ".".to_owned()
    } else {
        reference.path_prefix.clone()
    };

    let source = RepositoryGraphSource::new();
    let scan_result = ScanEngine {
        loader: Some(&source),
        analyzers: Some(analyzers),
    }
    .run(&ScanInput {
        repo_root: repo_path.to_path_buf(),
        snapshot_path,
        path_prefix,
        guard_analyzers: Vec::new(),
        jobs: 1,
        timeout: Some(timeout),
    })?;

    let result = evaluate_calibration(&reference, &scan_result);
    match format.as_str() {
        "text" => write_calibration_text(&result, stdout)?,
        "json" => write_calibration_json(&result, stdout)?,
        _ => unreachable!(),
    }

    Ok(u8::from(fail_on_mismatch && result.has_mismatch()))
}

pub fn run_verify_mutation(args: &[String], stdout: &mut dyn Write) -> Result<u8, PitlordError> {
    let parsed = ParsedArgs::parse(args, &[])?;
    let manifest_raw = parsed.opt_non_empty("manifest");
    let baseline_raw = parsed.opt_non_empty("baseline-snapshot");
    let mutated_raw = parsed
        .opt_non_empty("mutated-snapshot")
        .or_else(|| parsed.opt_non_empty("snapshot"));
    let repo = parsed.get_or("repo", ".");
    let format = parsed.get_or("format", "text");
    let _arcana = parsed.opt_non_empty("arcana");
    let _timeout = parse_go_duration(&parsed.get_or("timeout", "2m"))?;

    validate_format(&format, &["text", "json"])?;
    let (Some(manifest_path), Some(baseline_path)) = (manifest_raw, baseline_raw) else {
        return Err(PitlordError::invalid(
            "--manifest and --baseline-snapshot are required",
        ));
    };

    let repo_path = Path::new(&repo);
    let baseline_snapshot = resolve_snapshot(repo_path, Some(Path::new(baseline_path)))?;
    let mutated_snapshot = resolve_snapshot(repo_path, mutated_raw.map(Path::new))?;

    let source = RepositoryGraphSource::new();
    let result = verify_mutation(
        &source,
        &VerifyMutationRequest {
            manifest_path: PathBuf::from(manifest_path),
            baseline_snapshot,
            mutated_snapshot,
        },
    )?;

    match format.as_str() {
        "text" => write_mutation_text(&result, stdout)?,
        "json" => write_mutation_json(&result, stdout)?,
        _ => unreachable!(),
    }

    Ok(u8::from(!result.matched))
}

/// Resolves a comma-separated list of analyzer groups (`architecture`, `semantic`, `clippy`, `all`)
/// or individual built-in analyzer IDs into a deduplicated list preserving selection order.
fn resolve_analyzers(
    registry: &AnalyzerRegistry,
    spec: &str,
) -> Result<Vec<Arc<dyn Analyzer>>, PitlordError> {
    let effective = if spec.trim().is_empty() {
        "architecture"
    } else {
        spec
    };
    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut seen_groups = HashSet::new();
    for raw in effective.split(',') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let batch: Vec<Arc<dyn Analyzer>> = match token {
            "all" => registry.all_analyzers(),
            "architecture" | "semantic" | "clippy" => {
                if !seen_groups.insert(token.to_owned()) {
                    return Err(PitlordError::invalid(format!(
                        "duplicate built-in analyzer group \"{token}\""
                    )));
                }
                let group = AnalyzerGroup::parse(token)?;
                registry.group(group).to_vec()
            }
            id => vec![registry.analyzer(id)?],
        };
        for analyzer in batch {
            let id = analyzer.metadata().id;
            if seen_ids.insert(id) {
                out.push(analyzer);
            }
        }
    }
    if out.is_empty() {
        return Err(PitlordError::invalid(
            "at least one scan analyzer is required",
        ));
    }
    Ok(out)
}
