use pitlord_core::{Disposition, Evidence, Finding, PitlordError, Scope, Severity, finding_id};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::{
    FileAdjGraph, FileId, PreparedScanGraph, RegionId, strongly_connected_components,
};

pub const DETECTOR_UNSTABLE_DEPENDENCY_DIRECTION: &str = "unstable-dependency-direction";

const MINIMUM_DIRECTION_REGION_MEMBERS: usize = 3;
const MINIMUM_DIRECTION_BOUNDARY_SOURCES: usize = 2;
const MINIMUM_DIRECTION_COUPLING_TOTAL: usize = 3;
const MINIMUM_DIRECTION_INSTABILITY_GAP: f64 = 0.25;
const MAXIMUM_DIRECTION_FINDINGS: usize = 20;

#[derive(Debug, Default)]
pub struct UnstableDependencyDirectionAnalyzer;

impl Analyzer for UnstableDependencyDirectionAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: DETECTOR_UNSTABLE_DEPENDENCY_DIRECTION.to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: true,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        if let Some(prepared) = ctx.prepared {
            return Ok(detect_unstable_dependency_direction(
                prepared,
                ctx.path_prefix,
            ));
        }
        let prepared = PreparedScanGraph::build(ctx.graph);
        Ok(detect_unstable_dependency_direction(
            &prepared,
            ctx.path_prefix,
        ))
    }
}

#[derive(Default)]
struct RegionTopology {
    member_count: usize,
    incoming: FxHashSet<RegionId>,
    outgoing: FxHashSet<RegionId>,
}

impl RegionTopology {
    fn instability(&self) -> f64 {
        let total = self.incoming.len() + self.outgoing.len();
        if total == 0 {
            return 0.0;
        }
        (self.outgoing.len() as f64) / (total as f64)
    }
}

#[derive(Default)]
struct BoundaryStats {
    edges: usize,
    source_files: FxHashSet<FileId>,
    target_files: FxHashSet<FileId>,
}

struct DirectionCandidate {
    source_region: RegionId,
    target_region: RegionId,
    source_id: String,
    target_id: String,
    source_label: String,
    target_label: String,
    source_incoming: usize,
    source_outgoing: usize,
    source_instability: f64,
    target_incoming: usize,
    target_outgoing: usize,
    target_instability: f64,
    edges: usize,
    source_file_count: usize,
    target_file_count: usize,
    first_source_path: String,
    gap: f64,
}

