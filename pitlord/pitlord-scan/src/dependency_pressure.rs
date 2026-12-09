use pitlord_core::{Disposition, Evidence, Finding, PitlordError, Scope, Severity, finding_id};
use rustc_hash::FxHashSet;

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::{
    FileId, PreparedScanGraph, active_outgoing_degrees, is_highly_reused_central_hub, median_int,
    percentile,
};

pub const DETECTOR_DEPENDENCY_PRESSURE: &str = "dependency-pressure";

const MINIMUM_DEPENDENCY_PEERS: usize = 8;
const MINIMUM_HUB_DEGREE: usize = 4;
const PEER_MEDIAN_MULTIPLIER: f64 = 3.0;
const MINIMUM_BOUNDARY_REGIONS: usize = 3;
const MINIMUM_BOUNDARY_SPREAD: f64 = 0.35;
const MINIMUM_BOUNDARY_PERCENTILE: f64 = 95.0;
const MAXIMUM_HUB_CANDIDATE_FRACTION: f64 = 0.125;
const MAXIMUM_HUB_FINDINGS: usize = 20;

#[derive(Debug, Default)]
pub struct DependencyPressureAnalyzer;

impl Analyzer for DependencyPressureAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: DETECTOR_DEPENDENCY_PRESSURE.to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: true,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        if let Some(prepared) = ctx.prepared {
            return Ok(detect_dependency_pressure(prepared, ctx.path_prefix));
        }
        let prepared = PreparedScanGraph::build(ctx.graph);
        Ok(detect_dependency_pressure(&prepared, ctx.path_prefix))
    }
}

struct DependencyCandidate {
    file: FileId,
    degree: usize,
    incoming: usize,
    median: usize,
    trigger: usize,
    percentile: f64,
    fraction: f64,
    boundary_aware: bool,
    regions: usize,
    spread: f64,
}

pub fn detect_dependency_pressure(prepared: &PreparedScanGraph, scope_path: &str) -> Vec<Finding> {
    let unit_count = prepared.file_count();
    if unit_count < MINIMUM_DEPENDENCY_PEERS {
        return Vec::new();
    }
    let degrees = active_outgoing_degrees(&prepared.dep_graph);
    if degrees.len() < MINIMUM_DEPENDENCY_PEERS / 2 {
        return Vec::new();
    }
    let median = median_int(&degrees);
    if median == 0 {
        return Vec::new();
    }
    let trigger = MINIMUM_HUB_DEGREE.max(((median as f64) * PEER_MEDIAN_MULTIPLIER).ceil() as usize);
    let boundary_aware = prepared.dir_regions.distinct_count() > 1;

    let mut candidates = Vec::new();
    for idx in 0..unit_count {
        let fid = FileId(idx as u32);
        let outgoing = &prepared.dep_graph.outgoing[idx];
        let degree = outgoing.len();
        let incoming = prepared.dep_graph.incoming[idx].len();
        if degree < trigger
            || prepared.roles[idx].is_composition_seam()
            || is_highly_reused_central_hub(incoming, degree)
        {
            continue;
        }
        let regions = outgoing_boundary_regions(prepared, fid, outgoing);
        let spread = (regions as f64) / (degree.max(1) as f64);
        let candidate_percentile = percentile(&degrees, degree);
        if boundary_aware
            && (regions < MINIMUM_BOUNDARY_REGIONS
                || spread < MINIMUM_BOUNDARY_SPREAD
                || candidate_percentile < MINIMUM_BOUNDARY_PERCENTILE)
        {
            continue;
        }
        let fraction = (degree as f64) / ((unit_count - 1).max(1) as f64);
        candidates.push(DependencyCandidate {
            file: fid,
            degree,
            incoming,
            median,
            trigger,
            percentile: candidate_percentile,
            fraction,
            boundary_aware,
            regions,
            spread,
        });
    }

    if (candidates.len() as f64) / (unit_count as f64) > MAXIMUM_HUB_CANDIDATE_FRACTION {
        return Vec::new();
    }

    candidates.sort_by(|lhs, rhs| {
        rhs.regions
            .cmp(&lhs.regions)
            .then_with(|| rhs.degree.cmp(&lhs.degree))
            .then_with(|| lhs.file.cmp(&rhs.file))
    });
    candidates.truncate(MAXIMUM_HUB_FINDINGS);

    candidates
        .into_iter()
        .map(|c| c.into_finding(prepared, scope_path, unit_count))
        .collect()
}

