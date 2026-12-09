use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arcana::protocol::ProtocolSnapshot;
use arcana::repository::{
    CatalogueEntry, REPOSITORY_MANIFEST_FILE, RelationKind, RepositoryQuerySnapshot,
    edge_kind_to_relation,
};
use arcana::synthetic::NodeId;
use pitlord_core::path::{matches_path_prefixes, qualified_node_name, split_qualified_name};
use pitlord_core::{
    ArchitectureSummary, Graph, GraphSource, InspectOptions, LoadOptions, Node, PitlordError,
    Relationship, Span, sort_nodes_canonically,
};

/// In-process Arcana `GraphSource`.
/// Uses `RepositoryQuerySnapshot` directly for graph loading & qualified lookups (zero IPC,
/// zero 10k-neighbor truncation), and `ProtocolSnapshot` in-process for `architecture_summary`.
#[derive(Clone, Copy, Debug, Default)]
pub struct RepositoryGraphSource;

impl RepositoryGraphSource {
    pub fn new() -> Self {
        Self
    }
}

fn catalogue_entry_to_node(entry: &CatalogueEntry) -> Node {
    Node {
        node_id: entry.node_id.0,
        key: format!("{:016x}", entry.fact.key.0),
        identity: entry.fact.external_identity.clone().unwrap_or_default(),
        kind: entry.fact.kind.as_str().to_owned(),
        path: entry.fact.path.clone(),
        name: entry.fact.name.clone(),
        span: entry.fact.span.as_ref().map(|s| Span {
            path: s.path.clone(),
            start_line: s.start_line,
            start_column: s.start_column,
            end_line: s.end_line,
            end_column: s.end_column,
        }),
    }
}

fn open_query_snapshot(snapshot: &Path) -> Result<RepositoryQuerySnapshot, PitlordError> {
    if snapshot.as_os_str().is_empty() {
        return Err(PitlordError::invalid("Arcana snapshot is required"));
    }
    RepositoryQuerySnapshot::open(snapshot.join(REPOSITORY_MANIFEST_FILE))
        .map_err(|e| PitlordError::arcana(format!("open Arcana snapshot: {e}")))
}

impl GraphSource for RepositoryGraphSource {
    fn load_graph_with_options(
        &self,
        snapshot: &Path,
        options: &LoadOptions,
    ) -> Result<Graph, PitlordError> {
        if snapshot.as_os_str().is_empty() {
            return Err(PitlordError::invalid("Arcana snapshot is required"));
        }
        if options.source_prefixes.is_empty() {
            return Err(PitlordError::invalid(
                "at least one source path prefix is required",
            ));
        }

        let snap = open_query_snapshot(snapshot)?;
        let mut by_id: HashMap<u32, Node> = HashMap::new();

        for prefix in &options.source_prefixes {
            let query_prefix = if prefix == "." { "" } else { prefix.as_str() };
            let ids: Vec<NodeId> = if query_prefix.is_empty() {
                (0..snap.len()).map(|i| NodeId(i as u32)).collect()
            } else {
                snap.node_ids_by_path_prefix(query_prefix)
                    .map_err(|e| PitlordError::arcana(format!("list Arcana nodes: {e}")))?
            };
            for id in ids {
                if let std::collections::hash_map::Entry::Vacant(slot) = by_id.entry(id.0) {
                    if let Some(entry) = snap
                        .entry(id)
                        .map_err(|e| PitlordError::arcana(format!("read Arcana node: {e}")))?
                    {
                        slot.insert(catalogue_entry_to_node(&entry));
                    }
                }
            }
        }

        let mut sources: Vec<Node> = by_id.values().cloned().collect();
        sort_nodes_canonically(&mut sources);

        let mut outgoing: BTreeMap<u32, Vec<Relationship>> = BTreeMap::new();
        let mut total_relationships = 0usize;

        if !options.outgoing_prefixes.is_empty() {
            let graph = snap.graph();
            let mut target_cache: HashMap<u32, Node> = by_id;

            for src in &sources {
                if !matches_path_prefixes(&src.path, &options.outgoing_prefixes) {
                    continue;
                }
                let iter = graph
                    .forward_neighbors_iter(NodeId(src.node_id))
                    .map_err(|e| PitlordError::arcana(format!("read Arcana neighbors: {e}")))?;

                let mut rels = Vec::new();
                for neighbor in iter {
                    let relation = edge_kind_to_relation(neighbor.kind).ok_or_else(|| {
                        PitlordError::arcana(format!("unknown Arcana edge kind {}", neighbor.kind.0))
                    })?;
                    let dst_id = neighbor.node.0;
                    let dst_node = if let Some(cached) = target_cache.get(&dst_id) {
                        cached.clone()
                    } else {
                        let entry = snap
                            .entry(neighbor.node)
                            .map_err(|e| PitlordError::arcana(format!("read Arcana target: {e}")))?
                            .ok_or_else(|| {
                                PitlordError::arcana(format!(
                                    "catalogue is missing graph node {dst_id}"
                                ))
                            })?;
                        let node = catalogue_entry_to_node(&entry);
                        target_cache.insert(dst_id, node.clone());
                        node
                    };
                    rels.push(Relationship {
                        relation: relation.as_str().to_owned(),
                        node: dst_node,
                    });
                }
                total_relationships += rels.len();
                outgoing.insert(src.node_id, rels);
            }
        }

        Ok(Graph {
            sources,
            outgoing,
            relationships: total_relationships,
        })
    }

