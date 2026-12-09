use pitlord_core::path::posix_dir;
use pitlord_core::{Disposition, Evidence, Finding, PitlordError, Scope, Severity, finding_id};
use rustc_hash::FxHashMap;

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::{FileId, PreparedScanGraph, RegionId, RegionTable, summarized_paths};

pub const DETECTOR_DEPENDENCY_KNOTS: &str = "dependency-knots";

const MINIMUM_SINGLE_REGION_KNOT_DENSITY: f64 = 0.06;
const MAXIMUM_DEPENDENCY_KNOT_FINDINGS: usize = 20;

#[derive(Debug, Default)]
pub struct DependencyKnotsAnalyzer;

impl Analyzer for DependencyKnotsAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: DETECTOR_DEPENDENCY_KNOTS.to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: true,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        if let Some(prepared) = ctx.prepared {
            return Ok(detect_dependency_knots(prepared));
        }
        let prepared = PreparedScanGraph::build(ctx.graph);
        Ok(detect_dependency_knots(&prepared))
    }
}

struct DependencyKnot {
    members: Vec<FileId>,
    internal_edges: usize,
    regions: Vec<String>,
    density: f64,
}

pub fn detect_dependency_knots(prepared: &PreparedScanGraph) -> Vec<Finding> {
    let unit_count = prepared.file_count();
    if unit_count < 2 {
        return Vec::new();
    }

    let boundary_aware = prepared.semantic_regions.distinct_count() > 1;
    let mut member_mask = vec![false; unit_count];
    let mut knots = Vec::new();

    for members in &prepared.knot_sccs {
        if members.len() < 2 {
            continue;
        }
        let regions = dependency_component_regions(members, &prepared.semantic_regions);
        let internal_edges =
            dependency_component_internal_edges(members, prepared, &mut member_mask);
        let possible = members.len() * (members.len() - 1);
        let density = (internal_edges as f64) / (possible as f64);

        if boundary_aware {
            if regions.len() < 2 {
                continue;
            }
        } else if density < MINIMUM_SINGLE_REGION_KNOT_DENSITY {
            continue;
        }

        if regions.len() == 2 && conventional_implementation_seam(members, &prepared.files) {
            continue;
        }

        knots.push(DependencyKnot {
            members: members.clone(),
            internal_edges,
            regions,
            density,
        });
    }

    knots.sort_by(|lhs, rhs| {
        rhs.regions
            .len()
            .cmp(&lhs.regions.len())
            .then_with(|| rhs.members.len().cmp(&lhs.members.len()))
            .then_with(|| rhs.density.total_cmp(&lhs.density))
            .then_with(|| lhs.members[0].cmp(&rhs.members[0]))
    });
    knots.truncate(MAXIMUM_DEPENDENCY_KNOT_FINDINGS);

    knots
        .into_iter()
        .map(|k| k.into_finding(&prepared.files))
        .collect()
}

fn dependency_component_regions(members: &[FileId], semantic: &RegionTable) -> Vec<String> {
    let mut by_id: FxHashMap<RegionId, &str> = FxHashMap::default();
    for &fid in members {
        let rid = semantic.file_region[fid.0 as usize];
        by_id.insert(rid, semantic.labels[rid.0 as usize].as_str());
    }
    let mut labels: Vec<String> = by_id.into_values().map(str::to_owned).collect();
    labels.sort_unstable();
    labels
}

fn dependency_component_internal_edges(
    members: &[FileId],
    prepared: &PreparedScanGraph,
    member_mask: &mut [bool],
) -> usize {
    for &fid in members {
        member_mask[fid.0 as usize] = true;
    }
    let mut count = 0usize;
    for &fid in members {
        for &target in &prepared.knot_graph.outgoing[fid.0 as usize] {
            if member_mask[target.0 as usize] {
                count += 1;
            }
        }
    }
    for &fid in members {
        member_mask[fid.0 as usize] = false;
    }
    count
}

fn conventional_implementation_seam(members: &[FileId], files: &[String]) -> bool {
    if members.len() != 2 {
        return false;
    }
    let first = posix_dir(&files[members[0].0 as usize]);
    let second = posix_dir(&files[members[1].0 as usize]);
    implementation_child_directory(first, second) || implementation_child_directory(second, first)
}