pub fn detect_unstable_dependency_direction(
    prepared: &PreparedScanGraph,
    scope_path: &str,
) -> Vec<Finding> {
    let unit_count = prepared.file_count();
    if unit_count < MINIMUM_DIRECTION_REGION_MEMBERS * 2 {
        return Vec::new();
    }

    let semantic = &prepared.semantic_regions;
    let region_count = semantic.ids.len();
    if region_count < 2 {
        return Vec::new();
    }

    let mut regions: Vec<RegionTopology> = (0..region_count)
        .map(|_| RegionTopology::default())
        .collect();
    for idx in 0..unit_count {
        let rid = semantic.file_region[idx];
        regions[rid.0 as usize].member_count += 1;
    }

    let mut boundaries: FxHashMap<(String, String), (RegionId, RegionId, BoundaryStats)> =
        FxHashMap::default();
    for src_idx in 0..unit_count {
        let src_rid = semantic.file_region[src_idx];
        let src_fid = FileId(src_idx as u32);
        for &dst_fid in &prepared.knot_graph.outgoing[src_idx] {
            let dst_rid = semantic.file_region[dst_fid.0 as usize];
            if src_rid == dst_rid {
                continue;
            }
            regions[src_rid.0 as usize].outgoing.insert(dst_rid);
            regions[dst_rid.0 as usize].incoming.insert(src_rid);

            let key = (
                semantic.ids[src_rid.0 as usize].clone(),
                semantic.ids[dst_rid.0 as usize].clone(),
            );
            let entry = boundaries
                .entry(key)
                .or_insert_with(|| (src_rid, dst_rid, BoundaryStats::default()));
            entry.2.edges += 1;
            entry.2.source_files.insert(src_fid);
            entry.2.target_files.insert(dst_fid);
        }
    }

    let cycle_membership = region_cycle_membership(&regions);
    let mut candidates = Vec::new();

    for ((source_id, target_id), (src_rid, dst_rid, boundary)) in boundaries {
        let source = &regions[src_rid.0 as usize];
        let target = &regions[dst_rid.0 as usize];
        if source.member_count < MINIMUM_DIRECTION_REGION_MEMBERS
            || target.member_count < MINIMUM_DIRECTION_REGION_MEMBERS
            || boundary.source_files.len() < MINIMUM_DIRECTION_BOUNDARY_SOURCES
            || source.incoming.len() + source.outgoing.len() < MINIMUM_DIRECTION_COUPLING_TOTAL
            || target.incoming.len() + target.outgoing.len() < MINIMUM_DIRECTION_COUPLING_TOTAL
        {
            continue;
        }
        if source.incoming.len() <= source.outgoing.len()
            || target.outgoing.len() <= target.incoming.len()
        {
            continue;
        }
        if let (Some(src_scc), Some(dst_scc)) = (
            cycle_membership[src_rid.0 as usize],
            cycle_membership[dst_rid.0 as usize],
        ) && src_scc == dst_scc
        {
            continue;
        }
        let source_instability = source.instability();
        let target_instability = target.instability();
        let gap = target_instability - source_instability;
        if gap < MINIMUM_DIRECTION_INSTABILITY_GAP {
            continue;
        }
        let first_source_fid = boundary
            .source_files
            .iter()
            .min()
            .copied()
            .expect("source_files is non-empty");
        candidates.push(DirectionCandidate {
            source_region: src_rid,
            target_region: dst_rid,
            source_id,
            target_id,
            source_label: semantic.labels[src_rid.0 as usize].clone(),
            target_label: semantic.labels[dst_rid.0 as usize].clone(),
            source_incoming: source.incoming.len(),
            source_outgoing: source.outgoing.len(),
            source_instability,
            target_incoming: target.incoming.len(),
            target_outgoing: target.outgoing.len(),
            target_instability,
            edges: boundary.edges,
            source_file_count: boundary.source_files.len(),
            target_file_count: boundary.target_files.len(),
            first_source_path: prepared.files[first_source_fid.0 as usize].clone(),
            gap,
        });
    }

    candidates.sort_by(|lhs, rhs| {
        rhs.gap
            .total_cmp(&lhs.gap)
            .then_with(|| rhs.edges.cmp(&lhs.edges))
            .then_with(|| lhs.source_id.cmp(&rhs.source_id))
            .then_with(|| lhs.target_id.cmp(&rhs.target_id))
    });
    candidates.truncate(MAXIMUM_DIRECTION_FINDINGS);

    candidates
        .into_iter()
        .map(|candidate| candidate.into_finding(scope_path))
        .collect()
}

fn region_cycle_membership(regions: &[RegionTopology]) -> Vec<Option<usize>> {
    let mut adj = FileAdjGraph::with_len(regions.len());
    for (src_idx, region) in regions.iter().enumerate() {
        let src_fid = FileId(src_idx as u32);
        for &dst_rid in &region.outgoing {
            adj.add_edge(src_fid, FileId(dst_rid.0));
        }
    }
    adj.finalize();

    let sccs = strongly_connected_components(&adj);
    let mut membership = vec![None; regions.len()];
    for (scc_idx, component) in sccs.iter().enumerate() {
        if component.len() < 2 {
            continue;
        }
        for &fid in component {
            membership[fid.0 as usize] = Some(scc_idx);
        }
    }
    membership
}