fn outgoing_boundary_regions(
    prepared: &PreparedScanGraph,
    source: FileId,
    outgoing: &[FileId],
) -> usize {
    let source_region = prepared.dir_regions.file_region[source.0 as usize];
    let mut regions = FxHashSet::default();
    for &target in outgoing {
        let target_region = prepared.dir_regions.file_region[target.0 as usize];
        if target_region != source_region {
            regions.insert(target_region);
        }
    }
    regions.len()
}

impl DependencyCandidate {
    fn into_finding(
        self,
        prepared: &PreparedScanGraph,
        scope_path: &str,
        unit_count: usize,
    ) -> Finding {
        let idx = self.file.0 as usize;
        let path = &prepared.files[idx];
        let is_compat = prepared.roles[idx].is_compat();
        let ratio = (self.degree as f64) / (self.median as f64);

        let severity = if self.boundary_aware {
            if !is_compat && self.regions >= 6 && self.spread >= 0.5 && ratio >= 6.0 {
                Severity::High
            } else {
                Severity::Warning
            }
        } else if self.fraction >= 0.25 || ratio >= 6.0 {
            Severity::High
        } else {
            Severity::Warning
        };

        let boundary_message = if self.boundary_aware {
            format!(
                "{} distinct target regions across {} outgoing file dependencies ({:.0}% boundary spread)",
                self.regions,
                self.degree,
                self.spread * 100.0
            )
        } else {
            "single-directory scope; boundary diversity unavailable, using raw topology fallback"
                .to_owned()
        };

        Finding {
            id: finding_id(DETECTOR_DEPENDENCY_PRESSURE, path),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: DETECTOR_DEPENDENCY_PRESSURE.to_owned(),
            language: String::new(),
            category: String::new(),
            disposition: Disposition::Advisory,
            severity,
            scope: Scope {
                kind: "file".to_owned(),
                id: String::new(),
                path: path.clone(),
                name: String::new(),
            },
            location: None,
            summary: "File has excessive outgoing dependency pressure".to_owned(),
            rationale: "Broad outgoing dependencies distributed across architectural regions increase change surface and make the code harder for humans and agents to modify locally.".to_owned(),
            evidence: vec![
                Evidence {
                    kind: "fan-out-pressure".to_owned(),
                    message: format!(
                        "{} outgoing file dependencies; active-peer median is {} ({ratio:.1}x)",
                        self.degree, self.median
                    ),
                },
                Evidence {
                    kind: "boundary-spread".to_owned(),
                    message: boundary_message,
                },
                Evidence {
                    kind: "fan-out".to_owned(),
                    message: format!("{} outgoing file dependencies", self.degree),
                },
                Evidence {
                    kind: "fan-in".to_owned(),
                    message: format!("{} incoming file dependencies within scan scope", self.incoming),
                },
                Evidence {
                    kind: "rank".to_owned(),
                    message: format!(
                        "{:.1}th percentile of active outgoing dependency surfaces across {unit_count} production files in {scope_path}",
                        self.percentile
                    ),
                },
            ],
            required_outcome: format!(
                "Narrow the outgoing dependency surface below {} direct file dependencies or concentrate it within fewer cohesive architectural regions; current value is {} across {} regions.",
                self.trigger, self.degree, self.regions
            ),
            recommended_action: "Keep orchestration at intentional seams, but move unrelated policy or behavior behind cohesive owners so direct dependencies cross fewer architectural regions.".to_owned(),
            suggested_fix: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    use pitlord_core::{Graph, Node, Relationship};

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
        graph.outgoing.entry(symbol_id(source)).or_default().push(Relationship {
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

    fn detect(graph: &Graph, scope: &str) -> Vec<Finding> {
        let prepared = PreparedScanGraph::build(graph);
        detect_dependency_pressure(&prepared, scope)
    }

    #[test]
    fn finds_language_neutral_file_hub() {
        let mut graph = dependency_test_graph(10);
        let rels = ["imports", "calls", "implements"];
        for target in 2..=10 {
            add_dependency(&mut graph, 1, target, rels[(target as usize) % 3]);
        }
        add_dependency(&mut graph, 1, 8, "contains");
        for source in 2..10 {
            add_dependency(&mut graph, source, source + 1, "references");
        }

        let findings = detect(&graph, ".");
        assert_eq!(findings.len(), 1);
        let f = &findings[0];
        assert_eq!(f.detector, DETECTOR_DEPENDENCY_PRESSURE);
        assert_eq!(f.scope.path, "src/file01.any");
        assert_eq!(f.disposition, Disposition::Advisory);
        assert_eq!(f.severity, Severity::High);
        assert!(f.required_outcome.contains("below"));
        assert_eq!(f.evidence.len(), 5);
    }

    #[test]
    fn keeps_balanced_graph_quiet() {
        let mut graph = dependency_test_graph(10);
        for source in 1..=10 {
            let target = if source == 10 { 1 } else { source + 1 };
            add_dependency(&mut graph, source, target, "depends-on");
        }
        assert!(detect(&graph, ".").is_empty());
    }

    #[test]
    fn deduplicates_symbol_edges_by_file() {
        let mut graph = dependency_test_graph(8);
        for _ in 0..20 {
            add_dependency(&mut graph, 1, 2, "calls");
        }
        for source in 2..8 {
            add_dependency(&mut graph, source, source + 1, "references");
        }
        assert!(detect(&graph, ".").is_empty());
    }

    #[test]
    fn ignores_virtual_package_and_directory_nodes() {
        let mut graph = dependency_test_graph(10);
        graph.sources.push(Node {
            node_id: 90,
            kind: "file".to_owned(),
            path: "@stdlib/fmt".to_owned(),
            name: "fmt".to_owned(),
            ..Default::default()
        });
        graph.sources.push(Node {
            node_id: 91,
            kind: "module".to_owned(),
            path: "internal/shared".to_owned(),
            name: "shared".to_owned(),
            ..Default::default()
        });
        for source in 1..=10 {
            graph.outgoing.entry(symbol_id(source)).or_default().extend([
                Relationship {
                    relation: "imports".to_owned(),
                    node: Node {
                        node_id: 90,
                        kind: "file".to_owned(),
                        path: "@stdlib/fmt".to_owned(),
                        name: "fmt".to_owned(),
                        ..Default::default()
                    },
                },
                Relationship {
                    relation: "depends-on".to_owned(),
                    node: Node {
                        node_id: 91,
                        kind: "module".to_owned(),
                        path: "internal/shared".to_owned(),
                        name: "shared".to_owned(),
                        ..Default::default()
                    },
                },
            ]);
            let next = if source == 10 { 1 } else { source + 1 };
            add_dependency(&mut graph, source, next, "references");
        }
        assert!(detect(&graph, ".").is_empty());

        let mut dir_graph = dependency_test_graph(8);
        dir_graph.sources.push(Node {
            node_id: 99,
            kind: "directory".to_owned(),
            path: "src".to_owned(),
            name: "src".to_owned(),
            ..Default::default()
        });
        for target in 1..=8 {
            dir_graph.outgoing.entry(99).or_default().push(Relationship {
                relation: "depends-on".to_owned(),
                node: Node {
                    node_id: target,
                    kind: "symbol".to_owned(),
                    path: file_path(target),
                    name: "target".to_owned(),
                    ..Default::default()
                },
            });
        }
        for source in 1..8 {
            add_dependency(&mut dir_graph, source, source + 1, "references");
        }
        assert!(detect(&dir_graph, ".").is_empty());
    }

    #[test]
    fn defers_highly_reused_central_hubs() {
        assert!(is_highly_reused_central_hub(30, 25));
        assert!(!is_highly_reused_central_hub(15, 11));
        assert!(!is_highly_reused_central_hub(1, 20));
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
    fn calibration_across_arcana_topology_families() {
        assert!(detect(&modular_calibration_graph(), ".").is_empty());
        assert!(detect(&layered_calibration_graph(), ".").is_empty());
        assert!(detect(&dense_subsystem_calibration_graph(), ".").is_empty());

        for graph in [entangled_calibration_graph(), hub_heavy_calibration_graph()] {
            let findings = detect(&graph, ".");
            assert_eq!(findings.len(), 4);
            let paths: HashSet<&str> = findings.iter().map(|f| f.scope.path.as_str()).collect();
            for hub in 1..=4 {
                assert!(paths.contains(file_path(hub).as_str()));
            }
        }
    }
}