fn implementation_child_directory(parent: &str, child: &str) -> bool {
    let prefix = format!("{parent}/");
    let Some(relative) = child.strip_prefix(&prefix) else {
        return false;
    };
    let first_segment = relative.split('/').next().unwrap_or("");
    matches!(first_segment, "impl" | "internal" | "implementation")
}

impl DependencyKnot {
    fn into_finding(self, files: &[String]) -> Finding {
        let member_paths: Vec<String> = self
            .members
            .iter()
            .map(|fid| files[fid.0 as usize].clone())
            .collect();
        let severity = if self.regions.len() >= 3 || member_paths.len() >= 8 {
            Severity::High
        } else {
            Severity::Warning
        };
        let member_summary = summarized_paths(&member_paths, 8);
        let region_summary = summarized_paths(&self.regions, 6);
        let component_key = member_paths.join("\x00");
        let root_path = &member_paths[0];
        let count = member_paths.len();
        let possible = count * (count - 1);

        Finding {
            id: finding_id(DETECTOR_DEPENDENCY_KNOTS, &component_key),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: DETECTOR_DEPENDENCY_KNOTS.to_owned(),
            language: String::new(),
            category: String::new(),
            disposition: Disposition::Advisory,
            severity,
            scope: Scope {
                kind: "dependency-component".to_owned(),
                id: String::new(),
                path: root_path.clone(),
                name: format!("{count}-file dependency knot"),
            },
            location: None,
            summary: format!("{count} files form a cyclic dependency knot"),
            rationale: "Every file in the component can reach every other through dependency edges, so changes can circulate through the component instead of following one directional boundary.".to_owned(),
            evidence: vec![
                Evidence {
                    kind: "cycle-members".to_owned(),
                    message: format!("{count} mutually reachable production files: {member_summary}"),
                },
                Evidence {
                    kind: "cycle-regions".to_owned(),
                    message: format!(
                        "component spans {} architectural regions: {region_summary}",
                        self.regions.len()
                    ),
                },
                Evidence {
                    kind: "cycle-density".to_owned(),
                    message: format!(
                        "{} internal directed file dependencies ({:.1}% of {possible} possible)",
                        self.internal_edges,
                        self.density * 100.0
                    ),
                },
            ],
            required_outcome: format!(
                "Break the strongly connected dependency component rooted at {root_path} so its {count} files are no longer mutually reachable through dependency edges."
            ),
            recommended_action: "Reverse, remove, or interpose a dependency boundary so the component has a directional dependency flow while preserving cohesive ownership.".to_owned(),
            suggested_fix: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use pitlord_core::{Graph, Node, Relationship};

    use super::*;
    use crate::prepared::prepared_from_unit_edges;

    fn file_path(id: u32) -> String {
        format!("src/file{id:02}.any")
    }

    fn symbol_id(file_id: u32) -> u32 {
        1_000 + file_id
    }

    fn dependency_test_graph(file_count: u32) -> Graph {
        let mut sources = Vec::new();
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
                kind: "symbol".to_owned(),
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

    #[test]
    fn finds_cross_region_cycle() {
        let prepared = prepared_from_unit_edges(
            &[
                ("api/handler.any", &["service/usecase.any"]),
                ("service/usecase.any", &["storage/store.any"]),
                ("storage/store.any", &["api/handler.any"]),
                ("model/value.any", &[]),
            ],
            "imports",
        );
        let findings = detect_dependency_knots(&prepared);
        assert_eq!(findings.len(), 1);
        let f = &findings[0];
        assert_eq!(f.detector, DETECTOR_DEPENDENCY_KNOTS);
        assert_eq!(f.scope.path, "api/handler.any");
        assert_eq!(f.severity, Severity::High);
        assert_eq!(f.evidence.len(), 3);
        assert!(f.required_outcome.contains("no longer mutually reachable"));
    }

    #[test]
    fn ignores_generic_reference_and_call_cycles_while_keeping_import_cycles() {
        for rel in ["references", "calls"] {
            let mut graph = dependency_test_graph(2);
            add_dependency(&mut graph, 1, 2, rel);
            add_dependency(&mut graph, 2, 1, rel);
            let prepared = PreparedScanGraph::build(&graph);
            assert!(detect_dependency_knots(&prepared).is_empty());
        }

        let mut graph = dependency_test_graph(2);
        add_dependency(&mut graph, 1, 2, "imports");
        add_dependency(&mut graph, 2, 1, "imports");
        let prepared = PreparedScanGraph::build(&graph);
        let findings = detect_dependency_knots(&prepared);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, Severity::Warning);
    }

    #[test]
    fn ignores_local_cycle_when_repository_has_boundaries() {
        let prepared = prepared_from_unit_edges(
            &[
                ("parser/a.any", &["parser/b.any"]),
                ("parser/b.any", &["parser/a.any"]),
                ("other/c.any", &[]),
            ],
            "imports",
        );
        assert!(detect_dependency_knots(&prepared).is_empty());
    }

    #[test]
    fn suppresses_tiny_implementation_seams_only() {
        let seam = prepared_from_unit_edges(
            &[
                ("src/api/Key.any", &["src/api/impl/Reflection.any"]),
                ("src/api/impl/Reflection.any", &["src/api/Key.any"]),
                ("src/other/Control.any", &[]),
            ],
            "imports",
        );
        assert!(detect_dependency_knots(&seam).is_empty());

        let util = prepared_from_unit_edges(
            &[
                ("src/api/Config.any", &["src/api/util/Properties.any"]),
                ("src/api/util/Properties.any", &["src/api/Config.any"]),
                ("src/other/Control.any", &[]),
            ],
            "imports",
        );
        assert_eq!(detect_dependency_knots(&util).len(), 1);
    }

    #[test]
    fn single_region_fallback_requires_density() {
        let dense = prepared_from_unit_edges(
            &[
                ("src/a.any", &["src/b.any", "src/c.any"]),
                ("src/b.any", &["src/a.any", "src/c.any"]),
                ("src/c.any", &["src/a.any", "src/b.any"]),
            ],
            "imports",
        );
        assert_eq!(detect_dependency_knots(&dense).len(), 1);

        let paths: Vec<String> = (0..20).map(|i| format!("src/file{i:02}.any")).collect();
        let nexts: Vec<Vec<&str>> = (0..20).map(|i| vec![paths[(i + 1) % 20].as_str()]).collect();
        let units: Vec<(&str, &[&str])> = paths
            .iter()
            .zip(nexts.iter())
            .map(|(p, n)| (p.as_str(), n.as_slice()))
            .collect();
        let sparse = prepared_from_unit_edges(&units, "imports");
        assert!(detect_dependency_knots(&sparse).is_empty());
    }

    #[test]
    fn calibration_across_topologies() {
        fn directionalize(mut graph: Graph) -> Graph {
            for rels in graph.outgoing.values_mut() {
                for rel in rels {
                    if rel.relation == "references" || rel.relation == "calls" {
                        rel.relation = "imports".to_owned();
                    }
                }
            }
            graph
        }

        let mut entangled = dependency_test_graph(64);
        for target in 5..=64 {
            let hub = (target - 5) % 4 + 1;
            add_dependency(&mut entangled, hub, target, "calls");
            add_dependency(&mut entangled, target, hub, "references");
            for offset in [1, 7, 13] {
                let other = 5 + ((target - 5 + offset) % 60);
                add_dependency(&mut entangled, target, other, "depends-on");
            }
        }
        assert_eq!(
            detect_dependency_knots(&PreparedScanGraph::build(&directionalize(entangled))).len(),
            1
        );

        let mut dense = dependency_test_graph(64);
        for source in 1..=16 {
            for target in 1..=16 {
                if source != target {
                    add_dependency(&mut dense, source, target, "calls");
                }
            }
            add_dependency(&mut dense, source, 16 + source, "references");
        }
        for source in 17..=64 {
            let next = if source + 1 > 64 { 17 } else { source + 1 };
            add_dependency(&mut dense, source, next, "references");
        }
        assert_eq!(
            detect_dependency_knots(&PreparedScanGraph::build(&directionalize(dense))).len(),
            1
        );
    }
}
