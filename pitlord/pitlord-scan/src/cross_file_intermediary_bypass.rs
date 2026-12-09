use std::collections::BTreeSet;

use pitlord_core::path::posix_dir;
use pitlord_core::{
    Disposition, Evidence, Finding, Graph, Node, PitlordError, Scope, Severity, finding_id,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::normalized_unit_path;
use crate::symbol_intermediary_bypass::{
    SymbolCallGraph, SymbolWrapper, build_symbol_call_graph, symbol_bypass_file_paths,
    symbol_label, symbol_wrappers,
};

pub const DETECTOR_CROSS_FILE_INTERMEDIARY_BYPASS: &str = "cross-file-intermediary-bypass";

const MINIMUM_ESTABLISHED_INTERMEDIARY_CALLERS: usize = 2;
const MAXIMUM_INTERMEDIARY_SPAN_LINES: u32 = 5;
const MAXIMUM_TARGET_CALLER_FILES: usize = 2;
const MAXIMUM_CROSS_FILE_BYPASS_FINDINGS: usize = 20;

#[derive(Debug, Default)]
pub struct CrossFileIntermediaryBypassAnalyzer;

impl Analyzer for CrossFileIntermediaryBypassAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: DETECTOR_CROSS_FILE_INTERMEDIARY_BYPASS.to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: false,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        Ok(detect_cross_file_intermediary_bypass(
            ctx.graph,
            ctx.path_prefix,
        ))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DependencyRegion {
    id: String,
    label: String,
}

struct CrossFileIntermediaryBypassCandidate {
    caller: Node,
    intermediary: Node,
    target: Node,
    peer_caller: Node,
    incoming: usize,
}

pub fn detect_cross_file_intermediary_bypass(graph: &Graph, _scope_path: &str) -> Vec<Finding> {
    let calls = build_symbol_call_graph(graph);
    let files = symbol_bypass_file_paths(&graph.sources);
    let regions = semantic_dependency_regions(graph, &files);
    let wrappers = symbol_wrappers(&calls);
    let mut candidates = cross_file_intermediary_bypass_candidates(&calls, &wrappers, &regions);
    candidates.truncate(MAXIMUM_CROSS_FILE_BYPASS_FINDINGS);
    candidates
        .into_iter()
        .map(CrossFileIntermediaryBypassCandidate::into_finding)
        .collect()
}

fn semantic_dependency_regions(
    graph: &Graph,
    file_paths: &FxHashSet<String>,
) -> FxHashMap<String, DependencyRegion> {
    let mut regions = FxHashMap::default();
    let mut containers: Vec<&Node> = graph
        .sources
        .iter()
        .filter(|n| n.kind == "namespace" || n.kind == "module")
        .collect();
    containers.sort_by(|left, right| {
        left.kind
            .cmp(&right.kind)
            .then_with(|| left.key.cmp(&right.key))
    });
    assign_container_regions(graph, &containers, file_paths, &mut regions, "namespace", false);
    assign_container_regions(graph, &containers, file_paths, &mut regions, "module", true);
    regions
}

fn assign_container_regions(
    graph: &Graph,
    containers: &[&Node],
    file_paths: &FxHashSet<String>,
    regions: &mut FxHashMap<String, DependencyRegion>,
    kind: &str,
    require_multi_file: bool,
) {
    for &container in containers {
        if container.kind != kind {
            continue;
        }
        let members = container_production_files(graph, container, file_paths);
        if require_multi_file && members.len() < 2 {
            continue;
        }
        let region = DependencyRegion {
            id: format!("{kind}:{}", container.key),
            label: semantic_region_label(container, &members),
        };
        for member in members {
            regions.entry(member).or_insert_with(|| region.clone());
        }
    }
}

fn container_production_files(
    graph: &Graph,
    container: &Node,
    file_paths: &FxHashSet<String>,
) -> Vec<String> {
    let Some(relationships) = graph.outgoing.get(&container.node_id) else {
        return Vec::new();
    };
    let mut members = BTreeSet::new();
    for relationship in relationships {
        if relationship.relation != "contains" && relationship.relation != "defines" {
            continue;
        }
        let member = normalized_unit_path(&relationship.node.path);
        if file_paths.contains(&member) {
            members.insert(member);
            continue;
        }
        if let Some(span) = &relationship.node.span {
            let span_member = normalized_unit_path(&span.path);
            if file_paths.contains(&span_member) {
                members.insert(span_member);
            }
        }
    }
    members.into_iter().collect()
}

fn semantic_region_label(container: &Node, members: &[String]) -> String {
    if container.kind == "namespace" && !container.name.is_empty() {
        return format!("namespace {}", container.name);
    }
    if container.kind == "module" && !container.path.is_empty() {
        return format!("module {}", normalized_unit_path(&container.path));
    }
    if let Some(first) = members.first() {
        return posix_dir(first).to_owned();
    }
    format!("{} {}", container.kind, container.key)
}

fn dependency_region_for_file(
    file: &str,
    semantic: &FxHashMap<String, DependencyRegion>,
) -> DependencyRegion {
    if let Some(region) = semantic.get(file) {
        return region.clone();
    }
    let directory = posix_dir(file);
    DependencyRegion {
        id: format!("directory:{directory}"),
        label: directory.to_owned(),
    }
}

fn same_dependency_region(
    left: &str,
    right: &str,
    regions: &FxHashMap<String, DependencyRegion>,
) -> bool {
    dependency_region_for_file(left, regions).id == dependency_region_for_file(right, regions).id
}

fn same_symbol_name(left: &Node, right: &Node) -> bool {
    let left_trimmed = left.name.trim();
    !left_trimmed.is_empty() && left_trimmed.to_lowercase() == right.name.trim().to_lowercase()
}

fn short_intermediary(node: &Node) -> bool {
    let Some(span) = &node.span else {
        return false;
    };
    span.start_line > 0
        && span.end_line >= span.start_line
        && (span.end_line - span.start_line) < MAXIMUM_INTERMEDIARY_SPAN_LINES
}

fn target_caller_file_count(graph: &SymbolCallGraph, target: &Node) -> usize {
    let Some(callers) = graph.incoming.get(&target.node_id) else {
        return 0;
    };
    let mut files = FxHashSet::default();
    for &source_id in callers {
        files.insert(normalized_unit_path(&graph.nodes[&source_id].path));
    }
    files.len()
}

fn named_same_file_intermediary_peer(
    graph: &SymbolCallGraph,
    caller: &Node,
    intermediary: &Node,
) -> Option<Node> {
    let incoming = graph.incoming.get(&intermediary.node_id)?;
    let intermediary_file = normalized_unit_path(&intermediary.path);
    let mut peers: Vec<&Node> = incoming
        .iter()
        .map(|source_id| &graph.nodes[source_id])
        .filter(|peer| {
            normalized_unit_path(&peer.path) == intermediary_file && same_symbol_name(peer, caller)
        })
        .collect();
    if peers.is_empty() {
        return None;
    }
    peers.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.node_id.cmp(&right.node_id))
    });
    Some(peers[0].clone())
}

