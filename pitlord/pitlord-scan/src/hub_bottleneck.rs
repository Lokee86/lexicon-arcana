use pitlord_core::{Disposition, Evidence, Finding, PitlordError, Scope, Severity, finding_id};
use rustc_hash::FxHashSet;

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::{
    FileAdjGraph, FileId, PreparedScanGraph, RegionTable, median_int, percentile,
};

pub const DETECTOR_HUB_BOTTLENECK: &str = "hub-bottleneck";

const MINIMUM_BOTTLENECK_PEERS: usize = 8;
const MINIMUM_BOTTLENECK_INCOMING: usize = 8;
const MINIMUM_BOTTLENECK_OUTGOING: usize = 4;
const BOTTLENECK_MEDIAN_MULTIPLIER: f64 = 3.0;
const MINIMUM_BOTTLENECK_PERCENTILE: f64 = 95.0;
const MINIMUM_BOTTLENECK_SOURCE_REGIONS: usize = 3;
const MINIMUM_BEHAVIORAL_SOURCE_REGIONS: usize = 6;
const MINIMUM_BEHAVIORAL_TARGET_REGIONS: usize = 4;
const MINIMUM_BEHAVIORAL_FLOW_BALANCE: f64 = 0.4;
const MAXIMUM_BOTTLENECK_CANDIDATE_FRACTION: f64 = 0.125;
const MAXIMUM_BOTTLENECK_FINDINGS: usize = 20;

#[derive(Debug, Default)]
pub struct HubBottleneckAnalyzer;

impl Analyzer for HubBottleneckAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: DETECTOR_HUB_BOTTLENECK.to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: true,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        if let Some(prepared) = ctx.prepared {
            return Ok(detect_hub_bottlenecks(prepared, ctx.path_prefix));
        }
        let prepared = PreparedScanGraph::build(ctx.graph);
        Ok(detect_hub_bottlenecks(&prepared, ctx.path_prefix))
    }
}

struct BottleneckCandidate {
    file: FileId,
    incoming: usize,
    outgoing: usize,
    behavioral_incoming: usize,
    behavioral_outgoing: usize,
    behavioral_source_regions: usize,
    behavioral_target_regions: usize,
    source_regions: usize,
    percentile: f64,
}

pub fn detect_hub_bottlenecks(prepared: &PreparedScanGraph, scope_path: &str) -> Vec<Finding> {
    let unit_count = prepared.file_count();
    if unit_count < MINIMUM_BOTTLENECK_PEERS {
        return Vec::new();
    }

    let incoming_degrees = active_incoming_degrees(&prepared.dep_graph);
    if incoming_degrees.len() < MINIMUM_BOTTLENECK_PEERS / 2 {
        return Vec::new();
    }
    let median = median_int(&incoming_degrees);
    let trigger = MINIMUM_BOTTLENECK_INCOMING
        .max(((median as f64) * BOTTLENECK_MEDIAN_MULTIPLIER).ceil() as usize);

    let mut candidates = Vec::new();
    for idx in 0..unit_count {
        let fid = FileId(idx as u32);
        let incoming = prepared.dep_graph.incoming[idx].len();
        let outgoing = prepared.dep_graph.outgoing[idx].len();
        if incoming < trigger || outgoing < MINIMUM_BOTTLENECK_OUTGOING {
            continue;
        }
        let rank = percentile(&incoming_degrees, incoming);
        if rank < MINIMUM_BOTTLENECK_PERCENTILE {
            continue;
        }
        let source_regions = cross_region_count(
            &prepared.dep_graph.incoming[idx],
            fid,
            &prepared.semantic_regions,
        );
        if source_regions < MINIMUM_BOTTLENECK_SOURCE_REGIONS {
            continue;
        }
        let behavioral_incoming = prepared.behavioral_graph.incoming[idx].len();
        let behavioral_outgoing = prepared.behavioral_graph.outgoing[idx].len();
        let behavioral_source_regions = cross_region_count(
            &prepared.behavioral_graph.incoming[idx],
            fid,
            &prepared.semantic_regions,
        );
        let behavioral_target_regions = cross_region_count(
            &prepared.behavioral_graph.outgoing[idx],
            fid,
            &prepared.semantic_regions,
        );
        if behavioral_source_regions < MINIMUM_BEHAVIORAL_SOURCE_REGIONS
            || behavioral_target_regions < MINIMUM_BEHAVIORAL_TARGET_REGIONS
            || behavioral_incoming == 0
            || (behavioral_outgoing as f64) / (behavioral_incoming as f64)
                < MINIMUM_BEHAVIORAL_FLOW_BALANCE
        {
            continue;
        }
        candidates.push(BottleneckCandidate {
            file: fid,
            incoming,
            outgoing,
            behavioral_incoming,
            behavioral_outgoing,
            behavioral_source_regions,
            behavioral_target_regions,
            source_regions,
            percentile: rank,
        });
    }

    if (candidates.len() as f64) / (unit_count as f64) > MAXIMUM_BOTTLENECK_CANDIDATE_FRACTION {
        return Vec::new();
    }

    candidates.sort_by(|lhs, rhs| {
        rhs.incoming
            .cmp(&lhs.incoming)
            .then_with(|| rhs.source_regions.cmp(&lhs.source_regions))
            .then_with(|| rhs.outgoing.cmp(&lhs.outgoing))
            .then_with(|| lhs.file.cmp(&rhs.file))
    });
    candidates.truncate(MAXIMUM_BOTTLENECK_FINDINGS);

    candidates
        .into_iter()
        .map(|candidate| candidate.into_finding(prepared, scope_path, trigger, median))
        .collect()
}

