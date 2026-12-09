use pitlord_core::{
    Disposition, Evidence, Finding, Graph, PitlordError, Scope, Severity, finding_id,
};
use rustc_hash::FxHashSet;

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::{
    FileAdjGraph, FileId, PreparedScanGraph, RegionId, normalized_unit_path, percentile,
};

pub const DETECTOR_BOUNDARY_COHESION: &str = "boundary-cohesion";

const MINIMUM_BOUNDARY_COHESION_MEMBERS: usize = 6;
const MINIMUM_BOUNDARY_COHESION_OUTGOING: usize = 6;
const MINIMUM_BOUNDARY_COHESION_REGIONS: usize = 3;
const MINIMUM_BOUNDARY_REGION_SPREAD: f64 = 0.25;
const MINIMUM_BOUNDARY_REACH_PERCENTILE: f64 = 90.0;
const MAXIMUM_WEAK_INTERNAL_SUPPORT_RATE: f64 = 0.5;
const MAXIMUM_BOUNDARY_COHESION_FINDINGS: usize = 20;

#[derive(Debug, Default)]
pub struct BoundaryCohesionAnalyzer;

impl Analyzer for BoundaryCohesionAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: DETECTOR_BOUNDARY_COHESION.to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: true,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        if let Some(prepared) = ctx.prepared {
            return Ok(detect_boundary_cohesion_with_prepared(
                ctx.graph,
                prepared,
                ctx.path_prefix,
            ));
        }
        let prepared = PreparedScanGraph::build(ctx.graph);
        Ok(detect_boundary_cohesion_with_prepared(
            ctx.graph,
            &prepared,
            ctx.path_prefix,
        ))
    }
}

pub fn detect_boundary_cohesion(graph: &Graph, scope_path: &str) -> Vec<Finding> {
    let prepared = PreparedScanGraph::build(graph);
    detect_boundary_cohesion_with_prepared(graph, &prepared, scope_path)
}

#[derive(Clone)]
struct CohesionRegion {
    region_id: String,
    region_label: String,
    members: Vec<FileId>,
    internal: usize,
    internal_support: usize,
    outgoing: usize,
    incoming: usize,
    target_regions: usize,
    outgoing_rate: f64,
    internal_rate: f64,
    region_spread: f64,
}

fn is_boundary_cohesion_relation(relation: &str) -> bool {
    matches!(
        relation,
        "references"
            | "imports"
            | "implements"
            | "extends"
            | "uses-trait"
            | "overrides"
            | "annotates"
            | "includes"
            | "depends-on"
            | "converts-to"
    )
}

fn build_boundary_cohesion_adj(graph: &Graph, prepared: &PreparedScanGraph) -> FileAdjGraph {
    let mut adj = FileAdjGraph::with_len(prepared.file_count());
    for source in &graph.sources {
        let source_path = normalized_unit_path(&source.path);
        let Some(&src_id) = prepared.file_by_path.get(&source_path) else {
            continue;
        };
        let Some(rels) = graph.outgoing.get(&source.node_id) else {
            continue;
        };
        for rel in rels {
            if !is_boundary_cohesion_relation(&rel.relation) {
                continue;
            }
            let target_path = normalized_unit_path(&rel.node.path);
            let Some(&dst_id) = prepared.file_by_path.get(&target_path) else {
                continue;
            };
            adj.add_edge(src_id, dst_id);
        }
    }
    adj.finalize();
    adj
}