fn cross_file_intermediary_bypass_candidates(
    graph: &SymbolCallGraph,
    wrappers: &[SymbolWrapper],
    regions: &FxHashMap<String, DependencyRegion>,
) -> Vec<CrossFileIntermediaryBypassCandidate> {
    let mut candidates = Vec::new();
    for wrapper in wrappers {
        let intermediary_file = normalized_unit_path(&wrapper.intermediary.path);
        let target_file = normalized_unit_path(&wrapper.target.path);
        if !same_dependency_region(&intermediary_file, &target_file, regions)
            || same_symbol_name(&wrapper.intermediary, &wrapper.target)
            || !short_intermediary(&wrapper.intermediary)
            || target_caller_file_count(graph, &wrapper.target) > MAXIMUM_TARGET_CALLER_FILES
        {
            continue;
        }
        let incoming = graph
            .incoming
            .get(&wrapper.intermediary.node_id)
            .map_or(0, FxHashSet::len);
        if incoming < MINIMUM_ESTABLISHED_INTERMEDIARY_CALLERS {
            continue;
        }
        let Some(target_callers) = graph.incoming.get(&wrapper.target.node_id) else {
            continue;
        };
        for &caller_id in target_callers {
            let caller = &graph.nodes[&caller_id];
            let caller_file = normalized_unit_path(&caller.path);
            if caller.node_id == wrapper.intermediary.node_id
                || caller_file == intermediary_file
                || !same_dependency_region(&caller_file, &intermediary_file, regions)
            {
                continue;
            }
            if graph
                .outgoing
                .get(&caller.node_id)
                .is_some_and(|out| out.contains(&wrapper.intermediary.node_id))
            {
                continue;
            }
            let Some(peer_caller) =
                named_same_file_intermediary_peer(graph, caller, &wrapper.intermediary)
            else {
                continue;
            };
            candidates.push(CrossFileIntermediaryBypassCandidate {
                caller: caller.clone(),
                intermediary: wrapper.intermediary.clone(),
                target: wrapper.target.clone(),
                peer_caller,
                incoming,
            });
        }
    }
    candidates.sort_by(|left, right| {
        left.caller
            .path
            .cmp(&right.caller.path)
            .then_with(|| left.caller.name.cmp(&right.caller.name))
            .then_with(|| left.intermediary.path.cmp(&right.intermediary.path))
            .then_with(|| left.intermediary.name.cmp(&right.intermediary.name))
            .then_with(|| left.target.path.cmp(&right.target.path))
            .then_with(|| left.target.name.cmp(&right.target.name))
            .then_with(|| left.caller.node_id.cmp(&right.caller.node_id))
            .then_with(|| left.intermediary.node_id.cmp(&right.intermediary.node_id))
            .then_with(|| left.target.node_id.cmp(&right.target.node_id))
    });
    candidates
}

