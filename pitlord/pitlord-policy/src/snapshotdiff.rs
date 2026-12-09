use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::baseline::fingerprint;
use crate::evaluate::area_index;
use crate::match_rules::matches_any_prefix;
use crate::model::{
    Area, Diagnostic, Document, Evidence, RULE_FORBID_AREA_CYCLES, RULE_FORBID_CONTENT,
    RULE_FORBID_DEPENDENCY, RULE_FORBID_PATH, RULE_REQUIRE_CONTENT, RULE_REQUIRE_OWNERSHIP,
    RULE_REQUIRE_PATH, Rule,
};
use crate::normalize::normalize_path;

pub const DIFF_SCHEMA_V1: &str = "pitlord.snapshot-diff.v1";

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct DiffResult {
    pub schema: String,
    pub policy_source: String,
    pub before_snapshot: String,
    pub after_snapshot: String,
    pub introduced: Vec<DiffFinding>,
    pub resolved: Vec<DiffFinding>,
    pub persistent: Vec<DiffFinding>,
    pub summary: DiffSummary,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct DiffFinding {
    pub fingerprint: String,
    pub rule_id: String,
    pub message: String,
    pub severity: String,
    pub evidence: Evidence,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct DiffSummary {
    pub before_findings: usize,
    pub after_findings: usize,
    pub introduced: usize,
    pub resolved: usize,
    pub persistent: usize,
}

pub fn compare(
    policy_source: &str,
    before_snapshot: &str,
    after_snapshot: &str,
    before: &[Diagnostic],
    after: &[Diagnostic],
) -> DiffResult {
    let before_findings = flatten(before);
    let after_findings = flatten(after);
    let before_by_fp = index_findings(&before_findings);
    let after_by_fp = index_findings(&after_findings);

    let mut introduced = Vec::new();
    let mut resolved = Vec::new();
    let mut persistent = Vec::new();

    for (fp, finding) in &after_by_fp {
        if before_by_fp.contains_key(fp) {
            persistent.push(finding.clone());
        } else {
            introduced.push(finding.clone());
        }
    }
    for (fp, finding) in &before_by_fp {
        if !after_by_fp.contains_key(fp) {
            resolved.push(finding.clone());
        }
    }

    sort_findings(&mut introduced);
    sort_findings(&mut resolved);
    sort_findings(&mut persistent);

    let summary = DiffSummary {
        before_findings: before_findings.len(),
        after_findings: after_findings.len(),
        introduced: introduced.len(),
        resolved: resolved.len(),
        persistent: persistent.len(),
    };

    DiffResult {
        schema: DIFF_SCHEMA_V1.to_owned(),
        policy_source: policy_source.to_owned(),
        before_snapshot: before_snapshot.to_owned(),
        after_snapshot: after_snapshot.to_owned(),
        introduced,
        resolved,
        persistent,
        summary,
    }
}

pub fn to_diagnostics(findings: &[DiffFinding]) -> Vec<Diagnostic> {
    let mut by_rule: BTreeMap<String, Diagnostic> = BTreeMap::new();
    for finding in findings {
        let diag = by_rule
            .entry(finding.rule_id.clone())
            .or_insert_with(|| Diagnostic {
                rule_id: finding.rule_id.clone(),
                message: finding.message.clone(),
                severity: finding.severity.clone(),
                evidence: Vec::new(),
            });
        diag.evidence.push(finding.evidence.clone());
    }
    by_rule.into_values().collect()
}

fn flatten(diagnostics: &[Diagnostic]) -> Vec<DiffFinding> {
    let mut findings = Vec::new();
    for diagnostic in diagnostics {
        for evidence in &diagnostic.evidence {
            findings.push(DiffFinding {
                fingerprint: fingerprint(&diagnostic.rule_id, evidence),
                rule_id: diagnostic.rule_id.clone(),
                message: diagnostic.message.clone(),
                severity: diagnostic.severity.clone(),
                evidence: evidence.clone(),
            });
        }
    }
    sort_findings(&mut findings);
    findings
}

fn index_findings(findings: &[DiffFinding]) -> HashMap<String, DiffFinding> {
    let mut map = HashMap::with_capacity(findings.len());
    for finding in findings {
        map.insert(finding.fingerprint.clone(), finding.clone());
    }
    map
}

fn sort_findings(findings: &mut [DiffFinding]) {
    findings.sort_by(|left, right| {
        left.rule_id
            .cmp(&right.rule_id)
            .then_with(|| left.fingerprint.cmp(&right.fingerprint))
    });
}

/// Returns sorted normalized paths that were added, removed, or changed digest between `before` and `after`.
pub fn changed_files_between(
    before: &BTreeMap<String, u64>,
    after: &BTreeMap<String, u64>,
) -> Vec<String> {
    let norm_before = normalize_digest_map(before);
    let norm_after = normalize_digest_map(after);

    let mut changed = BTreeSet::new();
    for (path, digest) in &norm_before {
        if norm_after.get(path) != Some(digest) {
            changed.insert(path.clone());
        }
    }
    for path in norm_after.keys() {
        if !norm_before.contains_key(path) {
            changed.insert(path.clone());
        }
    }
    changed.into_iter().collect()
}

/// Narrows `doc` to only rules whose findings can possibly differ given `changed_files`.
/// Returns `None` when no rule can be affected (zero evaluation needed).
pub fn plan_scoped_document(doc: &Document, changed_files: &[String]) -> Option<Document> {
    if changed_files.is_empty() {
        return None;
    }

    let normalized_changed: Vec<String> = changed_files
        .iter()
        .map(|p| normalize_path(p))
        .filter(|p| !p.is_empty())
        .collect();
    if normalized_changed.is_empty() {
        return None;
    }

    let areas = area_index(doc);
    let kept_rules: Vec<Rule> = doc
        .rules
        .iter()
        .filter(|rule| rule_affected_by_changes(rule, &areas, &normalized_changed))
        .cloned()
        .collect();

    if kept_rules.is_empty() {
        None
    } else {
        Some(Document {
            rules: kept_rules,
            ..doc.clone()
        })
    }
}

fn normalize_digest_map(digests: &BTreeMap<String, u64>) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for (path, &digest) in digests {
        let norm = normalize_path(path);
        if !norm.is_empty() {
            out.insert(norm, digest);
        }
    }
    out
}

fn rule_affected_by_changes(
    rule: &Rule,
    areas: &BTreeMap<String, Area>,
    changed_files: &[String],
) -> bool {
    match rule.rule_type.as_str() {
        RULE_FORBID_DEPENDENCY => changed_files.iter().any(|path| {
            matches_path_endpoint(
                path,
                &rule.from_areas,
                &rule.from_paths,
                &rule.from_exclude_paths,
                areas,
            ) || matches_path_endpoint(
                path,
                &rule.to_areas,
                &rule.to_paths,
                &rule.to_exclude_paths,
                areas,
            )
        }),
        RULE_REQUIRE_OWNERSHIP => changed_files.iter().any(|path| {
            matches_any_prefix(path, &rule.scope_paths)
                && !matches_any_prefix(path, &rule.scope_exclude_paths)
        }),
        RULE_FORBID_AREA_CYCLES => changed_files.iter().any(|path| {
            rule.areas.iter().any(|area_id| {
                areas.get(area_id).is_some_and(|area| {
                    matches_any_prefix(path, &area.paths)
                        && !matches_any_prefix(path, &area.exclude_paths)
                })
            })
        }),
        RULE_FORBID_CONTENT | RULE_REQUIRE_CONTENT | RULE_REQUIRE_PATH | RULE_FORBID_PATH => true,
        _ => true,
    }
}

fn matches_path_endpoint(
    path: &str,
    area_ids: &[String],
    paths: &[String],
    exclude_paths: &[String],
    areas: &BTreeMap<String, Area>,
) -> bool {
    if !paths.is_empty()
        && matches_any_prefix(path, paths)
        && !matches_any_prefix(path, exclude_paths)
    {
        return true;
    }
    area_ids.iter().any(|area_id| {
        areas.get(area_id).is_some_and(|area| {
            matches_any_prefix(path, &area.paths) && !matches_any_prefix(path, &area.exclude_paths)
        })
    })
}
