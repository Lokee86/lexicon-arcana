use pitlord_core::path::posix_dir;
use pitlord_core::{
    Disposition, Evidence, Finding, Graph, PitlordError, Scope, Severity, finding_id,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::{FileId, PreparedScanGraph, RegionId, normalized_unit_path};

pub const DETECTOR_BOUNDARY_BYPASS: &str = "boundary-bypass";

const MINIMUM_BYPASS_GATEWAY_PEERS: usize = 3;
const MAXIMUM_BYPASS_SHARE: f64 = 0.34;
const MAXIMUM_BYPASS_TARGET_REGIONS: usize = 2;
const MINIMUM_GATEWAY_TARGET_FILES: usize = 2;
const MINIMUM_GATEWAY_TARGET_REGION_PCT: f64 = 0.40;
const MAXIMUM_BYPASS_FINDINGS: usize = 20;

#[derive(Debug, Default)]
pub struct BoundaryBypassAnalyzer;

impl Analyzer for BoundaryBypassAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: DETECTOR_BOUNDARY_BYPASS.to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: true,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        if let Some(prepared) = ctx.prepared {
            return Ok(detect_boundary_bypass_with_prepared(
                ctx.graph,
                prepared,
                ctx.path_prefix,
            ));
        }
        let prepared = PreparedScanGraph::build(ctx.graph);
        Ok(detect_boundary_bypass_with_prepared(
            ctx.graph,
            &prepared,
            ctx.path_prefix,
        ))
    }
}

pub fn detect_boundary_bypass(graph: &Graph, scope_path: &str) -> Vec<Finding> {
    let prepared = PreparedScanGraph::build(graph);
    detect_boundary_bypass_with_prepared(graph, &prepared, scope_path)
}

pub fn detect_boundary_bypass_with_prepared(
    graph: &Graph,
    prepared: &PreparedScanGraph,
    _scope_path: &str,
) -> Vec<Finding> {
    let unit_count = prepared.file_count();
    if unit_count < MINIMUM_BYPASS_GATEWAY_PEERS + 2 {
        return Vec::new();
    }

    let edges = build_bypass_graph(graph, prepared);
    let mut candidates = boundary_bypass_candidates(&edges, prepared);
    candidates.truncate(MAXIMUM_BYPASS_FINDINGS);
    candidates
        .into_iter()
        .map(|candidate| candidate.into_finding(prepared))
        .collect()
}

struct BypassGraph {
    outgoing: Vec<FxHashMap<FileId, FxHashSet<&'static str>>>,
    incoming: Vec<FxHashSet<FileId>>,
}

struct BypassCandidate {
    source: FileId,
    gateway: FileId,
    target: FileId,
    source_region: RegionId,
    gateway_region: RegionId,
    target_region: RegionId,
    gateway_peers: usize,
    bypassers: usize,
    relations: Vec<&'static str>,
}

fn bypass_relation(relation: &str) -> Option<&'static str> {
    match relation {
        "calls" => Some("calls"),
        "reads" => Some("reads"),
        "writes" => Some("writes"),
        "depends-on" => Some("depends-on"),
        "includes" => Some("includes"),
        "converts-to" => Some("converts-to"),
        _ => None,
    }
}

fn build_bypass_graph(graph: &Graph, prepared: &PreparedScanGraph) -> BypassGraph {
    let n = prepared.file_count();
    let mut outgoing: Vec<FxHashMap<FileId, FxHashSet<&'static str>>> =
        vec![FxHashMap::default(); n];
    let mut incoming = vec![FxHashSet::default(); n];

    for source in &graph.sources {
        let source_path = normalized_unit_path(&source.path);
        let Some(&src_id) = prepared.file_by_path.get(&source_path) else {
            continue;
        };
        let Some(rels) = graph.outgoing.get(&source.node_id) else {
            continue;
        };
        for rel in rels {
            let Some(rel_name) = bypass_relation(&rel.relation) else {
                continue;
            };
            let target_path = normalized_unit_path(&rel.node.path);
            let Some(&dst_id) = prepared.file_by_path.get(&target_path) else {
                continue;
            };
            if dst_id == src_id {
                continue;
            }
            outgoing[src_id.0 as usize]
                .entry(dst_id)
                .or_default()
                .insert(rel_name);
            incoming[dst_id.0 as usize].insert(src_id);
        }
    }

    BypassGraph { outgoing, incoming }
}