impl CrossFileIntermediaryBypassCandidate {
    fn into_finding(self) -> Finding {
        let caller = symbol_label(&self.caller);
        let intermediary = symbol_label(&self.intermediary);
        let target = symbol_label(&self.target);
        let peer = symbol_label(&self.peer_caller);
        let scope_key = format!(
            "{}\x00{}\x00{}",
            self.caller.identity, self.intermediary.identity, self.target.identity
        );
        Finding {
            id: finding_id(DETECTOR_CROSS_FILE_INTERMEDIARY_BYPASS, &scope_key),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: DETECTOR_CROSS_FILE_INTERMEDIARY_BYPASS.to_owned(),
            language: String::new(),
            category: String::new(),
            disposition: Disposition::Advisory,
            severity: Severity::Warning,
            scope: Scope {
                kind: DETECTOR_CROSS_FILE_INTERMEDIARY_BYPASS.to_owned(),
                id: String::new(),
                path: normalized_unit_path(&self.caller.path),
                name: self.caller.name,
            },
            location: None,
            summary: format!("{caller} bypasses a cross-file intermediary"),
            rationale: format!(
                "{caller} calls {target} directly while established same-region intermediary {intermediary} still owns that narrow downstream call; same-named peer {peer} routes through the intermediary alongside {} total callers.",
                self.incoming
            ),
            evidence: vec![
                Evidence {
                    kind: "direct-call".to_owned(),
                    message: format!("{caller} calls {target} directly across files"),
                },
                Evidence {
                    kind: "intermediary".to_owned(),
                    message: format!("{intermediary} is a short one-hop intermediary for {target}"),
                },
                Evidence {
                    kind: "peer-route".to_owned(),
                    message: format!(
                        "same-file peer {peer} still routes through {intermediary}; intermediary has {} callers",
                        self.incoming
                    ),
                },
            ],
            required_outcome: "Remove the exceptional direct caller-to-target edge, or remove/refactor the intermediary so the same-region call path no longer presents it as the owning seam.".to_owned(),
            recommended_action: format!(
                "Route {caller} through {intermediary} when that intermediary still owns the call boundary; otherwise redesign or remove the intermediary explicitly."
            ),
            suggested_fix: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pitlord_core::{Relationship, Span};

    use super::*;

    fn cross_file_intermediary_path() -> &'static str {
        "services/game-server/internal/game/match.go"
    }

    fn cross_file_target_path() -> &'static str {
        "services/game-server/internal/game/match_mode_evaluation.go"
    }

