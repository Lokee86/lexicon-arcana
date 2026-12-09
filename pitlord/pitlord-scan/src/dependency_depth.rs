use pitlord_core::{Disposition, Evidence, Finding, PitlordError, Scope, Severity, finding_id};
use rustc_hash::FxHashSet;

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::{
    FileAdjGraph, FileId, PreparedScanGraph, RegionId, RegionTable,
    is_highly_reused_central_hub, summarized_paths,
};

pub const DETECTOR_DEPENDENCY_DEPTH: &str = "dependency-depth";

const MINIMUM_DEPENDENCY_DEPTH_HOPS: usize = 4;
const MINIMUM_DEPENDENCY_DEPTH_REGIONS: usize = 4;
const MINIMUM_DEPENDENCY_DEPTH_TRANSITIONS: usize = 3;
const MINIMUM_DOMINANT_DEPTH_GAP: usize = 2;
const MAXIMUM_DEPENDENCY_DEPTH_FINDINGS: usize = 20;

#[derive(Debug, Default)]
pub struct DependencyDepthAnalyzer;

impl Analyzer for DependencyDepthAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: DETECTOR_DEPENDENCY_DEPTH.to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: true,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        if let Some(prepared) = ctx.prepared {
            return Ok(detect_dependency_depth(prepared));
        }
        let prepared = PreparedScanGraph::build(ctx.graph);
        Ok(detect_dependency_depth(&prepared))
    }
}

#[derive(Clone, Copy, Default)]
struct DepthProfile {
    next: Option<FileId>,
    depth: usize,
    second_depth: usize,
    outgoing: usize,
    dominant: bool,
}

struct DepthWalk {
    paths: Vec<FileId>,
    single_steps: usize,
    dominated_steps: usize,
    minimum_gap: usize,
}

struct DepthCandidate {
    paths: Vec<FileId>,
    regions: Vec<String>,
    transitions: usize,
    single_steps: usize,
    dominated_steps: usize,
    minimum_gap: usize,
}

pub fn detect_dependency_depth(prepared: &PreparedScanGraph) -> Vec<Finding> {
    let unit_count = prepared.file_count();
    if unit_count < MINIMUM_DEPENDENCY_DEPTH_HOPS + 1 {
        return Vec::new();
    }

    let cyclic = &prepared.depth_cyclic_mask;
    let profiles = dependency_depth_profiles(&prepared.depth_graph, cyclic);
    let mut seen_gen = vec![0u32; unit_count];
    let mut walk_id = 0u32;
    let mut candidates = Vec::new();

    for idx in 0..unit_count {
        let fid = FileId(idx as u32);
        let profile = profiles[idx];
        if cyclic[idx]
            || !profile.dominant
            || has_dominant_predecessor(fid, &prepared.depth_graph, &profiles, cyclic)
        {
            continue;
        }
        walk_id += 1;
        let walk = follow_dominant_dependency_chain(
            fid,
            &prepared.depth_graph,
            &profiles,
            cyclic,
            &mut seen_gen,
            walk_id,
        );
        if walk.paths.len().saturating_sub(1) < MINIMUM_DEPENDENCY_DEPTH_HOPS {
            continue;
        }
        let (regions, transitions) =
            dependency_chain_regions(&walk.paths, &prepared.semantic_regions);
        if regions.len() < MINIMUM_DEPENDENCY_DEPTH_REGIONS
            || transitions < MINIMUM_DEPENDENCY_DEPTH_TRANSITIONS
        {
            continue;
        }
        candidates.push(DepthCandidate {
            paths: walk.paths,
            regions,
            transitions,
            single_steps: walk.single_steps,
            dominated_steps: walk.dominated_steps,
            minimum_gap: walk.minimum_gap,
        });
    }

    candidates.sort_by(|lhs, rhs| {
        rhs.paths
            .len()
            .cmp(&lhs.paths.len())
            .then_with(|| rhs.regions.len().cmp(&lhs.regions.len()))
            .then_with(|| lhs.paths[0].cmp(&rhs.paths[0]))
    });
    candidates.truncate(MAXIMUM_DEPENDENCY_DEPTH_FINDINGS);

    candidates
        .into_iter()
        .map(|c| c.into_finding(&prepared.files))
        .collect()
}