fn boundary_bypass_candidates(
    edges: &BypassGraph,
    prepared: &PreparedScanGraph,
) -> Vec<BypassCandidate> {
    let semantic = &prepared.semantic_regions;
    let mut best: FxHashMap<(FileId, FileId), BypassCandidate> = FxHashMap::default();

    for (gateway_idx, downstream) in edges.outgoing.iter().enumerate() {
        if downstream.is_empty() {
            continue;
        }
        let gateway = FileId(gateway_idx as u32);
        let gateway_region = semantic.file_region[gateway_idx];
        let peer_groups = gateway_peer_groups(gateway, &edges.incoming, &semantic.file_region);

        for &target in downstream.keys() {
            let target_region = semantic.file_region[target.0 as usize];
            if gateway_region == target_region {
                continue;
            }
            if incoming_region_count(target, &edges.incoming, &semantic.file_region)
                > MAXIMUM_BYPASS_TARGET_REGIONS
            {
                continue;
            }
            let (target_files, target_share) = gateway_target_region_concentration(
                gateway,
                target_region,
                edges,
                &semantic.file_region,
            );
            if target_files < MINIMUM_GATEWAY_TARGET_FILES
                || target_share < MINIMUM_GATEWAY_TARGET_REGION_PCT
            {
                continue;
            }

            for (&source_region, peers) in &peer_groups {
                if peers.len() < MINIMUM_BYPASS_GATEWAY_PEERS
                    || source_region == gateway_region
                    || source_region == target_region
                {
                    continue;
                }
                let bypassers = direct_region_sources(
                    target,
                    source_region,
                    &edges.incoming,
                    &semantic.file_region,
                );
                if bypassers.is_empty()
                    || (bypassers.len() as f64) / (peers.len() as f64) > MAXIMUM_BYPASS_SHARE
                {
                    continue;
                }
                for &source in &bypassers {
                    if nested_file_ownership(
                        &prepared.files[source.0 as usize],
                        &prepared.files[target.0 as usize],
                    ) {
                        continue;
                    }
                    let mut relations: Vec<&'static str> = edges.outgoing[source.0 as usize]
                        .get(&target)
                        .map(|set| set.iter().copied().collect())
                        .unwrap_or_default();
                    relations.sort_unstable();
                    let candidate = BypassCandidate {
                        source,
                        gateway,
                        target,
                        source_region,
                        gateway_region,
                        target_region,
                        gateway_peers: peers.len(),
                        bypassers: bypassers.len(),
                        relations,
                    };
                    let key = (source, target);
                    let replace = match best.get(&key) {
                        None => true,
                        Some(current) => {
                            candidate.gateway_peers > current.gateway_peers
                                || (candidate.gateway_peers == current.gateway_peers
                                    && prepared.files[candidate.gateway.0 as usize]
                                        < prepared.files[current.gateway.0 as usize])
                        }
                    };
                    if replace {
                        best.insert(key, candidate);
                    }
                }
            }
        }
    }

    let mut result: Vec<BypassCandidate> = best.into_values().collect();
    result.sort_by(|lhs, rhs| {
        rhs.gateway_peers
            .cmp(&lhs.gateway_peers)
            .then_with(|| lhs.source.cmp(&rhs.source))
            .then_with(|| lhs.target.cmp(&rhs.target))
    });
    result
}

fn gateway_peer_groups(
    gateway: FileId,
    incoming: &[FxHashSet<FileId>],
    file_region: &[RegionId],
) -> FxHashMap<RegionId, Vec<FileId>> {
    let mut groups: FxHashMap<RegionId, Vec<FileId>> = FxHashMap::default();
    for &source in &incoming[gateway.0 as usize] {
        let rid = file_region[source.0 as usize];
        groups.entry(rid).or_default().push(source);
    }
    groups
}