    fn add_file_node(graph: &mut Graph, id: u32, file: &str) {
        graph.sources.push(Node {
            node_id: id,
            kind: "file".to_owned(),
            path: file.to_owned(),
            name: file.to_owned(),
            ..Default::default()
        });
    }

    fn symbol_node(id: u32, name: &str, file: &str) -> Node {
        Node {
            node_id: id,
            identity: format!("{file}::{name}"),
            kind: "function".to_owned(),
            path: file.to_owned(),
            name: name.to_owned(),
            ..Default::default()
        }
    }

    fn add_symbol_node(graph: &mut Graph, id: u32, name: &str, file: &str) -> Node {
        let node = symbol_node(id, name, file);
        graph.sources.push(node.clone());
        node
    }

    fn add_symbol_call(graph: &mut Graph, source: &Node, target: &Node) {
        graph
            .outgoing
            .entry(source.node_id)
            .or_default()
            .push(Relationship {
                relation: "calls".to_owned(),
                node: target.clone(),
            });
    }

    fn set_symbol_name(graph: &mut Graph, node_id: u32, name: &str) {
        for node in &mut graph.sources {
            if node.node_id == node_id {
                node.name = name.to_owned();
                node.identity = format!("{}::{name}", node.path);
            }
        }
        for rels in graph.outgoing.values_mut() {
            for rel in rels {
                if rel.node.node_id == node_id {
                    rel.node.name = name.to_owned();
                    rel.node.identity = format!("{}::{name}", rel.node.path);
                }
            }
        }
    }

    fn set_symbol_span(graph: &mut Graph, node_id: u32, start_line: u32, end_line: u32) {
        for node in &mut graph.sources {
            if node.node_id == node_id {
                node.span = Some(Span {
                    path: node.path.clone(),
                    start_line,
                    end_line,
                    ..Default::default()
                });
            }
        }
    }

    fn move_symbol_to_file(graph: &mut Graph, node_id: u32, file: &str) {
        for node in &mut graph.sources {
            if node.node_id == node_id {
                node.path = file.to_owned();
                node.identity = format!("{file}::{}", node.name);
            }
        }
        for rels in graph.outgoing.values_mut() {
            for rel in rels {
                if rel.node.node_id == node_id {
                    rel.node.path = file.to_owned();
                    rel.node.identity = format!("{file}::{}", rel.node.name);
                }
            }
        }
    }

    fn cross_file_name_aligned_fixture() -> Graph {
        let mut graph = Graph::default();
        let caller_file = "services/game-server/internal/devtools/streamruntime/simulation.go";
        let intermediary_file = "services/game-server/internal/devtools/streamruntime/runtime.go";
        let target_file =
            "services/game-server/internal/devtools/streamruntime/continuous_bullet_streams.go";
        add_file_node(&mut graph, 1, caller_file);
        add_file_node(&mut graph, 2, intermediary_file);
        add_file_node(&mut graph, 3, target_file);
        let caller = add_symbol_node(&mut graph, 10, "StepContinuousBulletStreams", caller_file);
        let intermediary = add_symbol_node(
            &mut graph,
            11,
            "StepContinuousBulletStreams",
            intermediary_file,
        );
        let target = add_symbol_node(&mut graph, 12, "Step", target_file);
        set_symbol_span(&mut graph, 11, 20, 22);
        add_symbol_call(&mut graph, &intermediary, &target);
        add_symbol_call(&mut graph, &caller, &target);
        graph
    }

