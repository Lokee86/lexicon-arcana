use pitlord_core::{Disposition, Evidence, Finding, Graph, Node, PitlordError, Scope, Severity, finding_id};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::normalized_unit_path;

pub const DETECTOR_SYMBOL_INTERMEDIARY_BYPASS: &str = "symbol-intermediary-bypass";

const MINIMUM_SYMBOL_WRAPPER_PEERS: usize = 3;
const MAXIMUM_SYMBOL_BYPASS_FINDINGS: usize = 20;

#[derive(Debug, Default)]
pub struct SymbolIntermediaryBypassAnalyzer;

impl Analyzer for SymbolIntermediaryBypassAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: DETECTOR_SYMBOL_INTERMEDIARY_BYPASS.to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: false,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        Ok(detect_symbol_intermediary_bypass(ctx.graph, ctx.path_prefix))
    }
}

pub(crate) struct SymbolCallGraph {
    pub nodes: FxHashMap<u32, Node>,
    pub outgoing: FxHashMap<u32, FxHashSet<u32>>,
    pub incoming: FxHashMap<u32, FxHashSet<u32>>,
}

#[derive(Clone)]
pub(crate) struct SymbolWrapper {
    pub intermediary: Node,
    pub target: Node,
}

#[derive(Default)]
struct SymbolWrapperFamilyMetrics {
    active_wrappers: usize,
    support: FxHashMap<u32, usize>,
}

struct SymbolIntermediaryBypassCandidate {
    caller: Node,
    intermediary: Node,
    target: Node,
    shared_support: Node,
    peer_wrappers: usize,
}

pub fn detect_symbol_intermediary_bypass(graph: &Graph, _scope_path: &str) -> Vec<Finding> {
    let calls = build_symbol_call_graph(graph);
    let wrappers = symbol_wrappers(&calls);
    let families = active_wrapper_families(&calls, &wrappers);
    let mut candidates = symbol_intermediary_bypass_candidates(&calls, &wrappers, &families);
    candidates.truncate(MAXIMUM_SYMBOL_BYPASS_FINDINGS);
    candidates
        .into_iter()
        .map(SymbolIntermediaryBypassCandidate::into_finding)
        .collect()
}

pub(crate) fn symbol_bypass_file_paths(nodes: &[Node]) -> FxHashSet<String> {
    let mut paths = FxHashSet::default();
    for node in nodes {
        if node.kind != "file" {
            continue;
        }
        let file = normalized_unit_path(&node.path);
        if file.is_empty() || file.starts_with('@') || excluded_symbol_bypass_path(&file) {
            continue;
        }
        paths.insert(file);
    }
    paths
}

pub fn excluded_symbol_bypass_path(file: &str) -> bool {
    let normalized = normalized_unit_path(file).to_ascii_lowercase();
    let segments: Vec<&str> = normalized.split('/').collect();
    for pair in segments.windows(2) {
        if pair[0] == "addons" && pair[1] == "gut" {
            return true;
        }
    }
    for segment in &segments {
        // Runtime devtools/tooling remain eligible for symbol-level bypass analysis.
        if *segment == "devtools" || *segment == "tooling" {
            continue;
        }
        if non_production_segment(segment) {
            return true;
        }
    }
    normalized.contains("/snippets/docs/") || normalized.starts_with("snippets/docs/")
}

fn non_production_segment(segment: &str) -> bool {
    if matches!(
        segment,
        "test"
            | "tests"
            | "testing"
            | "testdata"
            | "fixtures"
            | "bench"
            | "benchmark"
            | "benchmarks"
            | "generated"
            | "vendor"
            | "examples"
            | "samples"
            | "tooling"
            | "devtools"
    ) {
        return true;
    }
    segment.ends_with(".tests")
        || segment.ends_with("-tests")
        || segment.starts_with("test-")
        || segment.starts_with("test_")
        || segment.contains(".test.")
        || segment.contains(".spec.")
        || segment.contains("_test.")
        || segment.ends_with("-testing")
        || segment.ends_with("-samples")
        || segment.ends_with("-examples")
        || segment.ends_with("-benchmarks")
}

pub(crate) fn is_callable_symbol(node: &Node) -> bool {
    matches!(
        node.kind.trim().to_ascii_lowercase().as_str(),
        "function" | "method" | "constructor" | "procedure" | "symbol"
    )
}

