use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::{self, BufWriter, Write};

use pitlord_policy::{AreaAnalysis, EXTERNAL_AREA};

use crate::format::{
    BUF_CAPACITY, display_node, evidence_text, format_counts, node_location, write_json_pretty,
};

pub fn write_area_analysis_json<W: Write>(writer: W, analysis: &AreaAnalysis) -> io::Result<()> {
    write_json_pretty(writer, analysis)
}

pub fn write_area_analysis_text<W: Write>(writer: W, analysis: &AreaAnalysis) -> io::Result<()> {
    let mut buf = BufWriter::with_capacity(BUF_CAPACITY, writer);
    writeln!(
        buf,
        "Pitlord area analysis: {} areas, {} cross-area/external dependencies, {} cycle(s).",
        analysis.summary.area_count,
        analysis.summary.dependency_count,
        analysis.summary.cycle_count,
    )?;
    writeln!(
        buf,
        "Scanned {} nodes and {} relationships; {} relationships matched the selected architecture relations.",
        analysis.summary.source_nodes_scanned,
        analysis.summary.relationships_scanned,
        analysis.summary.relationships_selected,
    )?;
    writeln!(
        buf,
        "Ownership: {} checked, {} singly owned, {} unowned, {} overlapping.",
        analysis.ownership.checked_nodes,
        analysis.ownership.owned_nodes,
        analysis.ownership.unowned_nodes,
        analysis.ownership.overlapping_nodes,
    )?;

    writeln!(buf, "\nAreas:")?;
    for area in &analysis.areas {
        write!(
            buf,
            "  {}: {} nodes, {} internal relationships",
            area.id, area.node_count, area.internal_relationships,
        )?;
        let kinds = format_counts(&area.kind_counts);
        if !kinds.is_empty() {
            write!(buf, " ({kinds})")?;
        }
        writeln!(buf)?;
    }

    if !analysis.dependencies.is_empty() {
        writeln!(buf, "\nDependencies:")?;
        for dependency in &analysis.dependencies {
            writeln!(
                buf,
                "  {} -> {}: {} edges ({})",
                dependency.source_area,
                dependency.target_area,
                dependency.edge_count,
                format_counts(&dependency.relation_counts),
            )?;
            writeln!(
                buf,
                "    representative: {}",
                evidence_text(&dependency.representative),
            )?;
        }
    }

    if !analysis.cycles.is_empty() {
        writeln!(buf, "\nCycles:")?;
        for cycle in &analysis.cycles {
            writeln!(buf, "  {}", cycle.join(" <-> "))?;
        }
    }

    if !analysis.ownership.unowned_examples.is_empty() {
        writeln!(buf, "\nUnowned examples:")?;
        for node in &analysis.ownership.unowned_examples {
            writeln!(buf, "  {} {}", node_location(node), display_node(node))?;
        }
    }

    if !analysis.ownership.overlap_examples.is_empty() {
        writeln!(buf, "\nOverlap examples:")?;
        for overlap in &analysis.ownership.overlap_examples {
            writeln!(
                buf,
                "  {} {}: {}",
                node_location(&overlap.node),
                display_node(&overlap.node),
                overlap.areas.join(", "),
            )?;
        }
    }

    buf.flush()
}

pub fn write_area_analysis_dot<W: Write>(writer: W, analysis: &AreaAnalysis) -> io::Result<()> {
    let mut buf = BufWriter::with_capacity(BUF_CAPACITY, writer);
    writeln!(buf, "digraph pitlord_architecture {{")?;
    writeln!(buf, "  rankdir=LR;")?;

    for area in &analysis.areas {
        let label = format!("{}\\n{} nodes", area.id, area.node_count);
        writeln!(
            buf,
            "  {} [label=\"{}\"];",
            dot_id(&area.id),
            dot_escape(&label),
        )?;
    }

    let has_external = analysis
        .dependencies
        .iter()
        .any(|dependency| dependency.target_area == EXTERNAL_AREA);
    if has_external {
        writeln!(
            buf,
            "  external [label=\"external\", shape=box, style=dashed];",
        )?;
    }

    let cycle_edges = cycle_edge_set(&analysis.cycles);
    for dependency in &analysis.dependencies {
        let target_id = if dependency.target_area == EXTERNAL_AREA {
            "external".to_owned()
        } else {
            dot_id(&dependency.target_area)
        };
        let mut attributes = vec![
            format!(
                "label=\"{}\"",
                dot_escape(&format_counts(&dependency.relation_counts)),
            ),
            format!("penwidth={}", dot_pen_width(dependency.edge_count)),
        ];
        if cycle_edges.contains(&(
            dependency.source_area.as_str(),
            dependency.target_area.as_str(),
        )) {
            attributes.push("color=red".to_owned());
        }
        writeln!(
            buf,
            "  {} -> {} [{}];",
            dot_id(&dependency.source_area),
            target_id,
            attributes.join(", "),
        )?;
    }

    writeln!(buf, "}}")?;
    buf.flush()
}

fn cycle_edge_set(cycles: &[Vec<String>]) -> HashSet<(&str, &str)> {
    let mut result = HashSet::new();
    for cycle in cycles {
        for source in cycle {
            for target in cycle {
                if source != target {
                    result.insert((source.as_str(), target.as_str()));
                }
            }
        }
    }
    result
}

/// Exact port of Go `strconv.QuoteToASCII`.
fn dot_id(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x07' => out.push_str("\\a"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x0b' => out.push_str("\\v"),
            ' '..='~' => out.push(ch),
            _ => {
                let code = ch as u32;
                if code <= 0x7f {
                    let _ = write!(out, "\\x{code:02x}");
                } else if code <= 0xffff {
                    let _ = write!(out, "\\u{code:04x}");
                } else {
                    let _ = write!(out, "\\U{code:08x}");
                }
            }
        }
    }
    out.push('"');
    out
}

fn dot_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn dot_pen_width(edges: usize) -> usize {
    if edges >= 100 {
        5
    } else if edges >= 25 {
        4
    } else if edges >= 5 {
        3
    } else if edges >= 2 {
        2
    } else {
        1
    }
}
