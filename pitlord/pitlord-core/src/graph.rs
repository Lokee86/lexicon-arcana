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
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct CommunityPath {
    pub path: String,
    pub count: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ArchitectureCommunity {
    pub id: String,
    pub size: usize,
    pub internal_edges: usize,
    pub external_edges: usize,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub top_paths: Vec<CommunityPath>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub sample_nodes: Vec<Node>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ArchitectureSummary {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub path_prefix: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub relations: Vec<String>,
    pub min_community_size: usize,
    pub total_nodes: usize,
    pub total_edges: usize,
    pub community_count: usize,
    pub returned: usize,
    pub truncated: bool,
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