fn dependency_depth_profiles(graph: &FileAdjGraph, cyclic: &[bool]) -> Vec<DepthProfile> {
    let n = graph.len();
    let mut dag_outgoing: Vec<Vec<FileId>> = vec![Vec::new(); n];
    let mut indegree = vec![0usize; n];

    for idx in 0..n {
        if cyclic[idx] {
            continue;
        }
        let inc = graph.incoming[idx].len();
        let out = graph.outgoing[idx].len();
        if is_highly_reused_central_hub(inc, out) {
            continue;
        }
        for &target in &graph.outgoing[idx] {
            let tidx = target.0 as usize;
            if cyclic[tidx] {
                continue;
            }
            dag_outgoing[idx].push(target);
            indegree[tidx] += 1;
        }
    }

    let mut queue = Vec::new();
    for idx in 0..n {
        if !cyclic[idx] && indegree[idx] == 0 {
            queue.push(FileId(idx as u32));
        }
    }

    let mut order = Vec::with_capacity(n);
    let mut head = 0usize;
    while head < queue.len() {
        let current = queue[head];
        head += 1;
        order.push(current);
        for &target in &dag_outgoing[current.0 as usize] {
            let tidx = target.0 as usize;
            indegree[tidx] -= 1;
            if indegree[tidx] == 0 {
                queue.push(target);
            }
        }
    }

    let mut profiles = vec![DepthProfile::default(); n];
    for &fid in order.iter().rev() {
        let idx = fid.0 as usize;
        let mut branches: Vec<(FileId, usize)> = dag_outgoing[idx]
            .iter()
            .map(|&target| (target, profiles[target.0 as usize].depth + 1))
            .collect();
        branches.sort_by(|lhs, rhs| rhs.1.cmp(&lhs.1).then_with(|| lhs.0.cmp(&rhs.0)));

        let mut profile = DepthProfile {
            outgoing: branches.len(),
            ..DepthProfile::default()
        };
        if let Some(&(next, depth)) = branches.first() {
            profile.next = Some(next);
            profile.depth = depth;
        }
        if let Some(&(_, second_depth)) = branches.get(1) {
            profile.second_depth = second_depth;
        }
        profile.dominant = branches.len() == 1
            || (branches.len() > 1
                && profile.depth.saturating_sub(profile.second_depth) >= MINIMUM_DOMINANT_DEPTH_GAP);
        profiles[idx] = profile;
    }

    profiles
}

fn eligible_depth_incoming(file: FileId, graph: &FileAdjGraph, cyclic: &[bool]) -> usize {
    graph.incoming[file.0 as usize]
        .iter()
        .filter(|&&pred| !cyclic[pred.0 as usize])
        .count()
}

fn has_dominant_predecessor(
    file: FileId,
    graph: &FileAdjGraph,
    profiles: &[DepthProfile],
    cyclic: &[bool],
) -> bool {
    if eligible_depth_incoming(file, graph, cyclic) > 1 {
        return false;
    }
    graph.incoming[file.0 as usize].iter().any(|&pred| {
        let pidx = pred.0 as usize;
        !cyclic[pidx] && profiles[pidx].dominant && profiles[pidx].next == Some(file)
    })
}

