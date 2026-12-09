use std::io::{self, BufWriter, Write};

use pitlord_policy::snapshotdiff::to_diagnostics;
use pitlord_policy::{Diagnostic, DiffFinding, DiffResult, REPORT_SCHEMA_V1, Report, Summary};

use crate::check::write_check_sarif;
use crate::format::{BUF_CAPACITY, write_diagnostic_text_to, write_json_pretty};

pub fn write_diff_json<W: Write>(writer: W, result: &DiffResult) -> io::Result<()> {
    write_json_pretty(writer, result)
}

pub fn write_diff_text<W: Write>(writer: W, result: &DiffResult) -> io::Result<()> {
    let mut buf = BufWriter::with_capacity(BUF_CAPACITY, writer);
    writeln!(
        buf,
        "Pitlord snapshot diff: {} introduced, {} resolved, {} persistent finding(s).",
        result.summary.introduced, result.summary.resolved, result.summary.persistent,
    )?;
    if !result.introduced.is_empty() {
        writeln!(buf, "\nIntroduced:")?;
        write_findings(&mut buf, &result.introduced)?;
    }
    if !result.resolved.is_empty() {
        writeln!(buf, "\nResolved:")?;
        write_findings(&mut buf, &result.resolved)?;
    }
    buf.flush()
}

pub fn write_diff_sarif<W: Write>(
    writer: W,
    result: &DiffResult,
    tool_version: &str,
) -> io::Result<()> {
    let diagnostics = to_diagnostics(&result.introduced);
    let errors = count_severity(&diagnostics, "error");
    let warnings = count_severity(&diagnostics, "warning");
    let report = Report {
        schema: REPORT_SCHEMA_V1.to_owned(),
        snapshot: result.after_snapshot.clone(),
        policy_source: result.policy_source.clone(),
        diagnostics,
        summary: Summary {
            errors,
            warnings,
            ..Summary::default()
        },
        expectation: None,
    };
    write_check_sarif(writer, &report, tool_version)
}

fn write_findings<W: Write>(writer: &mut W, findings: &[DiffFinding]) -> io::Result<()> {
    for finding in findings {
        let diagnostic = Diagnostic {
            rule_id: finding.rule_id.clone(),
            message: finding.message.clone(),
            severity: finding.severity.clone(),
            evidence: vec![finding.evidence.clone()],
        };
        write_diagnostic_text_to(writer, &diagnostic)?;
    }
    Ok(())
}

fn count_severity(diagnostics: &[Diagnostic], severity: &str) -> usize {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == severity)
        .count()
}
