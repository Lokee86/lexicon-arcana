use std::fmt::Write as _;
use std::io::Write;

use pitlord_core::PitlordError;

use crate::model::{FINDING_DOCUMENTATION_NOT_CHANGED, FINDING_MISSING_CODEMAP, Report};

/// Renders a docguard report in Go-parity plain-text format.
pub fn format_report_text(report: &Report) -> String {
    let status = if report.findings.is_empty() {
        "PASS"
    } else {
        "FAIL"
    };
    let mut out = String::new();
    let _ = writeln!(out, "documentation guard: {status}");
    let _ = writeln!(
        out,
        "code coverage: {}/{} mapped",
        report.mapped_code_files, report.code_files
    );
    let _ = writeln!(
        out,
        "change check: {} code file(s), {} mapped document(s) changed",
        report.changed_code, report.changed_docs
    );
    for finding in &report.findings {
        match finding.code.as_str() {
            FINDING_MISSING_CODEMAP => {
                let _ = writeln!(out, "- {}: no codemap ownership", finding.code_path);
            }
            FINDING_DOCUMENTATION_NOT_CHANGED => {
                let _ = writeln!(
                    out,
                    "- {}: change requires one of [{}]",
                    finding.code_path,
                    finding.documents.join(", ")
                );
            }
            other => {
                let _ = writeln!(out, "- {}: {other}", finding.code_path);
            }
        }
    }
    out
}

pub fn write_report_text(report: &Report, writer: &mut dyn Write) -> Result<(), PitlordError> {
    writer.write_all(format_report_text(report).as_bytes())?;
    Ok(())
}

pub fn write_report_json(report: &Report, writer: &mut dyn Write) -> Result<(), PitlordError> {
    serde_json::to_writer_pretty(&mut *writer, report)?;
    writer.write_all(b"\n")?;
    Ok(())
}