    fn cross_file_established_peer_fixture() -> Graph {
        let mut graph = Graph::default();
        let caller_file = "services/game-server/internal/game/control_match.go";
        let intermediary_file = cross_file_intermediary_path();
        let target_file = cross_file_target_path();
        add_file_node(&mut graph, 1, caller_file);
        add_file_node(&mut graph, 2, intermediary_file);
        add_file_node(&mut graph, 3, target_file);
        let caller = add_symbol_node(&mut graph, 10, "MatchDecision", caller_file);
        let intermediary =
            add_symbol_node(&mut graph, 11, "matchDecisionLocked", intermediary_file);
        let target = add_symbol_node(&mut graph, 12, "evaluateMatchDecisionLocked", target_file);
        let peer = add_symbol_node(&mut graph, 13, "MatchDecision", intermediary_file);
        let other_peer = add_symbol_node(&mut graph, 14, "IsGameOver", intermediary_file);
        set_symbol_span(&mut graph, 11, 42, 44);
        add_symbol_call(&mut graph, &intermediary, &target);
        add_symbol_call(&mut graph, &peer, &intermediary);
        add_symbol_call(&mut graph, &other_peer, &intermediary);
        add_symbol_call(&mut graph, &caller, &target);
        graph
    }

    #[test]
    fn finds_established_named_peer_route() {
        let graph = cross_file_established_peer_fixture();
        let findings = detect_cross_file_intermediary_bypass(&graph, ".");
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.detector, DETECTOR_CROSS_FILE_INTERMEDIARY_BYPASS);
        assert_eq!(finding.scope.name, "MatchDecision");
        assert_eq!(finding.severity, Severity::Warning);
        assert_eq!(finding.evidence.len(), 3);
        assert_eq!(finding.evidence[2].kind, "peer-route");
    }

    #[test]
    fn keeps_abandoned_parallel_wrappers_quiet() {
        let graph = cross_file_name_aligned_fixture();
        assert!(detect_cross_file_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn rejects_same_named_overload_target() {
        let mut graph = cross_file_established_peer_fixture();
        set_symbol_name(&mut graph, 12, "matchDecisionLocked");
        assert!(detect_cross_file_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn requires_narrow_target_ownership() {
        let mut graph = cross_file_established_peer_fixture();
        let other_file = "services/game-server/internal/game/other.go";
        add_file_node(&mut graph, 20, other_file);
        let other = add_symbol_node(&mut graph, 21, "OtherDecision", other_file);
        let target = symbol_node(12, "evaluateMatchDecisionLocked", cross_file_target_path());
        add_symbol_call(&mut graph, &other, &target);
        assert!(detect_cross_file_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn requires_short_intermediary() {
        let mut graph = cross_file_established_peer_fixture();
        set_symbol_span(&mut graph, 11, 10, 30);
        assert!(detect_cross_file_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn requires_same_region() {
        let mut graph = cross_file_established_peer_fixture();
        let other_region_file = "services/game-server/internal/other/control_match.go";
        move_symbol_to_file(&mut graph, 10, other_region_file);
        add_file_node(&mut graph, 99, other_region_file);
        assert!(detect_cross_file_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn leaves_same_file_case_to_local_detector() {
        let mut graph = cross_file_established_peer_fixture();
        move_symbol_to_file(&mut graph, 10, cross_file_intermediary_path());
        assert!(detect_cross_file_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn analyzer_metadata_and_analyze_match_contract() {
        let analyzer = CrossFileIntermediaryBypassAnalyzer;
        let meta = analyzer.metadata();
        assert_eq!(meta.id, DETECTOR_CROSS_FILE_INTERMEDIARY_BYPASS);
        assert_eq!(meta.category, "architecture");
        assert!(meta.requires_graph);
        assert!(!meta.requires_prepared_graph);
        assert!(meta.capabilities.is_empty());

        let graph = cross_file_established_peer_fixture();
        let ctx = AnalyzerContext {
            graph: &graph,
            prepared: None,
            path_prefix: ".",
            repo_root: std::path::Path::new("."),
            snapshot_path: std::path::Path::new(""),
            timeout: None,
        };
        let findings = Arc::new(analyzer).analyze(&ctx).unwrap();
        assert_eq!(findings.len(), 1);
    }
}