pub(crate) fn build_symbol_call_graph(graph: &Graph) -> SymbolCallGraph {
    let files = symbol_bypass_file_paths(&graph.sources);
    let mut result = SymbolCallGraph {
        nodes: FxHashMap::default(),
        outgoing: FxHashMap::default(),
        incoming: FxHashMap::default(),
    };
    for node in &graph.sources {
        if files.contains(&normalized_unit_path(&node.path)) && is_callable_symbol(node) {
            result.nodes.insert(node.node_id, node.clone());
        }
    }
    for (&source_id, relationships) in &graph.outgoing {
        if !result.nodes.contains_key(&source_id) {
            continue;
        }
        for relationship in relationships {
            if relationship.relation != "calls" || !is_callable_symbol(&relationship.node) {
                continue;
            }
            let target_path = normalized_unit_path(&relationship.node.path);
            if !files.contains(&target_path) {
                continue;
            }
            let target_id = relationship.node.node_id;
            result
                .nodes
                .entry(target_id)
                .or_insert_with(|| relationship.node.clone());
            result.outgoing.entry(source_id).or_default().insert(target_id);
            result.incoming.entry(target_id).or_default().insert(source_id);
        }
    }
    result
}

pub(crate) fn symbol_wrappers(graph: &SymbolCallGraph) -> Vec<SymbolWrapper> {
    let mut wrappers = Vec::new();
    for intermediary in graph.nodes.values() {
        let Some(targets) = graph.outgoing.get(&intermediary.node_id) else {
            continue;
        };
        if targets.len() != 1 {
            continue;
        }
        let target_id = *targets.iter().next().expect("checked len == 1");
        let target = &graph.nodes[&target_id];
        if target.kind.trim().eq_ignore_ascii_case("constructor")
            || normalized_unit_path(&target.path) == normalized_unit_path(&intermediary.path)
        {
            continue;
        }
        wrappers.push(SymbolWrapper {
            intermediary: intermediary.clone(),
            target: target.clone(),
        });
    }
    wrappers.sort_by(|left, right| {
        left.intermediary
            .path
            .cmp(&right.intermediary.path)
            .then_with(|| left.intermediary.name.cmp(&right.intermediary.name))
            .then_with(|| left.intermediary.node_id.cmp(&right.intermediary.node_id))
    });
    wrappers
}

fn active_wrapper_families(
    graph: &SymbolCallGraph,
    wrappers: &[SymbolWrapper],
) -> FxHashMap<String, SymbolWrapperFamilyMetrics> {
    let mut families: FxHashMap<String, SymbolWrapperFamilyMetrics> = FxHashMap::default();
    for wrapper in wrappers {
        let callers = same_file_callers(graph, &wrapper.intermediary);
        if callers.is_empty() {
            continue;
        }
        let key = wrapper_family_key(wrapper);
        let metrics = families.entry(key).or_default();
        metrics.active_wrappers += 1;
        let wrapper_target_file = normalized_unit_path(&wrapper.target.path);
        let mut seen_support = FxHashSet::default();
        for caller in callers {
            let Some(outgoing) = graph.outgoing.get(&caller.node_id) else {
                continue;
            };
            for &target_id in outgoing {
                let target = &graph.nodes[&target_id];
                if target_id == wrapper.intermediary.node_id
                    || normalized_unit_path(&target.path) == wrapper_target_file
                {
                    continue;
                }
                seen_support.insert(target_id);
            }
        }
        for target_id in seen_support {
            *metrics.support.entry(target_id).or_insert(0) += 1;
        }
    }
    families
}

fn same_file_callers<'a>(graph: &'a SymbolCallGraph, node: &Node) -> Vec<&'a Node> {
    let mut callers = Vec::new();
    let file = normalized_unit_path(&node.path);
    let Some(incoming) = graph.incoming.get(&node.node_id) else {
        return callers;
    };
    for &source_id in incoming {
        let source = &graph.nodes[&source_id];
        if normalized_unit_path(&source.path) == file {
            callers.push(source);
        }
    }
    callers
}

fn established_wrapper_support(
    graph: &SymbolCallGraph,
    caller: &Node,
    metrics: &SymbolWrapperFamilyMetrics,
) -> Option<Node> {
    let outgoing = graph.outgoing.get(&caller.node_id)?;
    let mut matches: Vec<&Node> = outgoing
        .iter()
        .filter(|target_id| {
            metrics
                .support
                .get(*target_id)
                .copied()
                .unwrap_or(0)
                >= MINIMUM_SYMBOL_WRAPPER_PEERS
        })
        .map(|target_id| &graph.nodes[target_id])
        .collect();
    if matches.is_empty() {
        return None;
    }
    matches.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.node_id.cmp(&right.node_id))
    });
    Some(matches[0].clone())
}

