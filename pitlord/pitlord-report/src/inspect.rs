use std::io::{self, BufWriter, Write};

use pitlord_core::ArchitectureSummary;

use crate::format::{BUF_CAPACITY, display_node, format_counts, write_json_pretty};

pub fn write_architecture_json<W: Write>(
    writer: W,
    summary: &ArchitectureSummary,
) -> io::Result<()> {
    write_json_pretty(writer, summary)
}

pub fn write_architecture_text<W: Write>(
    writer: W,
    summary: &ArchitectureSummary,
) -> io::Result<()> {
    let mut buf = BufWriter::with_capacity(BUF_CAPACITY, writer);
    writeln!(
        buf,
        "Architecture: {} nodes, {} internal edges, {} boundary edges, {} communities ({} returned).",
        summary.node_count,
        summary.internal_edge_count,
        summary.boundary_edge_count,
        summary.community_count,
        summary.returned,
    )?;
    if !summary.path_prefix.is_empty() {
        writeln!(buf, "Path prefix: {}", summary.path_prefix)?;
    }
    if !summary.relations.is_empty() {
        writeln!(buf, "Relations: {}", summary.relations.join(", "))?;
    }

    for community in &summary.communities {
        writeln!(
            buf,
            "\nCommunity {}: {} nodes, {} edges",
            community.community_id, community.node_count, community.edge_count,
        )?;
        if !community.relation_counts.is_empty() {
            writeln!(buf, "  Relations: {}", format_counts(&community.relation_counts))?;
        }
        if !community.incoming_boundary_counts.is_empty() {
            writeln!(
                buf,
                "  Incoming boundary: {}",
                format_counts(&community.incoming_boundary_counts)
            )?;
        }
        if !community.outgoing_boundary_counts.is_empty() {
            writeln!(
                buf,
                "  Outgoing boundary: {}",
                format_counts(&community.outgoing_boundary_counts)
            )?;
        }
        if !community.paths.is_empty() {
            let paths = community
                .paths
                .iter()
                .map(|path| format!("{} ({})", path.path, path.node_count))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(buf, "  Paths: {paths}")?;
        }
        if !community.representative_nodes.is_empty() {
            let nodes = community
                .representative_nodes
                .iter()
                .map(|node| format!("{} [{}]", display_node(node), node.path))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(buf, "  Representatives: {nodes}")?;
        }
    }

    if summary.truncated {
        writeln!(
            buf,
            "\nResult truncated; increase --limit to inspect more communities.",
        )?;
    }
    buf.flush()
}
