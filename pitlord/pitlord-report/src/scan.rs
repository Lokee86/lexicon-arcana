use std::collections::BTreeMap;
use std::io::{self, BufWriter, Write};

use pitlord_core::{
    Applicability, Finding, ScanResult, Scope, Severity, SourceSpan, finding_id,
};
use serde_json::Value;

use crate::format::{BUF_CAPACITY, write_json_pretty};
use crate::sarif::{
    SARIF_SCHEMA, SARIF_VERSION, SarifArtifactLocation, SarifConfig, SarifDriver, SarifLocation,
    SarifLog, SarifMessage, SarifPhysicalLocation, SarifResult, SarifRule, SarifRun, SarifTool,
    location_for_source_span,
};

pub fn write_scan_json<W: Write>(writer: W, result: &ScanResult) -> io::Result<()> {
    write_json_pretty(writer, result)
}

pub fn write_scan_text<W: Write>(writer: W, result: &ScanResult) -> io::Result<()> {
    let mut buf = BufWriter::with_capacity(BUF_CAPACITY, writer);
    if result.findings.is_empty() {
        writeln!(buf, "Pitlord scan: no findings in {}.", scan_scope(&result.scope))?;
        return buf.flush();
    }

    for finding in &result.findings {
        writeln!(
            buf,
            "{} {} {}: {}",
            finding.severity.as_str().to_uppercase(),
            finding.disposition.as_str().to_uppercase(),
            scan_rule_label(finding),
            finding.summary,
        )?;
        writeln!(buf, "  Scope: {}", scan_scope(&finding.scope))?;
        if let Some(location) = &finding.location {
            writeln!(buf, "  Location: {}", scan_location(location))?;
        }
        if !finding.rationale.is_empty() {
            writeln!(buf, "  Why: {}", finding.rationale)?;
        }
        for evidence in &finding.evidence {
            writeln!(buf, "  Evidence: {}", evidence.message)?;
        }
        if !finding.required_outcome.is_empty() {
            writeln!(buf, "  Required outcome: {}", finding.required_outcome)?;
        }
        if !finding.recommended_action.is_empty() {
            writeln!(buf, "  Action: {}", finding.recommended_action)?;
        }
        if let Some(fix) = &finding.suggested_fix {
            writeln!(
                buf,
                "  Fix ({}): {}",
                applicability_str(fix.applicability),
                fix.message,
            )?;
        }
    }

    writeln!(
        buf,
        "Pitlord scan: {} findings ({} guard, {} advisory; {} critical, {} high, {} warnings, {} info).",
        result.summary.finding_count,
        result.summary.guard,
        result.summary.advisory,
        result.summary.critical,
        result.summary.high,
        result.summary.warnings,
        result.summary.info,
    )?;
    buf.flush()
}