pub fn detect_boundary_cohesion_with_prepared(
    graph: &Graph,
    prepared: &PreparedScanGraph,
    scope_path: &str,
) -> Vec<Finding> {
    let regions = compute_boundary_cohesion_regions(graph, prepared);
    if regions.len() < 4 {
        return Vec::new();
    }

    let mut eligible: Vec<CohesionRegion> = Vec::with_capacity(regions.len());
    let mut reach_values: Vec<usize> = Vec::with_capacity(regions.len());
    let mut internal_rates: Vec<f64> = Vec::with_capacity(regions.len());
    for region in regions {
        if !semantic_boundary_region(&region.region_id)
            || region.members.len() < MINIMUM_BOUNDARY_COHESION_MEMBERS
        {
            continue;
        }
        reach_values.push(region.target_regions);
        internal_rates.push(region.internal_rate);
        eligible.push(region);
    }
    if eligible.len() < 4 {
        return Vec::new();
    }

    reach_values.sort_unstable();
    internal_rates.sort_by(f64::total_cmp);
    let internal_threshold = linear_quantile(&internal_rates, 0.25);

    let mut candidates: Vec<CohesionRegion> = eligible
        .into_iter()
        .filter(|region| {
            region.outgoing >= MINIMUM_BOUNDARY_COHESION_OUTGOING
                && region.target_regions >= MINIMUM_BOUNDARY_COHESION_REGIONS
                && region.region_spread >= MINIMUM_BOUNDARY_REGION_SPREAD
                && percentile(&reach_values, region.target_regions)
                    >= MINIMUM_BOUNDARY_REACH_PERCENTILE
                && region.internal_rate <= internal_threshold
                && region.internal_rate <= MAXIMUM_WEAK_INTERNAL_SUPPORT_RATE
                && region.incoming < region.outgoing
        })
        .collect();

    candidates.sort_by(|lhs, rhs| {
        rhs.target_regions
            .cmp(&lhs.target_regions)
            .then_with(|| rhs.region_spread.total_cmp(&lhs.region_spread))
            .then_with(|| lhs.internal_rate.total_cmp(&rhs.internal_rate))
            .then_with(|| lhs.region_id.cmp(&rhs.region_id))
    });
    candidates.truncate(MAXIMUM_BOUNDARY_COHESION_FINDINGS);

    candidates
        .into_iter()
        .map(|candidate| {
            let reach_pct = percentile(&reach_values, candidate.target_regions);
            candidate.into_finding(prepared, scope_path, internal_threshold, reach_pct)
        })
        .collect()
}

fn compute_boundary_cohesion_regions(
    graph: &Graph,
    prepared: &PreparedScanGraph,
) -> Vec<CohesionRegion> {
    let unit_count = prepared.file_count();
    let semantic = &prepared.semantic_regions;
    let region_count = semantic.ids.len();
    if unit_count == 0 || region_count == 0 {
        return Vec::new();
    }

    let boundary_adj = build_boundary_cohesion_adj(graph, prepared);
    let support_adj = &prepared.dep_graph;

    let mut members: Vec<Vec<FileId>> = vec![Vec::new(); region_count];
    let mut internal = vec![0usize; region_count];
    let mut internal_support = vec![0usize; region_count];
    let mut outgoing = vec![0usize; region_count];
    let mut incoming = vec![0usize; region_count];
    let mut targets: Vec<FxHashSet<RegionId>> = vec![FxHashSet::default(); region_count];

    for idx in 0..unit_count {
        let rid = semantic.file_region[idx];
        members[rid.0 as usize].push(FileId(idx as u32));
    }

    for src_idx in 0..unit_count {
        let src_rid = semantic.file_region[src_idx];
        for &dst_fid in &boundary_adj.outgoing[src_idx] {
            let dst_rid = semantic.file_region[dst_fid.0 as usize];
            if dst_rid == src_rid {
                internal[src_rid.0 as usize] += 1;
            } else {
                outgoing[src_rid.0 as usize] += 1;
                incoming[dst_rid.0 as usize] += 1;
                targets[src_rid.0 as usize].insert(dst_rid);
            }
        }
    }

    for src_idx in 0..unit_count {
        let src_rid = semantic.file_region[src_idx];
        for &dst_fid in &support_adj.outgoing[src_idx] {
            let dst_rid = semantic.file_region[dst_fid.0 as usize];
            if dst_rid == src_rid {
                internal_support[src_rid.0 as usize] += 1;
            }
        }
    }

    let mut result = Vec::with_capacity(region_count);
    for r_idx in 0..region_count {
        if members[r_idx].is_empty() {
            continue;
        }
        let member_count = members[r_idx].len();
        let target_regions = targets[r_idx].len();
        let out_count = outgoing[r_idx];
        let in_count = incoming[r_idx];
        let int_count = internal[r_idx];
        let int_support = internal_support[r_idx];
        let outgoing_rate = (out_count as f64) / ((int_count + out_count).max(1) as f64);
        let internal_rate = (int_support as f64) / (member_count.max(1) as f64);
        let region_spread = (target_regions as f64) / (member_count.max(1) as f64);

        result.push(CohesionRegion {
            region_id: semantic.ids[r_idx].clone(),
            region_label: semantic.labels[r_idx].clone(),
            members: std::mem::take(&mut members[r_idx]),
            internal: int_count,
            internal_support: int_support,
            outgoing: out_count,
            incoming: in_count,
            target_regions,
            outgoing_rate,
            internal_rate,
            region_spread,
        });
    }

    result.sort_by(|lhs, rhs| lhs.region_id.cmp(&rhs.region_id));
    result
}