impl DirectionCandidate {
    fn into_finding(self, scope_path: &str) -> Finding {
        let _ = (self.source_region, self.target_region);
        let severity = if self.gap >= 0.50 && self.source_incoming >= 3 && self.target_outgoing >= 3
        {
            Severity::High
        } else {
            Severity::Warning
        };
        let key = format!("{}\x00{}", self.source_id, self.target_id);
        Finding {
            id: finding_id(DETECTOR_UNSTABLE_DEPENDENCY_DIRECTION, &key),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: DETECTOR_UNSTABLE_DEPENDENCY_DIRECTION.to_owned(),
            language: String::new(),
            category: String::new(),
            disposition: Disposition::Advisory,
            severity,
            scope: Scope {
                kind: "architecture-dependency".to_owned(),
                id: format!("{}->{}", self.source_id, self.target_id),
                path: self.first_source_path,
                name: format!("{} -> {}", self.source_label, self.target_label),
            },
            location: None,
            summary: format!(
                "Stable {} depends on less stable {}",
                self.source_label, self.target_label
            ),
            rationale: "An incoming-heavy region is comparatively stable because other regions depend on it. Making that region depend on an outgoing-heavy region points source dependency toward greater instability and makes the stable side sensitive to a more volatile boundary.".to_owned(),
            evidence: vec![
                Evidence {
                    kind: "dependency-direction".to_owned(),
                    message: format!(
                        "{} -> {} through {} static file dependencies from {} source files to {} target files",
                        self.source_label,
                        self.target_label,
                        self.edges,
                        self.source_file_count,
                        self.target_file_count
                    ),
                },
                Evidence {
                    kind: "source-stability".to_owned(),
                    message: format!(
                        "{} has {} incoming regions and {} outgoing regions (instability {:.2})",
                        self.source_label,
                        self.source_incoming,
                        self.source_outgoing,
                        self.source_instability
                    ),
                },
                Evidence {
                    kind: "target-stability".to_owned(),
                    message: format!(
                        "{} has {} incoming regions and {} outgoing regions (instability {:.2})",
                        self.target_label,
                        self.target_incoming,
                        self.target_outgoing,
                        self.target_instability
                    ),
                },
                Evidence {
                    kind: "instability-gap".to_owned(),
                    message: format!(
                        "dependency points across a {:.2} instability increase; detector minimum is {:.2}",
                        self.gap, MINIMUM_DIRECTION_INSTABILITY_GAP
                    ),
                },
                Evidence {
                    kind: "scope".to_owned(),
                    message: format!("region coupling is measured within scan scope {scope_path}"),
                },
            ],
            required_outcome: format!(
                "Remove the static {}-to-{} dependency, or change the region coupling so it no longer points from an incoming-heavy region to an outgoing-heavy region across an instability gap of {:.2} or more.",
                self.source_label, self.target_label, MINIMUM_DIRECTION_INSTABILITY_GAP
            ),
            recommended_action: "Invert the dependency through an abstraction owned by the stable side, move the responsibility toward the stable boundary, or revise region ownership if the current direction is intentional.".to_owned(),
            suggested_fix: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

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

    fn stable_to_unstable_direction_graph(multiple_boundary_sources: bool) -> Graph {
        let mut graph = dependency_test_graph(36);
        add_calibration_namespace_regions(&mut graph, 6);

        add_dependency(&mut graph, 1, 7, "depends-on");
        if multiple_boundary_sources {
            add_dependency(&mut graph, 2, 8, "imports");
        }
        add_dependency(&mut graph, 13, 1, "depends-on");
        add_dependency(&mut graph, 19, 2, "depends-on");
        add_dependency(&mut graph, 7, 25, "depends-on");
        add_dependency(&mut graph, 8, 31, "depends-on");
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

    fn detect(graph: &Graph, scope: &str) -> Vec<Finding> {
        let prepared = PreparedScanGraph::build(graph);
        detect_unstable_dependency_direction(&prepared, scope)
    }

    #[test]
    fn finds_stable_to_unstable_region_dependency() {
        let findings = detect(&stable_to_unstable_direction_graph(true), ".");
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.detector, DETECTOR_UNSTABLE_DEPENDENCY_DIRECTION);
        assert_eq!(finding.scope.kind, "architecture-dependency");
        assert_eq!(
            finding.scope.name,
            "namespace Region01 -> namespace Region02"
        );
        assert_eq!(finding.disposition, Disposition::Advisory);
        assert_eq!(finding.severity, Severity::Warning);
        assert!(
            finding.evidence[1]
                .message
                .contains("2 incoming regions and 1 outgoing")
        );
        assert!(
            finding.evidence[2]
                .message
                .contains("1 incoming regions and 2 outgoing")
        );
    }

    #[test]
    fn keeps_unstable_to_stable_dependency_quiet() {
        let mut graph = dependency_test_graph(36);
        add_calibration_namespace_regions(&mut graph, 6);
        add_dependency(&mut graph, 1, 7, "depends-on");
        add_dependency(&mut graph, 2, 8, "imports");
        add_dependency(&mut graph, 3, 13, "depends-on");
        add_dependency(&mut graph, 19, 1, "depends-on");
        add_dependency(&mut graph, 25, 7, "depends-on");
        add_dependency(&mut graph, 7, 31, "depends-on");

        assert!(detect(&graph, ".").is_empty());
    }

    #[test]
    fn requires_architecture_level_boundary_support() {
        assert!(detect(&stable_to_unstable_direction_graph(false), ".").is_empty());
    }

    #[test]
    fn defers_bidirectional_and_multi_region_cycles() {
        let mut pair_cycle = stable_to_unstable_direction_graph(true);
        add_dependency(&mut pair_cycle, 7, 1, "depends-on");
        assert!(detect(&pair_cycle, ".").is_empty());

        let mut longer_cycle = stable_to_unstable_direction_graph(true);
        add_dependency(&mut longer_cycle, 25, 1, "depends-on");
        assert!(detect(&longer_cycle, ".").is_empty());
    }

    #[test]
    fn keeps_healthy_layered_topology_quiet() {
        let mut graph = layered_calibration_graph();
        add_calibration_namespace_regions(&mut graph, 8);
        assert!(detect(&graph, ".").is_empty());
    }
}
