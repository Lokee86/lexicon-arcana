use std::collections::BTreeMap;
use std::io::{self, BufWriter, Write};

use pitlord_policy::baseline::fingerprint;
use pitlord_policy::{Diagnostic, Report};
use serde_json::Value;

use crate::format::{
    BUF_CAPACITY, evidence_text, write_diagnostic_text_to, write_json_pretty,
};
use crate::sarif::{
    SARIF_SCHEMA, SARIF_VERSION, SarifConfig, SarifDriver, SarifLog, SarifMessage, SarifResult,
    SarifRule, SarifRun, SarifTool, location_for_node, policy_sarif_level,
};

pub fn write_check_json<W: Write>(writer: W, report: &Report) -> io::Result<()> {
    write_json_pretty(writer, report)
}

pub fn write_check_text<W: Write>(writer: W, report: &Report) -> io::Result<()> {
    let mut buf = BufWriter::with_capacity(BUF_CAPACITY, writer);
    if report.diagnostics.is_empty() {
        writeln!(
            buf,
            "Pitlord: no architecture violations ({} rules, {} source nodes, {} relationships).",
            report.summary.rules_checked,
            report.summary.source_nodes_scanned,
            report.summary.relationships_scanned,
        )?;
    } else {
        for diagnostic in &report.diagnostics {
            write_diagnostic_text_to(&mut buf, diagnostic)?;
        }
        writeln!(
            buf,
            "Pitlord: {} errors, {} warnings ({} rules, {} source nodes, {} relationships).",
            report.summary.errors,
            report.summary.warnings,
            report.summary.rules_checked,
            report.summary.source_nodes_scanned,
            report.summary.relationships_scanned,
        )?;
    }
    if report.summary.suppressed_evidence > 0 {
        writeln!(
            buf,
            "Pitlord: suppressed {} baseline finding(s).",
            report.summary.suppressed_evidence,
        )?;
    }
    if let Some(expectation) = &report.expectation
        && !expectation.matched
    {
        if !expectation.missing_ids.is_empty() {
            writeln!(
                buf,
                "Missing expected diagnostics: {}",
                expectation.missing_ids.join(", "),
            )?;
        }
        if !expectation.unexpected_ids.is_empty() {
            writeln!(
                buf,
                "Unexpected diagnostics: {}",
                expectation.unexpected_ids.join(", "),
            )?;
        }
    }
    buf.flush()
}

pub fn write_diagnostic_text<W: Write>(writer: W, diagnostic: &Diagnostic) -> io::Result<()> {
    let mut buf = BufWriter::with_capacity(BUF_CAPACITY, writer);
    write_diagnostic_text_to(&mut buf, diagnostic)?;
    buf.flush()
}

pub fn write_check_sarif<W: Write>(
    writer: W,
    report: &Report,
    tool_version: &str,
) -> io::Result<()> {
    let rules = sarif_rules(&report.diagnostics);
    let mut results = Vec::new();
    for diagnostic in &report.diagnostics {
        let level = policy_sarif_level(&diagnostic.severity);
        for evidence in &diagnostic.evidence {
            let mut partial_fingerprints = BTreeMap::new();
            partial_fingerprints.insert(
                "pitlordEvidenceFingerprint/v1".to_owned(),
                fingerprint(&diagnostic.rule_id, evidence),
            );

            let mut properties = BTreeMap::new();
            properties.insert("issue".to_owned(), Value::String(evidence.issue.clone()));
            if !evidence.relation.is_empty() {
                properties.insert(
                    "relation".to_owned(),
                    Value::String(evidence.relation.clone()),
                );
            }
            if !evidence.areas.is_empty() {
                properties.insert(
                    "areas".to_owned(),
                    Value::Array(
                        evidence
                            .areas
                            .iter()
                            .cloned()
                            .map(Value::String)
                            .collect(),
                    ),
                );
            }
            if !evidence.source_area.is_empty() {
                properties.insert(
                    "sourceArea".to_owned(),
                    Value::String(evidence.source_area.clone()),
                );
            }
            if !evidence.target_area.is_empty() {
                properties.insert(
                    "targetArea".to_owned(),
                    Value::String(evidence.target_area.clone()),
                );
            }

            let related_locations = match &evidence.target {
                Some(target) => vec![location_for_node(target, 1, "dependency target")],
                None => Vec::new(),
            };

            results.push(SarifResult {
                rule_id: diagnostic.rule_id.clone(),
                level,
                message: SarifMessage {
                    text: evidence_text(evidence),
                },
                locations: vec![location_for_node(&evidence.source, 0, "policy source")],
                related_locations,
                partial_fingerprints,
                properties,
            });
        }
    }

    let mut run_properties = BTreeMap::new();
    run_properties.insert("snapshot".to_owned(), Value::String(report.snapshot.clone()));
    run_properties.insert(
        "policySource".to_owned(),
        Value::String(report.policy_source.clone()),
    );
    run_properties.insert(
        "suppressedEvidence".to_owned(),
        Value::from(report.summary.suppressed_evidence),
    );

    let log = SarifLog {
        version: SARIF_VERSION,
        schema: SARIF_SCHEMA,
        runs: vec![SarifRun {
            tool: SarifTool {
                driver: SarifDriver {
                    name: "Pitlord",
                    version: tool_version.to_owned(),
                    information_uri: None,
                    rules,
                },
            },
            results,
            properties: run_properties,
        }],
    };
    write_json_pretty(writer, &log)
}

fn sarif_rules(diagnostics: &[Diagnostic]) -> Vec<SarifRule> {
    let mut by_id: BTreeMap<String, SarifRule> = BTreeMap::new();
    for diagnostic in diagnostics {
        by_id.insert(
            diagnostic.rule_id.clone(),
            SarifRule {
                id: diagnostic.rule_id.clone(),
                short_description: SarifMessage {
                    text: diagnostic.message.clone(),
                },
                default_configuration: SarifConfig {
                    level: policy_sarif_level(&diagnostic.severity),
                },
            },
        );
    }
    by_id.into_values().collect()
}