fn wrapper_family_key(wrapper: &SymbolWrapper) -> String {
    format!(
        "{}\x00{}",
        normalized_unit_path(&wrapper.intermediary.path),
        normalized_unit_path(&wrapper.target.path)
    )
}

fn symbol_intermediary_bypass_candidates(
    graph: &SymbolCallGraph,
    wrappers: &[SymbolWrapper],
    families: &FxHashMap<String, SymbolWrapperFamilyMetrics>,
) -> Vec<SymbolIntermediaryBypassCandidate> {
    let mut candidates = Vec::new();
    for wrapper in wrappers {
        if graph
            .incoming
            .get(&wrapper.intermediary.node_id)
            .is_some_and(|inc| !inc.is_empty())
        {
            continue;
        }
        let Some(family) = families.get(&wrapper_family_key(wrapper)) else {
            continue;
        };
        if family.active_wrappers < MINIMUM_SYMBOL_WRAPPER_PEERS {
            continue;
        }
        let source_file = normalized_unit_path(&wrapper.intermediary.path);
        let Some(target_callers) = graph.incoming.get(&wrapper.target.node_id) else {
            continue;
        };
        for &caller_id in target_callers {
            let caller = &graph.nodes[&caller_id];
            if caller.node_id == wrapper.intermediary.node_id
                || normalized_unit_path(&caller.path) != source_file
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
            if is_one_hop_external_wrapper(graph, caller)
                || calls_intermediary_sibling(graph, caller, &wrapper.intermediary)
            {
                continue;
            }
            let Some(shared_support) = established_wrapper_support(graph, caller, family) else {
                continue;
            };
            candidates.push(SymbolIntermediaryBypassCandidate {
                caller: caller.clone(),
                intermediary: wrapper.intermediary.clone(),
                target: wrapper.target.clone(),
                shared_support,
                peer_wrappers: family.active_wrappers,
            });
        }
    }
    candidates.sort_by(|left, right| {
        left.caller
            .path
            .cmp(&right.caller.path)
            .then_with(|| left.caller.name.cmp(&right.caller.name))
            .then_with(|| left.intermediary.name.cmp(&right.intermediary.name))
            .then_with(|| left.target.name.cmp(&right.target.name))
            .then_with(|| left.target.path.cmp(&right.target.path))
            .then_with(|| left.caller.node_id.cmp(&right.caller.node_id))
            .then_with(|| left.intermediary.node_id.cmp(&right.intermediary.node_id))
            .then_with(|| left.target.node_id.cmp(&right.target.node_id))
    });
    candidates
}

fn calls_intermediary_sibling(graph: &SymbolCallGraph, caller: &Node, intermediary: &Node) -> bool {
    let Some(targets) = graph.outgoing.get(&caller.node_id) else {
        return false;
    };
    let intermediary_file = normalized_unit_path(&intermediary.path);
    for &target_id in targets {
        let target = &graph.nodes[&target_id];
        if target.node_id == intermediary.node_id {
            continue;
        }
        if normalized_unit_path(&target.path) == intermediary_file
            && target.name == intermediary.name
        {
            return true;
        }
    }
    false
}

fn is_one_hop_external_wrapper(graph: &SymbolCallGraph, node: &Node) -> bool {
    let Some(targets) = graph.outgoing.get(&node.node_id) else {
        return false;
    };
    if targets.len() != 1 {
        return false;
    }
    let target_id = *targets.iter().next().expect("checked len == 1");
    normalized_unit_path(&graph.nodes[&target_id].path) != normalized_unit_path(&node.path)
}