fn direct_region_sources(
    target: FileId,
    region_id: RegionId,
    incoming: &[FxHashSet<FileId>],
    file_region: &[RegionId],
) -> Vec<FileId> {
    incoming[target.0 as usize]
        .iter()
        .copied()
        .filter(|&source| file_region[source.0 as usize] == region_id)
        .collect()
}

fn incoming_region_count(
    target: FileId,
    incoming: &[FxHashSet<FileId>],
    file_region: &[RegionId],
) -> usize {
    let mut regions = FxHashSet::default();
    for &source in &incoming[target.0 as usize] {
        regions.insert(file_region[source.0 as usize]);
    }
    regions.len()
}

fn gateway_target_region_concentration(
    gateway: FileId,
    region_id: RegionId,
    edges: &BypassGraph,
    file_region: &[RegionId],
) -> (usize, f64) {
    let downstream = &edges.outgoing[gateway.0 as usize];
    let total = downstream.len();
    if total == 0 {
        return (0, 0.0);
    }
    let matching = downstream
        .keys()
        .filter(|&&target| file_region[target.0 as usize] == region_id)
        .count();
    (matching, (matching as f64) / (total as f64))
}

pub fn nested_file_ownership(source: &str, target: &str) -> bool {
    let source_dir = posix_dir(source);
    let target_dir = posix_dir(target);
    if source_dir == "." || target_dir == "." || source_dir == target_dir {
        return false;
    }
    source_dir.starts_with(&format!("{target_dir}/"))
        || target_dir.starts_with(&format!("{source_dir}/"))
}