fn semantic_boundary_region(region_id: &str) -> bool {
    region_id.starts_with("namespace:") || region_id.starts_with("module:")
}

fn linear_quantile(values: &[f64], quantile: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let position = quantile * ((values.len() - 1) as f64);
    let lower = position as usize;
    let upper = (lower + 1).min(values.len() - 1);
    let fraction = position - (lower as f64);
    values[lower] + (values[upper] - values[lower]) * fraction
}

impl CohesionRegion {
    fn into_finding(
        self,
        prepared: &PreparedScanGraph,
        scope_path: &str,
        internal_threshold: f64,
        reach_percentile: f64,
    ) -> Finding {
        let _ = self.internal;
        let severity = if self.target_regions >= 6
            && self.region_spread >= 0.5
            && self.internal_support == 0
        {
            Severity::High
        } else {
            Severity::Warning
        };
        let first_member_path = prepared.files[self.members[0].0 as usize].clone();
        Finding {
            id: finding_id(DETECTOR_BOUNDARY_COHESION, &self.region_id),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: DETECTOR_BOUNDARY_COHESION.to_owned(),
            language: String::new(),
            category: String::new(),
            disposition: Disposition::Advisory,
            severity,
            scope: Scope {
                kind: "architecture-region".to_owned(),
                id: self.region_id,
                path: first_member_path,
                name: self.region_label.clone(),
            },
            location: None,
            summary: "Architectural region has weak internal cohesion and broad boundary spread"
                .to_owned(),
            rationale: "A semantic region that reaches across unusually many independent architectural regions while its files have unusually little internal collaboration may not represent a coherent ownership boundary.".to_owned(),
            evidence: vec![
                Evidence {
                    kind: "region-members".to_owned(),
                    message: format!("{} production files in {}", self.members.len(), self.region_label),
                },
                Evidence {
                    kind: "internal-cohesion".to_owned(),
                    message: format!(
                        "{} internal support relationships ({:.2} per file); peer lower quartile is {:.2}",
                        self.internal_support, self.internal_rate, internal_threshold
                    ),
                },
                Evidence {
                    kind: "boundary-spread".to_owned(),
                    message: format!(
                        "{} independent target regions across {} outgoing cross-region dependencies ({:.2} target regions per member; {:.1}th reach percentile)",
                        self.target_regions, self.outgoing, self.region_spread, reach_percentile
                    ),
                },
                Evidence {
                    kind: "outgoing-boundary".to_owned(),
                    message: format!(
                        "{:.0}% of static owned outgoing relationships cross the region boundary",
                        self.outgoing_rate * 100.0
                    ),
                },
                Evidence {
                    kind: "incoming-boundary".to_owned(),
                    message: format!("{} incoming cross-region relationships", self.incoming),
                },
                Evidence {
                    kind: "scope".to_owned(),
                    message: format!("peer comparison is within scan scope {scope_path}"),
                },
            ],
            required_outcome: format!(
                "Reduce direct ownership spread below {MINIMUM_BOUNDARY_COHESION_REGIONS} independent target regions or restore enough internal collaboration that the region is no longer in the weakest peer quartile."
            ),
            recommended_action: "Move behavior to the region that owns it, introduce a narrower boundary abstraction, or split the region if its files do not share a coherent responsibility.".to_owned(),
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

    fn directionalize_calibration_references(mut graph: Graph) -> Graph {
        for rels in graph.outgoing.values_mut() {
            for rel in rels {
                if rel.relation == "references" || rel.relation == "calls" {
                    rel.relation = "imports".to_owned();
                }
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

    #[test]
    fn finds_outward_facing_weak_region() {
        let mut graph = dependency_test_graph(32);
        add_calibration_namespace_regions(&mut graph, 8);
        for region in 0..4u32 {
            let start = region * 8 + 1;
            for offset in 0..8u32 {
                let source = start + offset;
                add_dependency(&mut graph, source, start + (offset + 1) % 8, "references");
                add_dependency(&mut graph, source, start + (offset + 2) % 8, "depends-on");
            }
        }
        for source in 1..=8u32 {
            graph.outgoing.remove(&symbol_id(source));
            for region in 1..4u32 {
                add_dependency(&mut graph, source, region * 8 + source, "depends-on");
            }
        }
        add_dependency(&mut graph, 1, 2, "references");

        let findings = detect_boundary_cohesion(&graph, ".");
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.detector, DETECTOR_BOUNDARY_COHESION);
        assert_eq!(finding.scope.kind, "architecture-region");
        assert_eq!(finding.scope.name, "namespace Region01");
        assert_eq!(finding.disposition, Disposition::Advisory);
        assert_eq!(finding.evidence.len(), 6);
    }

    #[test]
    fn keeps_shared_target_catalog_quiet() {
        let mut graph = dependency_test_graph(32);
        add_calibration_namespace_regions(&mut graph, 8);
        for region in 0..4u32 {
            let start = region * 8 + 1;
            for offset in 0..8u32 {
                let source = start + offset;
                add_dependency(&mut graph, source, start + (offset + 1) % 8, "references");
                add_dependency(&mut graph, source, start + (offset + 2) % 8, "depends-on");
            }
        }
        for source in 1..=8u32 {
            graph.outgoing.remove(&symbol_id(source));
            add_dependency(&mut graph, source, 9 + (source - 1) % 8, "depends-on");
            add_dependency(&mut graph, source, 17 + (source - 1) % 8, "depends-on");
        }
        assert!(detect_boundary_cohesion(&graph, ".").is_empty());
    }

    #[test]
    fn requires_absolutely_weak_internal_support_including_runtime_calls() {
        for calls_per_member in [1u32, 3u32] {
            let mut graph = dependency_test_graph(32);
            add_calibration_namespace_regions(&mut graph, 8);
            for region in 0..4u32 {
                let start = region * 8 + 1;
                for offset in 0..8u32 {
                    let source = start + offset;
                    add_dependency(&mut graph, source, start + (offset + 1) % 8, "references");
                    add_dependency(&mut graph, source, start + (offset + 2) % 8, "depends-on");
                }
            }
            for source in 1..=8u32 {
                graph.outgoing.remove(&symbol_id(source));
                for region in 1..4u32 {
                    add_dependency(&mut graph, source, region * 8 + source, "depends-on");
                }
                for offset in 1..=calls_per_member {
                    add_dependency(&mut graph, source, 1 + (source - 1 + offset) % 8, "calls");
                }
            }
            assert!(detect_boundary_cohesion(&graph, ".").is_empty());
        }
    }

    #[test]
    fn calibration_across_arcana_topology_families() {
        for raw in [
            modular_calibration_graph(),
            entangled_calibration_graph(),
            hub_heavy_calibration_graph(),
            layered_calibration_graph(),
            dense_subsystem_calibration_graph(),
        ] {
            let mut graph = directionalize_calibration_references(raw);
            add_calibration_namespace_regions(&mut graph, 8);
            assert!(detect_boundary_cohesion(&graph, ".").is_empty());
        }
    }
}