pub fn write_scan_sarif<W: Write>(
    writer: W,
    result: &ScanResult,
    tool_version: &str,
) -> io::Result<()> {
    let mut rules_by_id: BTreeMap<String, SarifRule> = BTreeMap::new();
    let mut sarif_results = Vec::with_capacity(result.findings.len());

    for finding in &result.findings {
        let rule_id = scan_rule_label(finding).to_owned();
        let level = scan_sarif_level(finding.severity);
        rules_by_id.insert(
            rule_id.clone(),
            SarifRule {
                id: rule_id.clone(),
                short_description: SarifMessage {
                    text: finding.summary.clone(),
                },
                default_configuration: SarifConfig { level },
            },
        );

        let locations = match &finding.location {
            Some(span) => vec![location_for_source_span(span, 0, None)],
            None if !finding.scope.path.is_empty() => vec![SarifLocation {
                id: 0,
                message: None,
                physical_location: SarifPhysicalLocation {
                    artifact_location: SarifArtifactLocation {
                        uri: finding.scope.path.clone(),
                    },
                    region: None,
                },
            }],
            None => Vec::new(),
        };

        let fingerprint_value = if finding.id.is_empty() {
            finding_id(&finding.detector, scan_scope(&finding.scope))
        } else {
            finding.id.clone()
        };
        let mut partial_fingerprints = BTreeMap::new();
        partial_fingerprints.insert("pitlordFindingId/v1".to_owned(), fingerprint_value);

        let mut properties = BTreeMap::new();
        properties.insert(
            "detector".to_owned(),
            Value::String(finding.detector.clone()),
        );
        properties.insert(
            "disposition".to_owned(),
            Value::String(finding.disposition.as_str().to_owned()),
        );
        properties.insert(
            "severity".to_owned(),
            Value::String(finding.severity.as_str().to_owned()),
        );
        if !finding.analyzer.is_empty() {
            properties.insert(
                "analyzer".to_owned(),
                Value::String(finding.analyzer.clone()),
            );
        }
        if !finding.language.is_empty() {
            properties.insert(
                "language".to_owned(),
                Value::String(finding.language.clone()),
            );
        }
        if !finding.category.is_empty() {
            properties.insert(
                "category".to_owned(),
                Value::String(finding.category.clone()),
            );
        }
        if !finding.rationale.is_empty() {
            properties.insert(
                "rationale".to_owned(),
                Value::String(finding.rationale.clone()),
            );
        }
        if !finding.required_outcome.is_empty() {
            properties.insert(
                "requiredOutcome".to_owned(),
                Value::String(finding.required_outcome.clone()),
            );
        }
        if !finding.recommended_action.is_empty() {
            properties.insert(
                "recommendedAction".to_owned(),
                Value::String(finding.recommended_action.clone()),
            );
        }

        sarif_results.push(SarifResult {
            rule_id,
            level,
            message: SarifMessage {
                text: finding.summary.clone(),
            },
            locations,
            related_locations: Vec::new(),
            partial_fingerprints,
            properties,
        });
    }

    let mut run_properties = BTreeMap::new();
    run_properties.insert("schema".to_owned(), Value::String(result.schema.clone()));
    run_properties.insert(
        "scope".to_owned(),
        Value::String(scan_scope(&result.scope).to_owned()),
    );
    run_properties.insert("guard".to_owned(), Value::from(result.summary.guard));
    run_properties.insert("advisory".to_owned(), Value::from(result.summary.advisory));

    let log = SarifLog {
        version: SARIF_VERSION,
        schema: SARIF_SCHEMA,
        runs: vec![SarifRun {
            tool: SarifTool {
                driver: SarifDriver {
                    name: "Pitlord",
                    version: tool_version.to_owned(),
                    information_uri: None,
                    rules: rules_by_id.into_values().collect(),
                },
            },
            results: sarif_results,
            properties: run_properties,
        }],
    };
    write_json_pretty(writer, &log)
}

fn scan_rule_label(finding: &Finding) -> &str {
    if !finding.rule_id.is_empty() {
        &finding.rule_id
    } else {
        &finding.detector
    }
}

fn scan_location(span: &SourceSpan) -> String {
    if span.start_line > 0 {
        if span.start_column > 0 {
            format!("{}:{}:{}", span.path, span.start_line, span.start_column)
        } else {
            format!("{}:{}", span.path, span.start_line)
        }
    } else {
        span.path.clone()
    }
}

fn applicability_str(applicability: Applicability) -> &'static str {
    match applicability {
        Applicability::Machine => "machine-applicable",
        Applicability::Maybe => "maybe-incorrect",
        Applicability::HasPlaceholders => "has-placeholders",
        Applicability::Unspecified => "unspecified",
        Applicability::Manual => "manual",
    }
}

fn scan_scope(scope: &Scope) -> &str {
    if !scope.path.is_empty() {
        &scope.path
    } else if !scope.name.is_empty() {
        &scope.name
    } else if !scope.id.is_empty() {
        &scope.id
    } else if !scope.kind.is_empty() {
        &scope.kind
    } else {
        "."
    }
}

fn scan_sarif_level(severity: Severity) -> &'static str {
    match severity {
        Severity::Info => "note",
        Severity::Warning => "warning",
        Severity::High | Severity::Critical => "error",
    }
}