impl SymbolIntermediaryBypassCandidate {
    fn into_finding(self) -> Finding {
        let severity = if self.peer_wrappers >= 5 {
            Severity::High
        } else {
            Severity::Warning
        };
        let caller = symbol_label(&self.caller);
        let intermediary = symbol_label(&self.intermediary);
        let target = symbol_label(&self.target);
        let support = symbol_label(&self.shared_support);
        let scope_key = format!(
            "{}\x00{}\x00{}",
            self.caller.identity, self.intermediary.identity, self.target.identity
        );
        Finding {
            id: finding_id(DETECTOR_SYMBOL_INTERMEDIARY_BYPASS, &scope_key),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: DETECTOR_SYMBOL_INTERMEDIARY_BYPASS.to_owned(),
            language: String::new(),
            category: String::new(),
            disposition: Disposition::Advisory,
            severity,
            scope: Scope {
                kind: DETECTOR_SYMBOL_INTERMEDIARY_BYPASS.to_owned(),
                id: String::new(),
                path: normalized_unit_path(&self.caller.path),
                name: self.caller.name,
            },
            location: None,
            summary: format!("{caller} bypasses an established local intermediary"),
            rationale: format!(
                "{caller} calls {target} directly while uncalled local wrapper {intermediary} still owns the same downstream call; {} peer wrapper paths preserve the boundary and share support step {support} with the caller.",
                self.peer_wrappers
            ),
            evidence: vec![
                Evidence {
                    kind: "direct-call".to_owned(),
                    message: format!("{caller} calls {target} directly"),
                },
                Evidence {
                    kind: "bypassed-intermediary".to_owned(),
                    message: format!("{intermediary} is an uncalled one-hop wrapper for {target}"),
                },
                Evidence {
                    kind: "peer-pattern".to_owned(),
                    message: format!(
                        "{} active wrapper paths target the same downstream file and share support step {support} with {caller}",
                        self.peer_wrappers
                    ),
                },
            ],
            required_outcome: "Remove the exceptional direct caller-to-target edge, or remove/refactor the abandoned intermediary so the file no longer contains an established wrapper layer around that target boundary.".to_owned(),
            recommended_action: format!(
                "Route {caller} through {intermediary} when that wrapper still owns the boundary; otherwise remove or redesign the obsolete intermediary explicitly."
            ),
            suggested_fix: None,
        }
    }
}

