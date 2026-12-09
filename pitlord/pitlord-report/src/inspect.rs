use std::io::{self, BufWriter, Write};

use pitlord_core::ArchitectureSummary;

use crate::format::{BUF_CAPACITY, display_node, write_json_pretty};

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
        "Architecture: {} nodes, {} edges, {} communities ({} returned).",
        summary.total_nodes, summary.total_edges, summary.community_count, summary.returned,
    )?;
    if !summary.path_prefix.is_empty() {
        writeln!(buf, "Path prefix: {}", summary.path_prefix)?;
    }
    if !summary.relations.is_empty() {
        writeln!(buf, "Relations: {}", summary.relations.join(", "))?;
    }

    for (index, community) in summary.communities.iter().enumerate() {
        if community.id.is_empty() {
            writeln!(
                buf,
                "\nCommunity {}: {} nodes, {} internal edges, {} external edges",
                index + 1,
                community.size,
                community.internal_edges,
                community.external_edges,
            )?;
        } else {
            writeln!(
                buf,
                "\nCommunity {} ({}): {} nodes, {} internal edges, {} external edges",
                index + 1,
                community.id,
                community.size,
                community.internal_edges,
                community.external_edges,
            )?;
        }
        if !community.top_paths.is_empty() {
            let paths = community
                .top_paths
                .iter()
                .map(|path| format!("{} ({})", path.path, path.count))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(buf, "  Paths: {paths}")?;
        }
        if !community.sample_nodes.is_empty() {
            let nodes = community
                .sample_nodes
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