pub(crate) fn active_incoming_degrees(adj: &FileAdjGraph) -> Vec<usize> {
    let mut values: Vec<usize> = adj
        .incoming
        .iter()
        .map(Vec::len)
        .filter(|&deg| deg > 0)
        .collect();
    values.sort_unstable();
    values
}

pub(crate) fn cross_region_count(peers: &[FileId], owner: FileId, semantic: &RegionTable) -> usize {
    let owner_region = semantic.file_region[owner.0 as usize];
    let mut regions = FxHashSet::default();
    for &peer in peers {
        let region = semantic.file_region[peer.0 as usize];
        if region != owner_region {
            regions.insert(region);
        }
    }
    regions.len()
}

impl BottleneckCandidate {
    fn into_finding(
        self,
        prepared: &PreparedScanGraph,
        scope_path: &str,
        trigger: usize,
        median: usize,
    ) -> Finding {
        let path = &prepared.files[self.file.0 as usize];
        let severity = if self.behavioral_incoming >= 24
            && self.behavioral_outgoing >= 16
            && self.behavioral_source_regions >= 8
            && self.behavioral_target_regions >= 6
        {
            Severity::High
        } else {
            Severity::Warning
        };
        Finding {
            id: finding_id(DETECTOR_HUB_BOTTLENECK, path),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: DETECTOR_HUB_BOTTLENECK.to_owned(),
            language: String::new(),
            category: String::new(),
            disposition: Disposition::Advisory,
            severity,
            scope: Scope {
                kind: "file".to_owned(),
                id: path.clone(),
                path: path.clone(),
                name: path.clone(),
            },
            location: None,
            summary: "File is a many-to-many behavioral coordination bottleneck".to_owned(),
            rationale: "A production file with extreme direct fan-in that behaviorally receives work from many architectural regions and dispatches behavior across many others forms a central coordination waist rather than merely a shared type or data contract.".to_owned(),
            evidence: vec![
                Evidence {
                    kind: "incoming-degree".to_owned(),
                    message: format!(
                        "{} direct production-file dependents; peer median is {median} and trigger is {trigger}",
                        self.incoming
                    ),
                },
                Evidence {
                    kind: "incoming-percentile".to_owned(),
                    message: format!(
                        "direct fan-in ranks at the {:.1}th percentile among active production peers",
                        self.percentile
                    ),
                },
                Evidence {
                    kind: "source-regions".to_owned(),
                    message: format!("dependents span {} architectural regions", self.source_regions),
                },
                Evidence {
                    kind: "outgoing-degree".to_owned(),
                    message: format!(
                        "file also directly depends on {} production files",
                        self.outgoing
                    ),
                },
                Evidence {
                    kind: "behavioral-flow".to_owned(),
                    message: format!(
                        "{} behavioral dependents from {} regions; {} behavioral dependencies across {} regions",
                        self.behavioral_incoming,
                        self.behavioral_source_regions,
                        self.behavioral_outgoing,
                        self.behavioral_target_regions
                    ),
                },
                Evidence {
                    kind: "scope".to_owned(),
                    message: format!("peer comparison is within scan scope {scope_path}"),
                },
            ],
            required_outcome: format!(
                "Reduce direct fan-in below {trigger}, behavioral source breadth below {MINIMUM_BEHAVIORAL_SOURCE_REGIONS} regions, behavioral target breadth below {MINIMUM_BEHAVIORAL_TARGET_REGIONS} regions, or move coordination responsibility out of this shared file."
            ),
            recommended_action: "Split coordination from the shared abstraction, introduce narrower stable interfaces, or move dependent-specific behavior toward the regions that own it.".to_owned(),
            suggested_fix: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    use pitlord_core::{Graph, Node, Relationship, Span};

    use super::*;

    fn file_path(id: u32) -> String {
        format!("src/file{id:02}.any")
    }

    fn symbol_id(file_id: u32) -> u32 {
        1_000 + file_id
    }

    fn dependency_test_graph(file_count: u32) -> Graph {
        let mut sources = Vec::new();
        let kinds = ["function", "type", "module", "symbol"];
        for id in 1..=file_count {
            sources.push(Node {
                node_id: id,
                kind: "file".to_owned(),
                path: file_path(id),
                name: "file".to_owned(),
                ..Default::default()
            });
            sources.push(Node {
                node_id: symbol_id(id),
                kind: kinds[(id as usize) % kinds.len()].to_owned(),
                path: file_path(id),
                name: "node".to_owned(),
                ..Default::default()
            });
        }
        Graph {
            sources,
            outgoing: BTreeMap::new(),
            relationships: 0,
        }
    }

    fn add_dependency(graph: &mut Graph, source: u32, target: u32, relation: &str) {
        graph
            .outgoing
            .entry(symbol_id(source))
            .or_default()
            .push(Relationship {
                relation: relation.to_owned(),
                node: Node {
                    node_id: symbol_id(target),
                    kind: "symbol".to_owned(),
                    path: file_path(target),
                    name: "target".to_owned(),
                    ..Default::default()
                },
            });
        graph.relationships += 1;
    }

    fn add_calibration_namespace_regions(graph: &mut Graph, group_size: u32) {
        let file_count = graph
            .sources
            .iter()
            .filter(|n| n.kind == "file")
            .map(|n| n.node_id)
            .max()
            .unwrap_or(0);
        let mut region = 0u32;
        let mut start = 1u32;
        while start <= file_count {
            region += 1;
            let container_id = 50_000 + region;
            graph.sources.push(Node {
                node_id: container_id,
                key: file_path(start),
                kind: "namespace".to_owned(),
                name: format!("Region{region:02}"),
                ..Default::default()
            });
            let end = (start + group_size - 1).min(file_count);
            for fid in start..=end {
                graph
                    .outgoing
                    .entry(container_id)
                    .or_default()
                    .push(Relationship {
                        relation: "contains".to_owned(),
                        node: Node {
                            node_id: 60_000 + fid,
                            kind: "type".to_owned(),
                            path: file_path(fid),
                            span: Some(Span {
                                path: file_path(fid),
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    });
            }
            start += group_size;
        }
    }

    fn behavioral_hub_calibration_graph() -> Graph {
        let mut graph = dependency_test_graph(64);
        for target in 5..=64 {
            let hub = (target - 5) % 4 + 1;
            add_dependency(&mut graph, hub, target, "calls");
            add_dependency(&mut graph, target, hub, "calls");
            let next = if target + 1 > 64 { 5 } else { target + 1 };
            add_dependency(&mut graph, target, next, "depends-on");
        }
        graph
    }

    fn hub_heavy_calibration_graph() -> Graph {
        let mut graph = dependency_test_graph(64);
        for target in 5..=64 {
            let hub = (target - 5) % 4 + 1;
            add_dependency(&mut graph, hub, target, "calls");
            add_dependency(&mut graph, target, hub, "references");
            let next = if target + 1 > 64 { 5 } else { target + 1 };
            add_dependency(&mut graph, target, next, "references");
        }
        graph
    }

    fn entangled_calibration_graph() -> Graph {
        let mut graph = dependency_test_graph(64);
        for target in 5..=64 {
            let hub = (target - 5) % 4 + 1;
            add_dependency(&mut graph, hub, target, "calls");
            add_dependency(&mut graph, target, hub, "references");
            for offset in [1, 7, 13] {
                let other = 5 + ((target - 5 + offset) % 60);
                add_dependency(&mut graph, target, other, "depends-on");
            }
        }
        graph
    }

    fn modular_calibration_graph() -> Graph {
        let mut graph = dependency_test_graph(64);
        for source in 1..=64 {
            let cluster_start = ((source - 1) / 8) * 8 + 1;
            let local = (source - cluster_start) % 8;
            for step in 1..=3 {
                let target = cluster_start + (local + step) % 8;
                add_dependency(&mut graph, source, target, "depends-on");
            }
            if source % 4 == 0 {
                add_dependency(&mut graph, source, ((source + 7) % 64) + 1, "imports");
            }
        }
        graph
    }

    fn layered_calibration_graph() -> Graph {
        let mut graph = dependency_test_graph(64);
        for layer in 0..7 {
            for position in 0..8 {
                let source = layer * 8 + position + 1;
                for offset in 0..3 {
                    let target = (layer + 1) * 8 + (position + offset) % 8 + 1;
                    add_dependency(&mut graph, source, target, "depends-on");
                }
            }
        }
        graph
    }

    fn dense_subsystem_calibration_graph() -> Graph {
        let mut graph = dependency_test_graph(64);
        for source in 1..=16 {
            for target in 1..=16 {
                if source != target {
                    add_dependency(&mut graph, source, target, "calls");
                }
            }
            add_dependency(&mut graph, source, 16 + source, "references");
        }
        for source in 17..=64 {
            let next = if source + 1 > 64 { 17 } else { source + 1 };
            add_dependency(&mut graph, source, next, "references");
        }
        graph
    }

    fn detect(graph: &Graph, scope: &str) -> Vec<Finding> {
        let prepared = PreparedScanGraph::build(graph);
        detect_hub_bottlenecks(&prepared, scope)
    }

    #[test]
    fn finds_many_to_many_behavioral_waists() {
        let mut graph = behavioral_hub_calibration_graph();
        add_calibration_namespace_regions(&mut graph, 8);
        let findings = detect(&graph, ".");
        assert_eq!(findings.len(), 4);
        let paths: HashSet<&str> = findings.iter().map(|f| f.scope.path.as_str()).collect();
        for hub in 1..=4 {
            assert!(paths.contains(file_path(hub).as_str()));
        }
        for f in &findings {
            assert_eq!(f.detector, DETECTOR_HUB_BOTTLENECK);
            assert_eq!(f.scope.kind, "file");
            assert_eq!(f.disposition, Disposition::Advisory);
            assert_eq!(f.evidence.len(), 6);
        }
    }

    #[test]
    fn keeps_reference_hubs_pure_leaf_narrow_facade_and_composition_root_quiet() {
        for mut graph in [hub_heavy_calibration_graph(), entangled_calibration_graph()] {
            add_calibration_namespace_regions(&mut graph, 8);
            assert!(detect(&graph, ".").is_empty());
        }

        let mut leaf = dependency_test_graph(32);
        add_calibration_namespace_regions(&mut leaf, 8);
        for source in 9..=32 {
            add_dependency(&mut leaf, source, 1, "calls");
        }
        assert!(detect(&leaf, ".").is_empty());

        let mut facade = dependency_test_graph(64);
        add_calibration_namespace_regions(&mut facade, 8);
        for source in 9..=64 {
            add_dependency(&mut facade, source, 1, "calls");
        }
        for target in 2..=8 {
            add_dependency(&mut facade, 1, target, "calls");
        }
        assert!(detect(&facade, ".").is_empty());

        let mut root = dependency_test_graph(32);
        add_calibration_namespace_regions(&mut root, 8);
        for target in 2..=24 {
            add_dependency(&mut root, 1, target, "calls");
        }
        add_dependency(&mut root, 2, 1, "calls");
        assert!(detect(&root, ".").is_empty());
    }

    #[test]
    fn keeps_healthy_topology_families_quiet() {
        for mut graph in [
            modular_calibration_graph(),
            layered_calibration_graph(),
            dense_subsystem_calibration_graph(),
        ] {
            add_calibration_namespace_regions(&mut graph, 8);
            assert!(detect(&graph, ".").is_empty());
        }
    }
}