fn follow_dominant_dependency_chain(
    start: FileId,
    graph: &FileAdjGraph,
    profiles: &[DepthProfile],
    cyclic: &[bool],
    seen_gen: &mut [u32],
    walk_id: u32,
) -> DepthWalk {
    let mut walk = DepthWalk {
        paths: Vec::new(),
        single_steps: 0,
        dominated_steps: 0,
        minimum_gap: usize::MAX,
    };
    let mut current = Some(start);
    while let Some(fid) = current {
        let idx = fid.0 as usize;
        if seen_gen[idx] == walk_id {
            break;
        }
        seen_gen[idx] = walk_id;
        walk.paths.push(fid);
        let profile = profiles[idx];
        let Some(next) = profile.next else {
            break;
        };
        if !profile.dominant {
            break;
        }
        if profile.outgoing == 1 {
            walk.single_steps += 1;
        } else {
            walk.dominated_steps += 1;
            walk.minimum_gap = walk
                .minimum_gap
                .min(profile.depth.saturating_sub(profile.second_depth));
        }
        if eligible_depth_incoming(next, graph, cyclic) > 1 {
            walk.paths.push(next);
            break;
        }
        current = Some(next);
    }
    if walk.dominated_steps == 0 {
        walk.minimum_gap = 0;
    }
    walk
}

fn dependency_chain_regions(chain: &[FileId], semantic: &RegionTable) -> (Vec<String>, usize) {
    let mut seen: FxHashSet<RegionId> = FxHashSet::default();
    let mut regions = Vec::new();
    let mut transitions = 0usize;
    let mut previous: Option<RegionId> = None;

    for &fid in chain {
        let rid = semantic.file_region[fid.0 as usize];
        if let Some(prev) = previous
            && rid != prev
        {
            transitions += 1;
        }
        previous = Some(rid);
        if seen.insert(rid) {
            regions.push(semantic.labels[rid.0 as usize].clone());
        }
    }

    (regions, transitions)
}