impl BypassCandidate {
    fn into_finding(self, prepared: &PreparedScanGraph) -> Finding {
        let source_path = &prepared.files[self.source.0 as usize];
        let gateway_path = &prepared.files[self.gateway.0 as usize];
        let target_path = &prepared.files[self.target.0 as usize];
        let source_label = &prepared.semantic_regions.labels[self.source_region.0 as usize];
        let gateway_label = &prepared.semantic_regions.labels[self.gateway_region.0 as usize];
        let target_label = &prepared.semantic_regions.labels[self.target_region.0 as usize];

        let severity = if self.gateway_peers >= 6 && self.bypassers == 1 {
            Severity::High
        } else {
            Severity::Warning
        };
        let key = format!("{source_path}\x00{gateway_path}\x00{target_path}");
        let relations = self.relations.join(", ");
        Finding {
            id: finding_id(DETECTOR_BOUNDARY_BYPASS, &key),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: DETECTOR_BOUNDARY_BYPASS.to_owned(),
            language: String::new(),
            category: String::new(),
            disposition: Disposition::Advisory,
            severity,
            scope: Scope {
                kind: "boundary-bypass".to_owned(),
                id: String::new(),
                path: source_path.clone(),
                name: "direct dependency bypass".to_owned(),
            },
            location: None,
            summary: format!("Direct dependency bypasses an established {gateway_label} intermediary"),
            rationale: format!(
                "{} peer files from {source_label} use {gateway_path} before reaching {target_label}, while only {} files in that upstream region reach the downstream target directly. The exceptional direct edge is behavioral rather than import/reference-only evidence.",
                self.gateway_peers, self.bypassers
            ),
            evidence: vec![
                Evidence {
                    kind: "bypass-edge".to_owned(),
                    message: format!("{source_path} -> {target_path} via {relations}"),
                },
                Evidence {
                    kind: "established-intermediary".to_owned(),
                    message: format!(
                        "{} peer files in {source_label} depend on {gateway_path}",
                        self.gateway_peers
                    ),
                },
                Evidence {
                    kind: "downstream-edge".to_owned(),
                    message: format!("{gateway_path} -> {target_path}"),
                },
                Evidence {
                    kind: "boundary-path".to_owned(),
                    message: format!("{source_label} -> {gateway_label} -> {target_label}"),
                },
            ],
            required_outcome: format!(
                "Remove the exceptional direct dependency from {source_path} to {target_path}, or make direct {source_label}-to-{target_label} access the deliberate architectural norm rather than a minority bypass."
            ),
            recommended_action: "Route the operation through the established intermediary, move the responsibility to the owning boundary, or intentionally collapse the intermediary if it no longer represents a real architectural seam.".to_owned(),
            suggested_fix: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use pitlord_core::{Graph, Node, Relationship, Span};

    use super::*;

    fn bypass_test_graph() -> Graph {
        let paths = [
            "ui/peer1.go",
            "ui/peer2.go",
            "ui/peer3.go",
            "ui/bypass.go",
            "service/gateway.go",
            "storage/store.go",
            "storage/other.go",
        ];
        let mut sources = Vec::new();
        let mut id_by_path = BTreeMap::new();
        for (idx, &path) in paths.iter().enumerate() {
            let file_id = (idx + 1) as u32;
            let sym_id = 1_000 + file_id;
            id_by_path.insert(path, sym_id);
            sources.push(Node {
                node_id: file_id,
                kind: "file".to_owned(),
                path: path.to_owned(),
                name: path.to_owned(),
                ..Default::default()
            });
            sources.push(Node {
                node_id: sym_id,
                kind: "function".to_owned(),
                path: path.to_owned(),
                name: "fn".to_owned(),
                ..Default::default()
            });
        }
        let mut graph = Graph {
            sources,
            outgoing: BTreeMap::new(),
            relationships: 0,
        };
        add_namespace(&mut graph, 50_001, "ui", &paths[..4]);
        add_namespace(&mut graph, 50_002, "service", &paths[4..5]);
        add_namespace(&mut graph, 50_003, "storage", &paths[5..7]);

        for peer in &paths[..3] {
            add_edge(&mut graph, &id_by_path, peer, "service/gateway.go", "calls");
        }
        add_edge(
            &mut graph,
            &id_by_path,
            "service/gateway.go",
            "storage/store.go",
            "calls",
        );
        add_edge(
            &mut graph,
            &id_by_path,
            "service/gateway.go",
            "storage/other.go",
            "calls",
        );
        add_edge(
            &mut graph,
            &id_by_path,
            "ui/bypass.go",
            "storage/store.go",
            "calls",
        );
        graph
    }

    fn add_namespace(graph: &mut Graph, container_id: u32, name: &str, members: &[&str]) {
        graph.sources.push(Node {
            node_id: container_id,
            key: name.to_owned(),
            kind: "namespace".to_owned(),
            name: name.to_owned(),
            ..Default::default()
        });
        for (offset, &path) in members.iter().enumerate() {
            graph
                .outgoing
                .entry(container_id)
                .or_default()
                .push(Relationship {
                    relation: "contains".to_owned(),
                    node: Node {
                        node_id: container_id * 10 + offset as u32 + 1,
                        kind: "type".to_owned(),
                        path: path.to_owned(),
                        span: Some(Span {
                            path: path.to_owned(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                });
        }
    }

    fn add_edge(
        graph: &mut Graph,
        id_by_path: &BTreeMap<&str, u32>,
        src: &str,
        dst: &str,
        relation: &str,
    ) {
        let src_id = id_by_path[src];
        let dst_id = id_by_path[dst];
        graph
            .outgoing
            .entry(src_id)
            .or_default()
            .push(Relationship {
                relation: relation.to_owned(),
                node: Node {
                    node_id: dst_id,
                    kind: "symbol".to_owned(),
                    path: dst.to_owned(),
                    name: "target".to_owned(),
                    ..Default::default()
                },
            });
        graph.relationships += 1;
    }

    fn add_file_node(graph: &mut Graph, file_id: u32, path: &str, ns_id: u32, ns_name: &str) {
        graph.sources.push(Node {
            node_id: file_id,
            kind: "file".to_owned(),
            path: path.to_owned(),
            name: path.to_owned(),
            ..Default::default()
        });
        graph.sources.push(Node {
            node_id: 1_000 + file_id,
            kind: "function".to_owned(),
            path: path.to_owned(),
            name: "fn".to_owned(),
            ..Default::default()
        });
        add_namespace(graph, ns_id, ns_name, &[path]);
    }

    #[test]
    fn finds_minority_direct_route_around_established_gateway() {
        let graph = bypass_test_graph();
        let findings = detect_boundary_bypass(&graph, ".");
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.detector, DETECTOR_BOUNDARY_BYPASS);
        assert_eq!(finding.scope.kind, "boundary-bypass");
        assert_eq!(finding.scope.id, "");
        assert_eq!(finding.scope.path, "ui/bypass.go");
        assert_eq!(finding.scope.name, "direct dependency bypass");
        assert_eq!(finding.disposition, Disposition::Advisory);
        assert_eq!(finding.severity, Severity::Warning);
        assert_eq!(finding.evidence.len(), 4);
        assert!(!finding.required_outcome.is_empty());
        assert!(!finding.recommended_action.is_empty());
        assert!(finding.evidence[1].message.contains("3 peer files"));
    }

    #[test]
    fn keeps_common_direct_access_quiet() {
        let mut graph = bypass_test_graph();
        graph.outgoing.entry(1_001).or_default().push(Relationship {
            relation: "calls".to_owned(),
            node: Node {
                node_id: 1_006,
                kind: "symbol".to_owned(),
                path: "storage/store.go".to_owned(),
                ..Default::default()
            },
        });
        assert!(detect_boundary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn keeps_shared_foundation_quiet() {
        let mut graph = bypass_test_graph();
        add_file_node(&mut graph, 20, "worker/job.go", 50_004, "worker");
        graph.outgoing.entry(1_020).or_default().push(Relationship {
            relation: "reads".to_owned(),
            node: Node {
                node_id: 1_006,
                kind: "symbol".to_owned(),
                path: "storage/store.go".to_owned(),
                ..Default::default()
            },
        });
        assert!(detect_boundary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn requires_gateway_concentration_toward_target_region() {
        let mut graph = bypass_test_graph();
        for idx in 1..=4 {
            let path = format!("misc/side{idx}.go");
            add_file_node(
                &mut graph,
                30 + idx,
                &path,
                50_100 + idx,
                &format!("misc{idx}"),
            );
            graph.outgoing.entry(1_005).or_default().push(Relationship {
                relation: "calls".to_owned(),
                node: Node {
                    node_id: 1_030 + idx,
                    kind: "symbol".to_owned(),
                    path,
                    ..Default::default()
                },
            });
        }
        assert!(detect_boundary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn requires_established_gateway_peer_use_and_ignores_import_only() {
        let mut graph = bypass_test_graph();
        graph.outgoing.remove(&1_002);
        graph.outgoing.remove(&1_003);
        assert!(detect_boundary_bypass(&graph, ".").is_empty());

        let mut import_only = bypass_test_graph();
        // Replace ui/bypass.go -> storage/store.go "calls" with "imports"
        import_only.outgoing.remove(&1_004);
        import_only
            .outgoing
            .entry(1_004)
            .or_default()
            .push(Relationship {
                relation: "imports".to_owned(),
                node: Node {
                    node_id: 1_006,
                    kind: "symbol".to_owned(),
                    path: "storage/store.go".to_owned(),
                    ..Default::default()
                },
            });
        assert!(detect_boundary_bypass(&import_only, ".").is_empty());
    }

    #[test]
    fn treats_nested_directories_as_one_ownership_tree() {
        assert!(nested_file_ownership(
            "pkg/internal/bind/adapter.go",
            "pkg/internal/helper.go"
        ));
        assert!(nested_file_ownership(
            "game/root.go",
            "game/entities/pickup.go"
        ));
        assert!(!nested_file_ownership("ui/view.go", "storage/store.go"));
        assert!(!nested_file_ownership("main.go", "storage/store.go"));
    }
}
