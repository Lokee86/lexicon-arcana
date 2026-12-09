use std::collections::BTreeSet;
use std::path::Path;

use pitlord_core::{GraphSource, LoadOptions, Node, PitlordError};

use crate::evaluate::normalize_path;

/// Extracts sorted, deduplicated normalized paths for `file` nodes.
pub fn extract_code_files(nodes: &[Node]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    for node in nodes {
        if node.kind == "file" {
            let file = normalize_path(&node.path);
            if !file.is_empty() {
                seen.insert(file);
            }
        }
    }
    seen.into_iter().collect()
}

/// Queries Arcana `file` nodes via `GraphSource` (`source_prefixes = ["."]`, no outgoing edges).
pub fn load_code_files(
    source: &dyn GraphSource,
    snapshot: &Path,
) -> Result<Vec<String>, PitlordError> {
    let graph = source
        .load_graph_with_options(
            snapshot,
            &LoadOptions {
                source_prefixes: vec![".".to_owned()],
                outgoing_prefixes: Vec::new(),
                relation_filter: Vec::new(),
            },
        )
        .map_err(|err| PitlordError::arcana(format!("load Arcana code files: {err}")))?;
    Ok(extract_code_files(&graph.sources))
}