pub(crate) fn symbol_label(node: &Node) -> String {
    if !node.name.trim().is_empty() {
        return node.name.clone();
    }
    if !node.identity.trim().is_empty() {
        return node.identity.clone();
    }
    format!("symbol {}", node.node_id)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pitlord_core::Relationship;

    use super::*;

    fn source_fixture_path() -> &'static str {
        "services/game-server/internal/devtools/player_counters.go"
    }

    fn target_fixture_path() -> &'static str {
        "services/game-server/internal/game/control_counters.go"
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

    fn remove_symbol_call(graph: &mut Graph, source_id: u32, target_id: u32) {
        if let Some(rels) = graph.outgoing.get_mut(&source_id) {
            rels.retain(|rel| !(rel.relation == "calls" && rel.node.node_id == target_id));
        }
    }

    fn set_symbol_kind(graph: &mut Graph, node_id: u32, kind: &str) {
        for node in &mut graph.sources {
            if node.node_id == node_id {
                node.kind = kind.to_owned();
            }
        }
        for rels in graph.outgoing.values_mut() {
            for rel in rels {
                if rel.node.node_id == node_id {
                    rel.node.kind = kind.to_owned();
                }
            }
        }
    }

    fn symbol_bypass_fixture(bypass: bool, peers: usize) -> Graph {
        let mut graph = Graph::default();
        graph.sources.push(Node {
            node_id: 1,
            kind: "file".to_owned(),
            path: source_fixture_path().to_owned(),
            name: "player_counters.go".to_owned(),
            ..Default::default()
        });
        graph.sources.push(Node {
            node_id: 2,
            kind: "file".to_owned(),
            path: target_fixture_path().to_owned(),
            name: "control_counters.go".to_owned(),
            ..Default::default()
        });

        let handler = add_symbol_node(&mut graph, 10, "handleDebugAddScore", source_fixture_path());
        let intermediary =
            add_symbol_node(&mut graph, 12, "addDebugScoreForPlayer", source_fixture_path());
        let target = add_symbol_node(&mut graph, 20, "AddPlayerScore", target_fixture_path());
        let resolve = add_symbol_node(
            &mut graph,
            30,
            "resolveCommandTargetPlayerIDs",
            source_fixture_path(),
        );

        add_symbol_call(&mut graph, &intermediary, &target);
        add_symbol_call(&mut graph, &handler, &resolve);
        if bypass {
            add_symbol_call(&mut graph, &handler, &target);
        } else {
            add_symbol_call(&mut graph, &handler, &intermediary);
        }

        for index in 0..peers {
            let base = 40 + (index as u32) * 3;
            let h = add_symbol_node(&mut graph, base, &format!("handler{index}"), source_fixture_path());
            let w = add_symbol_node(
                &mut graph,
                base + 1,
                &format!("wrapper{index}"),
                source_fixture_path(),
            );
            let t = add_symbol_node(
                &mut graph,
                base + 2,
                &format!("Target{index}"),
                target_fixture_path(),
            );
            add_symbol_call(&mut graph, &h, &resolve);
            add_symbol_call(&mut graph, &h, &w);
            add_symbol_call(&mut graph, &w, &t);
        }
        graph
    }

    #[test]
    fn finds_abandoned_wrapper_inside_established_family() {
        let graph = symbol_bypass_fixture(true, 3);
        let findings = detect_symbol_intermediary_bypass(&graph, ".");
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.detector, DETECTOR_SYMBOL_INTERMEDIARY_BYPASS);
        assert_eq!(finding.scope.path, source_fixture_path());
        assert_eq!(finding.scope.name, "handleDebugAddScore");
        assert_eq!(finding.severity, Severity::Warning);
        assert_eq!(finding.evidence.len(), 3);
        assert!(!finding.required_outcome.is_empty());
        assert!(!finding.recommended_action.is_empty());
    }

    #[test]
    fn escalates_to_high_severity_with_five_peers() {
        let graph = symbol_bypass_fixture(true, 5);
        let findings = detect_symbol_intermediary_bypass(&graph, ".");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, Severity::High);
    }

    #[test]
    fn keeps_intact_wrapper_quiet() {
        let graph = symbol_bypass_fixture(false, 3);
        assert!(detect_symbol_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn requires_established_peer_pattern() {
        let graph = symbol_bypass_fixture(true, 2);
        assert!(detect_symbol_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn keeps_still_used_intermediary_quiet() {
        let mut graph = symbol_bypass_fixture(true, 3);
        let caller = add_symbol_node(&mut graph, 90, "otherCaller", source_fixture_path());
        add_symbol_call(
            &mut graph,
            &caller,
            &symbol_node(12, "addDebugScoreForPlayer", source_fixture_path()),
        );
        assert!(detect_symbol_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn requires_shared_peer_pipeline() {
        let mut graph = symbol_bypass_fixture(true, 3);
        for caller_id in [40u32, 43, 46] {
            remove_symbol_call(&mut graph, caller_id, 30);
        }
        assert!(detect_symbol_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn keeps_intermediary_overload_use_quiet() {
        let mut graph = symbol_bypass_fixture(true, 3);
        let sibling = Node {
            node_id: 91,
            identity: format!("{}::addDebugScoreForPlayer#overload", source_fixture_path()),
            kind: "function".to_owned(),
            path: source_fixture_path().to_owned(),
            name: "addDebugScoreForPlayer".to_owned(),
            ..Default::default()
        };
        graph.sources.push(sibling.clone());
        let target = symbol_node(20, "AddPlayerScore", target_fixture_path());
        let handler = symbol_node(10, "handleDebugAddScore", source_fixture_path());
        add_symbol_call(&mut graph, &sibling, &target);
        add_symbol_call(&mut graph, &handler, &sibling);
        assert!(detect_symbol_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn does_not_treat_construction_as_behavioral_bypass() {
        let mut graph = symbol_bypass_fixture(true, 3);
        set_symbol_kind(&mut graph, 20, "constructor");
        assert!(detect_symbol_intermediary_bypass(&graph, ".").is_empty());
    }

    #[test]
    fn includes_devtools_but_excludes_tests_and_addons_gut() {
        assert!(!excluded_symbol_bypass_path(source_fixture_path()));
        assert!(!excluded_symbol_bypass_path("internal/tooling/runner.go"));
        assert!(excluded_symbol_bypass_path(
            "services/game-server/internal/devtools/player_counters_test.go"
        ));
        assert!(excluded_symbol_bypass_path("client/addons/gut/test.gd"));
        assert!(excluded_symbol_bypass_path("snippets/docs/example.rs"));
    }

    #[test]
    fn analyzer_metadata_and_analyze_match_contract() {
        let analyzer = SymbolIntermediaryBypassAnalyzer;
        let meta = analyzer.metadata();
        assert_eq!(meta.id, DETECTOR_SYMBOL_INTERMEDIARY_BYPASS);
        assert_eq!(meta.category, "architecture");
        assert!(meta.requires_graph);
        assert!(!meta.requires_prepared_graph);
        assert!(meta.capabilities.is_empty());

        let graph = symbol_bypass_fixture(true, 3);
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
