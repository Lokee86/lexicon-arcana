use std::path::{Path, PathBuf};

use pitlord_core::{Graph, GraphSource, LoadOptions, PitlordError};

use crate::evaluate::{
    build_summary, compare_expectation, evaluate as evaluate_policy,
    relationship_source_prefixes, required_relations, requires_graph, source_prefixes,
};
use crate::homunculus::from_homunculus;
use crate::load::load;
use crate::model::{Document, REPORT_SCHEMA_V1, Report};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CheckRequest {
    pub repository: PathBuf,
    pub snapshot: Option<PathBuf>,
    pub policy_path: Option<PathBuf>,
    pub homunculus_manifest: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CheckResult {
    pub document: Document,
    pub graph: Graph,
    pub report: Report,
}

fn non_empty_path(path: Option<&PathBuf>) -> Option<&Path> {
    path.map(PathBuf::as_path)
        .filter(|p| !p.as_os_str().is_empty())
}

pub fn run(request: &CheckRequest, source: &dyn GraphSource) -> Result<CheckResult, PitlordError> {
    let policy_path = non_empty_path(request.policy_path.as_ref());
    let homunculus_path = non_empty_path(request.homunculus_manifest.as_ref());
    if policy_path.is_some() == homunculus_path.is_some() {
        return Err(PitlordError::invalid(
            "exactly one policy source is required",
        ));
    }

    let (document, expected, policy_source) = if let Some(manifest) = homunculus_path {
        let (doc, exp) = from_homunculus(manifest)?;
        (doc, Some(exp), manifest.display().to_string())
    } else if let Some(pol) = policy_path {
        let doc = load(pol)?;
        (doc, None, pol.display().to_string())
    } else {
        unreachable!()
    };

    let repository_root = if request.repository.as_os_str().is_empty() {
        Path::new(".")
    } else {
        request.repository.as_path()
    };
    let snapshot_path = if requires_graph(&document) {
        pitlord_arcana::resolve_snapshot(repository_root, non_empty_path(request.snapshot.as_ref()))?
    } else {
        PathBuf::new()
    };

    let mut result = evaluate(
        document,
        &policy_source,
        repository_root,
        &snapshot_path,
        source,
    )?;
    if let Some(exp) = expected {
        result.report.expectation = compare_expectation(Some(&exp), &result.report.diagnostics);
    }
    Ok(result)
}

pub fn evaluate(
    document: Document,
    policy_source: &str,
    repository_root: &Path,
    snapshot_path: &Path,
    source: &dyn GraphSource,
) -> Result<CheckResult, PitlordError> {
    let graph = if requires_graph(&document) {
        source.load_graph_with_options(
            snapshot_path,
            &LoadOptions {
                source_prefixes: source_prefixes(&document),
                outgoing_prefixes: relationship_source_prefixes(&document),
                relation_filter: required_relations(&document),
            },
        )?
    } else {
        Graph::default()
    };

    let diagnostics = evaluate_policy(&document, &graph, repository_root);
    let summary = build_summary(&document, &graph, &diagnostics);
    let snapshot_str = if snapshot_path.as_os_str().is_empty() {
        String::new()
    } else {
        snapshot_path.display().to_string()
    };
    let report = Report {
        schema: REPORT_SCHEMA_V1.to_owned(),
        snapshot: snapshot_str,
        policy_source: policy_source.to_owned(),
        diagnostics,
        summary,
        expectation: None,
    };
    Ok(CheckResult {
        document,
        graph,
        report,
    })
}
