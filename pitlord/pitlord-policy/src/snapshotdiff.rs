use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::baseline::fingerprint;
use crate::model::{Diagnostic, Evidence};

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
