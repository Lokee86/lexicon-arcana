use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize};

use crate::error::PitlordError;

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub struct Span {
    pub path: String,
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub node_id: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub key: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub identity: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub path: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Relationship {
    pub relation: String,
    pub node: Node,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Graph {
    pub sources: Vec<Node>,
    pub outgoing: BTreeMap<u32, Vec<Relationship>>,
    pub relationships: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LoadOptions {
    pub source_prefixes: Vec<String>,
    pub outgoing_prefixes: Vec<String>,
    /// Optional relation filter: when non-empty, only relationships matching one of these
    /// relation names are materialized into `Graph.outgoing` (while `Graph.relationships`
    /// still counts all outgoing edges for report summary parity).
    pub relation_filter: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct CommunityPath {
    pub path: String,
    pub node_count: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ArchitectureCommunity {
    pub community_id: u32,
    pub node_count: usize,
    pub edge_count: usize,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub relation_counts: BTreeMap<String, usize>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub incoming_boundary_counts: BTreeMap<String, usize>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub outgoing_boundary_counts: BTreeMap<String, usize>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub kind_counts: BTreeMap<String, usize>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub paths: Vec<CommunityPath>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub representative_nodes: Vec<Node>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ArchitectureSummary {
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub path_prefix: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub relations: Vec<String>,
    pub node_count: usize,
    pub internal_edge_count: usize,
    pub boundary_edge_count: usize,
    pub component_count: usize,
    pub community_count: usize,
    pub returned: usize,
    pub truncated: bool,
    pub min_community_size: usize,
    pub excluded_node_count: usize,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub communities: Vec<ArchitectureCommunity>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct InspectOptions {
    pub path_prefix: String,
    pub relations: Vec<String>,
    pub min_community_size: usize,
    pub limit: usize,
}

/// Abstract read-only repository graph boundary (in-process Arcana or mock in tests).
pub trait GraphSource {
    fn load_graph_with_options(
        &self,
        snapshot: &Path,
        options: &LoadOptions,
    ) -> Result<Graph, PitlordError>;

    fn load_graph(&self, snapshot: &Path, path_prefixes: &[String]) -> Result<Graph, PitlordError> {
        self.load_graph_with_options(
            snapshot,
            &LoadOptions {
                source_prefixes: path_prefixes.to_vec(),
                outgoing_prefixes: path_prefixes.to_vec(),
                relation_filter: Vec::new(),
            },
        )
    }

    fn resolve_qualified(&self, snapshot: &Path, qualified: &str) -> Result<Vec<Node>, PitlordError>;

    fn has_qualified_relationship(
        &self,
        snapshot: &Path,
        source_qualified: &str,
        relation: &str,
        target_qualified: &str,
    ) -> Result<bool, PitlordError>;

    fn inspect_architecture(
        &self,
        snapshot: &Path,
        options: &InspectOptions,
    ) -> Result<ArchitectureSummary, PitlordError>;

    /// Optional fast file-content digest map (`normalized path -> content_id`) for change-aware
    /// snapshot diff scoping (P9). Returns `None` when unsupported by a mock/source.
    fn load_file_digests(
        &self,
        _snapshot: &Path,
    ) -> Result<Option<BTreeMap<String, u64>>, PitlordError> {
        Ok(None)
    }
}

/// Canonical Go `loadSourceNodes` ordering: `(Path, Name, NodeID)` ASC.
pub fn sort_nodes_canonically(nodes: &mut [Node]) {
    nodes.sort_unstable_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.node_id.cmp(&b.node_id))
    });
}