    fn resolve_qualified(&self, snapshot: &Path, qualified: &str) -> Result<Vec<Node>, PitlordError> {
        let (path, name) = split_qualified_name(qualified)?;
        let snap = open_query_snapshot(snapshot)?;

        let by_name = snap
            .node_ids_by_name(&name)
            .map_err(|e| PitlordError::arcana(format!("resolve_symbol by name: {e}")))?;
        let by_path = snap
            .node_ids_by_path(&path)
            .map_err(|e| PitlordError::arcana(format!("resolve_symbol by path: {e}")))?;

        let mut i = 0;
        let mut j = 0;
        let mut nodes = Vec::new();
        while i < by_name.len() && j < by_path.len() {
            match by_name[i].cmp(&by_path[j]) {
                std::cmp::Ordering::Equal => {
                    if let Some(entry) = snap
                        .entry(by_name[i])
                        .map_err(|e| PitlordError::arcana(format!("read Arcana node: {e}")))?
                    {
                        nodes.push(catalogue_entry_to_node(&entry));
                    }
                    i += 1;
                    j += 1;
                }
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
            }
        }
        Ok(nodes)
    }

    fn has_qualified_relationship(
        &self,
        snapshot: &Path,
        source_qualified: &str,
        relation: &str,
        target_qualified: &str,
    ) -> Result<bool, PitlordError> {
        let wanted = RelationKind::parse(relation)
            .ok_or_else(|| PitlordError::invalid(format!("unknown Arcana relation \"{relation}\"")))?;
        let sources = self.resolve_qualified(snapshot, source_qualified)?;
        if sources.is_empty() {
            return Ok(false);
        }
        let snap = open_query_snapshot(snapshot)?;
        let graph = snap.graph();
        for src in &sources {
            let iter = graph
                .forward_neighbors_iter(NodeId(src.node_id))
                .map_err(|e| PitlordError::arcana(format!("read Arcana neighbors: {e}")))?;
            for neighbor in iter {
                let Some(rel) = edge_kind_to_relation(neighbor.kind) else {
                    continue;
                };
                if rel != wanted {
                    continue;
                }
                if let Some(entry) = snap
                    .entry(neighbor.node)
                    .map_err(|e| PitlordError::arcana(format!("read Arcana target: {e}")))?
                {
                    let node = catalogue_entry_to_node(&entry);
                    if qualified_node_name(&node) == target_qualified {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    fn inspect_architecture(
        &self,
        snapshot: &Path,
        options: &InspectOptions,
    ) -> Result<ArchitectureSummary, PitlordError> {
        if snapshot.as_os_str().is_empty() {
            return Err(PitlordError::invalid("Arcana snapshot is required"));
        }
        let session = ProtocolSnapshot::open(snapshot)
            .map_err(|e| PitlordError::arcana(format!("open Arcana protocol snapshot: {e}")))?;

        let min_community_size = if options.min_community_size == 0 {
            2
        } else {
            options.min_community_size
        };
        let limit = if options.limit == 0 { 20 } else { options.limit };

        let mut req = serde_json::Map::new();
        req.insert("id".into(), serde_json::Value::String("architecture".into()));
        req.insert(
            "op".into(),
            serde_json::Value::String("architecture_summary".into()),
        );
        if !options.path_prefix.is_empty() && options.path_prefix != "." {
            req.insert(
                "path_prefix".into(),
                serde_json::Value::String(options.path_prefix.clone()),
            );
        }
        if !options.relations.is_empty() {
            req.insert(
                "relations".into(),
                serde_json::Value::Array(
                    options
                        .relations
                        .iter()
                        .cloned()
                        .map(serde_json::Value::String)
                        .collect(),
                ),
            );
        }
        req.insert(
            "min_community_size".into(),
            serde_json::Value::from(min_community_size),
        );
        req.insert("limit".into(), serde_json::Value::from(limit));

        let line = serde_json::Value::Object(req).to_string();
        let resp = session.handle_line(&line);
        if resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            let code = resp
                .pointer("/error/code")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let msg = resp
                .pointer("/error/message")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown Arcana error");
            return Err(PitlordError::arcana(format!(
                "Arcana operation architecture_summary failed ({code}): {msg}"
            )));
        }
        let result = resp.get("result").cloned().unwrap_or(serde_json::Value::Null);
        let summary: ArchitectureSummary = serde_json::from_value(result).map_err(|e| {
            PitlordError::arcana(format!("decode Arcana architecture summary: {e}"))
        })?;
        if summary.returned != summary.communities.len() {
            return Err(PitlordError::arcana(format!(
                "Arcana architecture summary reported {} communities but returned {}",
                summary.returned,
                summary.communities.len()
            )));
        }
        Ok(summary)
    }
}