impl DepthCandidate {
    fn into_finding(self, files: &[String]) -> Finding {
        let path_strings: Vec<String> = self
            .paths
            .iter()
            .map(|fid| files[fid.0 as usize].clone())
            .collect();
        let hops = path_strings.len() - 1;
        let severity = if hops >= 9 && self.regions.len() >= 6 {
            Severity::High
        } else {
            Severity::Warning
        };
        let mut shape = format!(
            "{} single-dependency steps and {} depth-dominant steps",
            self.single_steps, self.dominated_steps
        );
        if self.dominated_steps > 0 {
            shape.push_str(&format!(
                "; dominant branches stay at least {} hops deeper than alternatives",
                self.minimum_gap
            ));
        }
        let chain_key = path_strings.join("\x00");
        let root_path = &path_strings[0];

        Finding {
            id: finding_id(DETECTOR_DEPENDENCY_DEPTH, &chain_key),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: DETECTOR_DEPENDENCY_DEPTH.to_owned(),
            language: String::new(),
            category: String::new(),
            disposition: Disposition::Advisory,
            severity,
            scope: Scope {
                kind: "dependency-chain".to_owned(),
                id: String::new(),
                path: root_path.clone(),
                name: format!("{hops}-hop dependency-depth corridor"),
            },
            location: None,
            summary: format!(
                "{hops} dependency hops form a narrow corridor across {} architectural regions",
                self.regions.len()
            ),
            rationale: "At each hop the chain either has one acyclic behavioral dependency or one branch that remains materially deeper than every alternative. Import-only edges do not establish depth, while cycles, shared convergence points, and heavily reused central foundations terminate the walk so incidental or shared infrastructure depth is not inherited by callers.".to_owned(),
            evidence: vec![
                Evidence {
                    kind: "dependency-chain".to_owned(),
                    message: summarized_paths(&path_strings, 10),
                },
                Evidence {
                    kind: "chain-regions".to_owned(),
                    message: format!(
                        "{} regions with {} region transitions: {}",
                        self.regions.len(),
                        self.transitions,
                        summarized_paths(&self.regions, 8)
                    ),
                },
                Evidence {
                    kind: "chain-shape".to_owned(),
                    message: shape,
                },
            ],
            required_outcome: format!(
                "Reduce or deliberately stabilize the {hops}-hop dependency corridor rooted at {root_path} so routine changes do not require traversing successive intermediary seams."
            ),
            recommended_action: "Collapse pass-through layers, move responsibility to a stable owner, or introduce a deliberate boundary that shortens the dominant dependency path without increasing cyclic coupling.".to_owned(),
            suggested_fix: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use pitlord_core::{Graph, Node, Relationship};

    use super::*;

    fn depth_test_graph(paths: &[&str]) -> Graph {
        let mut sources = Vec::new();
        for (idx, file_path) in paths.iter().enumerate() {
            let file_id = (idx + 1) as u32;
            sources.push(Node {
                node_id: file_id,
                kind: "file".to_owned(),
                path: (*file_path).to_owned(),
                name: "file".to_owned(),
                ..Default::default()
            });
            sources.push(Node {
                node_id: 10_000 + file_id,
                kind: "symbol".to_owned(),
                path: (*file_path).to_owned(),
                name: "symbol".to_owned(),
                ..Default::default()
            });
        }
        Graph {
            sources,
            outgoing: BTreeMap::new(),
            relationships: 0,
        }
    }

    fn add_depth_dep(
        graph: &mut Graph,
        paths: &[&str],
        source: usize,
        target: usize,
        relation: &str,
    ) {
        let source_id = (10_001 + source) as u32;
        let target_id = (10_001 + target) as u32;
        graph.outgoing.entry(source_id).or_default().push(Relationship {
            relation: relation.to_owned(),
            node: Node {
                node_id: target_id,
                kind: "symbol".to_owned(),
                path: paths[target].to_owned(),
                name: "target".to_owned(),
                ..Default::default()
            },
        });
        graph.relationships += 1;
    }

    fn detect(graph: &Graph) -> Vec<Finding> {
        let prepared = PreparedScanGraph::build(graph);
        detect_dependency_depth(&prepared)
    }

    #[test]
    fn finds_cross_region_serial_chain() {
        let paths = [
            "app/entry.go",
            "api/handler.go",
            "service/service.go",
            "domain/workflow.go",
            "storage/repository.go",
        ];
        let mut graph = depth_test_graph(&paths);
        let rels = ["calls", "depends-on", "extends"];
        for idx in 0..paths.len() - 1 {
            add_depth_dep(&mut graph, &paths, idx, idx + 1, rels[idx % 3]);
        }

        let findings = detect(&graph);
        assert_eq!(findings.len(), 1);
        let f = &findings[0];
        assert_eq!(f.detector, DETECTOR_DEPENDENCY_DEPTH);
        assert_eq!(f.scope.path, paths[0]);
        assert_eq!(f.disposition, Disposition::Advisory);
        assert_eq!(f.severity, Severity::Warning);
        assert!(f.summary.contains("4 dependency hops"));
        assert_eq!(f.evidence.len(), 3);
    }

    #[test]
    fn allows_shallow_side_dependencies() {
        let paths = [
            "app/entry.go",
            "api/handler.go",
            "service/service.go",
            "domain/workflow.go",
            "storage/repository.go",
            "transport/client.go",
            "foundation/core.go",
            "utility/a.go",
            "utility/b.go",
            "utility/c.go",
        ];
        let mut graph = depth_test_graph(&paths);
        for idx in 0..6 {
            add_depth_dep(&mut graph, &paths, idx, idx + 1, "depends-on");
            if idx < 3 {
                add_depth_dep(&mut graph, &paths, idx, 7 + idx, "calls");
            }
        }
        let findings = detect(&graph);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].evidence[2].message.contains("depth-dominant"));
    }

