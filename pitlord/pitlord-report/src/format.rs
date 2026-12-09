use std::collections::BTreeMap;
use std::io::{self, BufWriter, Write};

use pitlord_core::Node;
use pitlord_policy::{Diagnostic, Evidence};
use serde::Serialize;

pub(crate) const BUF_CAPACITY: usize = 64 * 1024;

pub(crate) fn write_json_pretty<W: Write, T: Serialize + ?Sized>(
    writer: W,
    value: &T,
) -> io::Result<()> {
    let mut buf = BufWriter::with_capacity(BUF_CAPACITY, writer);
    serde_json::to_writer_pretty(&mut buf, value).map_err(io::Error::from)?;
    buf.write_all(b"\n")?;
    buf.flush()
}

pub(crate) fn display_node(node: &Node) -> &str {
    if node.name.is_empty() {
        &node.path
    } else {
        &node.name
    }
}

pub(crate) fn node_location(node: &Node) -> String {
    match &node.span {
        Some(span) if span.start_line > 0 => {
            format!("{}:{}:{}", span.path, span.start_line, span.start_column)
        }
        _ => node.path.clone(),
    }
}

pub(crate) fn evidence_text(evidence: &Evidence) -> String {
    let prefix = format!("{} {}", node_location(&evidence.source), display_node(&evidence.source));
    match evidence.issue.as_str() {
        "forbidden_dependency" => match &evidence.target {
            None => format!("{prefix} has malformed dependency evidence"),
            Some(target) => format!("{prefix} --{}--> {}", evidence.relation, display_node(target)),
        },
        "unowned" => format!("{prefix} has no declared owner"),
        "multiple_owners" => {
            format!("{prefix} matches multiple owners: {}", evidence.areas.join(", "))
        }
        "area_cycle" => match &evidence.target {
            None => format!("{prefix} has malformed area-cycle evidence"),
            Some(target) => format!(
                "{prefix} [{}] --{}--> {} [{}] closes cycle among {}",
                evidence.source_area,
                evidence.relation,
                display_node(target),
                evidence.target_area,
                evidence.areas.join(", "),
            ),
        },
        "area_dependency" => match &evidence.target {
            None => format!("{prefix} has malformed area-dependency evidence"),
            Some(target) => format!(
                "{prefix} [{}] --{}--> {} [{}]",
                evidence.source_area,
                evidence.relation,
                display_node(target),
                evidence.target_area,
            ),
        },
        _ => format!("{prefix} violates policy"),
    }
}

pub(crate) fn write_diagnostic_text_to<W: Write>(
    writer: &mut W,
    diagnostic: &Diagnostic,
) -> io::Result<()> {
    writeln!(
        writer,
        "{} {}: {}",
        diagnostic.severity.to_uppercase(),
        diagnostic.rule_id,
        diagnostic.message,
    )?;
    for evidence in &diagnostic.evidence {
        writeln!(writer, "  {}", evidence_text(evidence))?;
    }
    Ok(())
}

pub(crate) fn format_counts(counts: &BTreeMap<String, usize>) -> String {
    counts
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ")
}
