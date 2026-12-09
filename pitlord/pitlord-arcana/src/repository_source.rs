use std::collections::BTreeMap;
use std::path::Path;

use arcana::repository::{
    ArchitectureSummaryOptions, CatalogueEntry, NodeKind, REPOSITORY_MANIFEST_FILE, RelationKind,
    RepositoryQuerySnapshot, edge_kind_to_relation, relation_to_edge_kind,
};
use arcana::synthetic::NodeId;
use pitlord_core::path::{matches_path_prefixes, qualified_node_name, split_qualified_name};
use pitlord_core::{
    ArchitectureCommunity, ArchitectureSummary, CommunityPath, Graph, GraphSource, InspectOptions,
    LoadOptions, Node, PitlordError, Relationship, Span, sort_nodes_canonically,
};
use rustc_hash::FxHashMap;

/// In-process Arcana `GraphSource`.
/// Uses `RepositoryQuerySnapshot` directly for graph loading, qualified lookups,
/// file digests, and architecture summary (zero IPC, zero JSON round-trips).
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

fn owned_counts(counts: BTreeMap<&'static str, usize>) -> BTreeMap<String, usize> {
    counts
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

fn parse_relation_mask(filter: &[String]) -> Option<u32> {
    if filter.is_empty() {
        return None;
    }
    let mut mask = 0u32;
    for name in filter {
        if let Some(rel) = RelationKind::parse(name) {
            mask |= 1u32 << (relation_to_edge_kind(&rel).0 - 1);
        }
    }
    Some(mask)
}

fn build_dense_outgoing(
    ids: &[u32],
    dense: &[Node],
    graph: &arcana::snapshot::GraphSnapshot,
    relation_mask: Option<u32>,
) -> Result<Vec<(u32, Vec<Relationship>, usize)>, PitlordError> {
    let mut out = Vec::with_capacity(ids.len());
    for &src_id in ids {
        let iter = graph
            .forward_neighbors_iter(NodeId(src_id))
            .map_err(|e| PitlordError::arcana(format!("read Arcana neighbors: {e}")))?;
        let mut rels = Vec::new();
        let mut count = 0usize;
        for neighbor in iter {
            let relation = edge_kind_to_relation(neighbor.kind).ok_or_else(|| {
                PitlordError::arcana(format!("unknown Arcana edge kind {}", neighbor.kind.0))
            })?;
            count += 1;
            if let Some(mask) = relation_mask {
                if (mask & (1u32 << (neighbor.kind.0 - 1))) == 0 {
                    continue;
                }
            }
            let dst_id = neighbor.node.0;
            let dst_node = dense.get(dst_id as usize).cloned().ok_or_else(|| {
                PitlordError::arcana(format!("catalogue is missing graph node {dst_id}"))
            })?;
            rels.push(Relationship {
                relation: relation.as_str().to_owned(),
                node: dst_node,
            });
        }
        out.push((src_id, rels, count));
    }
    Ok(out)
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
        let full_repo = options
            .source_prefixes
            .iter()
            .any(|prefix| prefix.is_empty() || prefix == ".");

        let (mut sources, dense_nodes, sparse_nodes) = if full_repo {
            let entries = snap
                .load_all_entries()
                .map_err(|e| PitlordError::arcana(format!("read Arcana nodes: {e}")))?;
            let dense: Vec<Node> = entries.iter().map(catalogue_entry_to_node).collect();
            let sources = dense.clone();
            (sources, Some(dense), FxHashMap::default())
        } else {
            let mut unique_ids = Vec::new();
            let mut seen = rustc_hash::FxHashSet::default();
            for prefix in &options.source_prefixes {
                let ids = snap
                    .node_ids_by_path_prefix(prefix)
                    .map_err(|e| PitlordError::arcana(format!("list Arcana nodes: {e}")))?;
                for id in ids {
                    if seen.insert(id.0) {
                        unique_ids.push(id);
                    }
                }
            }
            let entries = snap
                .load_entries(&unique_ids)
                .map_err(|e| PitlordError::arcana(format!("read Arcana nodes: {e}")))?;
            let mut by_id = FxHashMap::default();
            by_id.reserve(entries.len());
            let mut sources = Vec::with_capacity(entries.len());
            for entry in &entries {
                let node = catalogue_entry_to_node(entry);
                by_id.insert(node.node_id, node.clone());
                sources.push(node);
            }
            (sources, None, by_id)
        };

        sort_nodes_canonically(&mut sources);

        let mut outgoing: BTreeMap<u32, Vec<Relationship>> = BTreeMap::new();
        let mut total_relationships = 0usize;

        if !options.outgoing_prefixes.is_empty() {
            let relation_mask = parse_relation_mask(&options.relation_filter);
            let graph = snap.graph();
            let outgoing_all = options
                .outgoing_prefixes
                .iter()
                .any(|prefix| prefix.is_empty() || prefix == ".");

            if let Some(dense) = dense_nodes.as_ref() {
                let matching_ids: Vec<u32> = if outgoing_all {
                    (0..dense.len() as u32).collect()
                } else {
                    dense
                        .iter()
                        .filter(|src| matches_path_prefixes(&src.path, &options.outgoing_prefixes))
                        .map(|src| src.node_id)
                        .collect()
                };
                let workers = std::thread::available_parallelism()
                    .map(usize::from)
                    .unwrap_or(1)
                    .clamp(1, 8);
                let pairs: Vec<(u32, Vec<Relationship>, usize)> =
                    if workers <= 1 || matching_ids.len() < 16_384 {
                        build_dense_outgoing(&matching_ids, dense, graph, relation_mask)?
                    } else {
                        let chunk_size = matching_ids.len().div_ceil(workers);
                        std::thread::scope(|scope| {
                            let handles = matching_ids
                                .chunks(chunk_size)
                                .map(|chunk| {
                                    scope.spawn(move || {
                                        build_dense_outgoing(chunk, dense, graph, relation_mask)
                                    })
                                })
                                .collect::<Vec<_>>();
                            let mut combined = Vec::with_capacity(matching_ids.len());
                            for handle in handles {
                                let part = handle.join().map_err(|_| {
                                    PitlordError::arcana("outgoing edge loader worker panicked")
                                })??;
                                combined.extend(part);
                            }
                            Ok::<_, PitlordError>(combined)
                        })?
                    };
                for (src_id, rels, count) in pairs {
                    total_relationships += count;
                    outgoing.insert(src_id, rels);
                }
            } else {
                let mut target_cache: FxHashMap<u32, Node> = sparse_nodes;
                let mut missing_targets = Vec::new();
                let mut missing_seen = rustc_hash::FxHashSet::default();
                for src in &sources {
                    if !outgoing_all
                        && !matches_path_prefixes(&src.path, &options.outgoing_prefixes)
                    {
                        continue;
                    }
                    let iter = graph
                        .forward_neighbors_iter(NodeId(src.node_id))
                        .map_err(|e| PitlordError::arcana(format!("read Arcana neighbors: {e}")))?;
                    for neighbor in iter {
                        if let Some(mask) = relation_mask {
                            if (mask & (1u32 << (neighbor.kind.0 - 1))) == 0 {
                                continue;
                            }
                        }
                        let dst_id = neighbor.node.0;
                        if !target_cache.contains_key(&dst_id) && missing_seen.insert(dst_id) {
                            missing_targets.push(neighbor.node);
                        }
                    }
                }
                if !missing_targets.is_empty() {
                    let fetched = snap
                        .load_entries(&missing_targets)
                        .map_err(|e| PitlordError::arcana(format!("read Arcana targets: {e}")))?;
                    for entry in &fetched {
                        let node = catalogue_entry_to_node(entry);
                        target_cache.insert(node.node_id, node);
                    }
                }

                for src in &sources {
                    if !outgoing_all
                        && !matches_path_prefixes(&src.path, &options.outgoing_prefixes)
                    {
                        continue;
                    }
                    let iter = graph
                        .forward_neighbors_iter(NodeId(src.node_id))
                        .map_err(|e| PitlordError::arcana(format!("read Arcana neighbors: {e}")))?;
                    let mut rels = Vec::new();
                    for neighbor in iter {
                        let relation = edge_kind_to_relation(neighbor.kind).ok_or_else(|| {
                            PitlordError::arcana(format!(
                                "unknown Arcana edge kind {}",
                                neighbor.kind.0
                            ))
                        })?;
                        total_relationships += 1;
                        if let Some(mask) = relation_mask {
                            if (mask & (1u32 << (neighbor.kind.0 - 1))) == 0 {
                                continue;
                            }
                        }
                        let dst_id = neighbor.node.0;
                        let dst_node = target_cache.get(&dst_id).cloned().ok_or_else(|| {
                            PitlordError::arcana(format!(
                                "catalogue is missing graph node {dst_id}"
                            ))
                        })?;
                        rels.push(Relationship {
                            relation: relation.as_str().to_owned(),
                            node: dst_node,
                        });
                    }
                    outgoing.insert(src.node_id, rels);
                }
            }
        }

        Ok(Graph {
            sources,
            outgoing,
            relationships: total_relationships,
        })
    }

    fn resolve_qualified(
        &self,
        snapshot: &Path,
        qualified: &str,
    ) -> Result<Vec<Node>, PitlordError> {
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
        let wanted = RelationKind::parse(relation).ok_or_else(|| {
            PitlordError::invalid(format!("unknown Arcana relation \"{relation}\""))
        })?;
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
        let snap = open_query_snapshot(snapshot)?;

        let min_community_size = if options.min_community_size == 0 {
            2
        } else {
            options.min_community_size
        };
        let limit = if options.limit == 0 {
            20
        } else {
            options.limit
        };
        let path_prefix = if options.path_prefix.is_empty() || options.path_prefix == "." {
            None
        } else {
            Some(options.path_prefix.clone())
        };
        let relations = if options.relations.is_empty() {
            None
        } else {
            Some(options.relations.clone())
        };

        let summary = snap
            .architecture_summary(&ArchitectureSummaryOptions {
                path_prefix,
                relations,
                min_community_size: Some(min_community_size),
                limit: Some(limit),
            })
            .map_err(|e| {
                PitlordError::arcana(format!("Arcana operation architecture_summary failed: {e}"))
            })?;

        Ok(ArchitectureSummary {
            path_prefix: summary.path_prefix.unwrap_or_default(),
            relations: summary.relations.into_iter().map(str::to_owned).collect(),
            node_count: summary.node_count,
            internal_edge_count: summary.internal_edge_count,
            boundary_edge_count: summary.boundary_edge_count,
            component_count: summary.component_count,
            community_count: summary.community_count,
            returned: summary.returned,
            truncated: summary.truncated,
            min_community_size: summary.min_community_size,
            excluded_node_count: summary.excluded_node_count,
            communities: summary
                .communities
                .into_iter()
                .map(|c| ArchitectureCommunity {
                    community_id: c.community_id,
                    node_count: c.node_count,
                    edge_count: c.edge_count,
                    relation_counts: owned_counts(c.relation_counts),
                    incoming_boundary_counts: owned_counts(c.incoming_boundary_counts),
                    outgoing_boundary_counts: owned_counts(c.outgoing_boundary_counts),
                    kind_counts: owned_counts(c.kind_counts),
                    paths: c
                        .paths
                        .into_iter()
                        .map(|p| CommunityPath {
                            path: p.path,
                            node_count: p.node_count,
                        })
                        .collect(),
                    representative_nodes: c
                        .representative_nodes
                        .iter()
                        .map(catalogue_entry_to_node)
                        .collect(),
                })
                .collect(),
        })
    }

    fn load_file_digests(
        &self,
        snapshot: &Path,
    ) -> Result<Option<BTreeMap<String, u64>>, PitlordError> {
        let snap = open_query_snapshot(snapshot)?;
        let ids = snap
            .node_ids_by_kind(&NodeKind::File)
            .map_err(|e| PitlordError::arcana(format!("list Arcana file nodes: {e}")))?;
        let mut digests = BTreeMap::new();
        for id in ids {
            if let Some(entry) = snap
                .entry(id)
                .map_err(|e| PitlordError::arcana(format!("read Arcana file node: {e}")))?
            {
                let digest = entry
                    .fact
                    .content_id
                    .map(|c| c.as_u64())
                    .unwrap_or(entry.fact.key.as_u64());
                digests.insert(entry.fact.path, digest);
            }
        }
        Ok(Some(digests))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use arcana::protocol::ProtocolSnapshot;
    use arcana::repository::{
        ContentId, EdgeFact, NodeFact, NodeKey, PublishRepositorySnapshot, RepositoryFacts,
        compile_repository_facts, publish_repository_snapshot,
    };
    use arcana::repository_store::write_repository_store;
    use arcana::snapshot::publish_snapshot;
    use arcana::storage::write_packed;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static SEQ: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "pitlord-arcana-test-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn node(key: u64, kind: NodeKind, path: &str, name: &str, content_id: Option<u64>) -> NodeFact {
        NodeFact {
            key: NodeKey::from_u64(key),
            external_identity: None,
            kind,
            path: path.to_owned(),
            name: name.to_owned(),
            qualified_name: format!("{path}::{name}"),
            content_id: content_id.map(ContentId::from_u64),
            span: None,
        }
    }

    fn edge(source: u64, target: u64, relation: RelationKind) -> EdgeFact {
        EdgeFact {
            source: NodeKey::from_u64(source),
            target: NodeKey::from_u64(target),
            relation,
            span: None,
        }
    }

    fn sample_facts() -> RepositoryFacts {
        RepositoryFacts {
            nodes: vec![
                node(1, NodeKind::Repository, "repo", "repo", None),
                node(
                    2,
                    NodeKind::File,
                    "src/api/handler.rs",
                    "handler.rs",
                    Some(0x1111),
                ),
                node(3, NodeKind::File, "src/core/engine.rs", "engine.rs", None),
                node(4, NodeKind::Function, "src/api/handler.rs", "handle", None),
                node(5, NodeKind::Function, "src/core/engine.rs", "run", None),
                node(6, NodeKind::Function, "src/core/store.rs", "save", None),
                node(7, NodeKind::Function, "src/util/log.rs", "trace", None),
            ],
            edges: vec![
                edge(2, 4, RelationKind::Defines),
                edge(3, 5, RelationKind::Defines),
                edge(4, 5, RelationKind::Calls),
                edge(5, 6, RelationKind::Calls),
                edge(4, 3, RelationKind::Imports),
                edge(7, 5, RelationKind::ObservedCalls),
            ],
            unresolved: Vec::new(),
        }
    }

    fn publish_test_snapshot(dir: &Path, facts: &RepositoryFacts) {
        let compiled = compile_repository_facts(facts).unwrap();
        write_packed(dir.join("graph.arcana"), &compiled.dataset).unwrap();
        publish_snapshot(dir.join("graph.manifest"), "graph.arcana", None, 7).unwrap();
        write_repository_store(dir.join("repository.arcana"), facts).unwrap();
        publish_repository_snapshot(
            dir.join(REPOSITORY_MANIFEST_FILE),
            PublishRepositorySnapshot {
                graph_manifest_file: Path::new("graph.manifest"),
                repository_store_file: Path::new("repository.arcana"),
                adapter_name: "test",
                adapter_version: "1",
                created_unix_seconds: 7,
            },
        )
        .unwrap();
    }

    #[test]
    fn inspect_architecture_matches_protocol_snapshot_json_one_to_one() {
        let temp = TempDir::new();
        publish_test_snapshot(&temp.0, &sample_facts());

        let source = RepositoryGraphSource::new();
        let protocol = ProtocolSnapshot::open(&temp.0).unwrap();

        for (options, req_json) in [
            (
                InspectOptions::default(),
                r#"{"id":1,"op":"architecture_summary","min_community_size":2,"limit":20}"#,
            ),
            (
                InspectOptions {
                    path_prefix: "src/core".to_owned(),
                    relations: vec!["calls".to_owned(), "observed-calls".to_owned()],
                    min_community_size: 1,
                    limit: 5,
                },
                r#"{"id":2,"op":"architecture_summary","path_prefix":"src/core","relations":["calls","observed-calls"],"min_community_size":1,"limit":5}"#,
            ),
        ] {
            let direct = source.inspect_architecture(&temp.0, &options).unwrap();
            let resp = protocol.handle_line(req_json);
            assert_eq!(resp["ok"], serde_json::json!(true), "response: {resp}");
            let from_protocol: ArchitectureSummary =
                serde_json::from_value(resp["result"].clone()).unwrap();
            assert_eq!(direct, from_protocol);
        }
    }

    #[test]
    fn relation_filter_skips_unmatched_edges_preserving_relationship_count() {
        let temp = TempDir::new();
        publish_test_snapshot(&temp.0, &sample_facts());

        let source = RepositoryGraphSource::new();
        let full = source
            .load_graph_with_options(
                &temp.0,
                &LoadOptions {
                    source_prefixes: vec!["src".to_owned()],
                    outgoing_prefixes: vec!["src".to_owned()],
                    relation_filter: Vec::new(),
                },
            )
            .unwrap();
        let filtered = source
            .load_graph_with_options(
                &temp.0,
                &LoadOptions {
                    source_prefixes: vec!["src".to_owned()],
                    outgoing_prefixes: vec!["src".to_owned()],
                    relation_filter: vec!["calls".to_owned()],
                },
            )
            .unwrap();

        assert_eq!(full.relationships, 6);
        assert_eq!(filtered.relationships, full.relationships);
        assert_eq!(filtered.sources, full.sources);

        let kept_relations: Vec<&str> = filtered
            .outgoing
            .values()
            .flat_map(|rels| rels.iter().map(|r| r.relation.as_str()))
            .collect();
        assert_eq!(kept_relations, vec!["calls", "calls"]);
    }

    #[test]
    fn load_file_digests_returns_content_id_or_node_key_fallback() {
        let temp = TempDir::new();
        publish_test_snapshot(&temp.0, &sample_facts());

        let source = RepositoryGraphSource::new();
        let digests = source
            .load_file_digests(&temp.0)
            .unwrap()
            .expect("file digests supported");

        let mut expected = BTreeMap::new();
        expected.insert("src/api/handler.rs".to_owned(), 0x1111);
        expected.insert("src/core/engine.rs".to_owned(), 3);
        assert_eq!(digests, expected);
    }
}