    #[test]
    fn promotes_very_deep_cross_region_chain() {
        let owned: Vec<String> = (0..10).map(|i| format!("layer{i}/file.go")).collect();
        let paths: Vec<&str> = owned.iter().map(String::as_str).collect();
        let mut graph = depth_test_graph(&paths);
        for idx in 0..paths.len() - 1 {
            add_depth_dep(&mut graph, &paths, idx, idx + 1, "depends-on");
        }
        let findings = detect(&graph);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, Severity::High);
    }

    #[test]
    fn keeps_single_region_wide_and_short_chains_quiet() {
        let owned_single: Vec<String> = (0..10).map(|i| format!("service/file{i}.go")).collect();
        let single_paths: Vec<&str> = owned_single.iter().map(String::as_str).collect();
        let mut g1 = depth_test_graph(&single_paths);
        for idx in 0..single_paths.len() - 1 {
            add_depth_dep(&mut g1, &single_paths, idx, idx + 1, "depends-on");
        }
        assert!(detect(&g1).is_empty());

        let mut owned_wide = Vec::new();
        for layer in 0..7 {
            for file in 0..3 {
                owned_wide.push(format!("layer{layer}/file{file}.go"));
            }
        }
        let wide_paths: Vec<&str> = owned_wide.iter().map(String::as_str).collect();
        let mut g2 = depth_test_graph(&wide_paths);
        for layer in 0..6 {
            for file in 0..3 {
                let src = layer * 3 + file;
                add_depth_dep(&mut g2, &wide_paths, src, (layer + 1) * 3 + file, "depends-on");
                add_depth_dep(
                    &mut g2,
                    &wide_paths,
                    src,
                    (layer + 1) * 3 + (file + 1) % 3,
                    "depends-on",
                );
            }
        }
        assert!(detect(&g2).is_empty());

        let short = ["a/a.go", "b/b.go", "c/c.go", "d/d.go"];
        let mut g3 = depth_test_graph(&short);
        for idx in 0..short.len() - 1 {
            add_depth_dep(&mut g3, &short, idx, idx + 1, "depends-on");
        }
        assert!(detect(&g3).is_empty());
    }

    #[test]
    fn restarts_at_shared_convergence_and_stops_at_central_foundation() {
        let conv = [
            "caller-a/a.go",
            "caller-b/b.go",
            "shared/root.go",
            "layer1/a.go",
            "layer2/b.go",
            "layer3/c.go",
            "layer4/d.go",
            "layer5/e.go",
            "layer6/f.go",
        ];
        let mut g = depth_test_graph(&conv);
        add_depth_dep(&mut g, &conv, 0, 2, "depends-on");
        add_depth_dep(&mut g, &conv, 1, 2, "depends-on");
        for idx in 2..conv.len() - 1 {
            add_depth_dep(&mut g, &conv, idx, idx + 1, "depends-on");
        }
        let findings = detect(&g);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].scope.path, "shared/root.go");

        let mut foundation_owned: Vec<String> = [
            "a/a.go",
            "b/b.go",
            "c/c.go",
            "foundation/core.go",
            "foundation/internal.go",
            "foundation/storage.go",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        for i in 0..24 {
            foundation_owned.push(format!("caller{i}/use.go"));
        }
        let fpaths: Vec<&str> = foundation_owned.iter().map(String::as_str).collect();
        let mut fg = depth_test_graph(&fpaths);
        for idx in 0..5 {
            add_depth_dep(&mut fg, &fpaths, idx, idx + 1, "depends-on");
        }
        for idx in 6..fpaths.len() {
            add_depth_dep(&mut fg, &fpaths, idx, 3, "depends-on");
        }
        assert!(detect(&fg).is_empty());
    }

    #[test]
    fn defers_cycles_and_ignores_reference_or_import_only_chains() {
        let paths = [
            "a/a.go", "b/b.go", "c/c.go", "d/d.go", "e/e.go", "f/f.go", "g/g.go", "h/h.go",
        ];
        let mut cyc = depth_test_graph(&paths);
        for idx in 0..paths.len() - 1 {
            add_depth_dep(&mut cyc, &paths, idx, idx + 1, "depends-on");
        }
        add_depth_dep(&mut cyc, &paths, 3, 2, "depends-on");
        assert!(detect(&cyc).is_empty());

        for rel in ["references", "imports"] {
            let short = &paths[..7];
            let mut g = depth_test_graph(short);
            for idx in 0..short.len() - 1 {
                add_depth_dep(&mut g, short, idx, idx + 1, rel);
            }
            assert!(detect(&g).is_empty());
        }
    }
}
