use std::collections::VecDeque;

use pitlord_core::{
    Disposition, Evidence, Finding, Graph, PitlordError, Scope, Severity, finding_id,
};
use rustc_hash::FxHashSet;

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::{
    FileAdjGraph, FileId, PreparedScanGraph, RegionTable, normalized_unit_path, percentile,
};

pub const DETECTOR_IMPACT_BLAST_RADIUS: &str = "impact-blast-radius";

const MINIMUM_IMPACT_PEERS: usize = 8;
const MINIMUM_IMPACT_REACH: usize = 8;
const MINIMUM_IMPACT_FRACTION: f64 = 0.25;
const MINIMUM_IMPACT_PERCENTILE: f64 = 95.0;
const MINIMUM_IMPACT_AMPLIFICATION: f64 = 2.0;
const MINIMUM_IMPACT_REGIONS: usize = 3;
const MINIMUM_INDEPENDENT_IMPACT_BRANCHES: usize = 3;
const MINIMUM_UNIQUE_IMPACT_BRANCH_FRACTION: f64 = 0.05;
const MAXIMUM_DOMINANT_IMPACT_BRANCH_SHARE: f64 = 0.80;
const MAXIMUM_IMPACT_CANDIDATE_FRACTION: f64 = 0.125;
const MAXIMUM_IMPACT_FINDINGS: usize = 20;

const MINIMUM_DIRECT_IMPACT_INCOMING: usize = 6;
const MINIMUM_DIRECT_IMPACT_FRACTION: f64 = 0.03;
const MINIMUM_DIRECT_IMPACT_PERCENTILE: f64 = 95.0;
const MINIMUM_DIRECT_IMPACT_REGIONS: usize = 2;
const MINIMUM_DIRECT_IMPACT_EVIDENCE: usize = 2;
const MINIMUM_DIRECT_IMPACT_STRONG_FRACTION: f64 = 0.05;
const MINIMUM_DIRECT_IMPACT_EXCEPTIONAL_FRACTION: f64 = 0.20;
const MINIMUM_DIRECT_IMPACT_BROAD_REGIONS: usize = 10;
const MINIMUM_DIRECT_PERCENTILE_PEERS: usize = 32;

#[derive(Debug, Default)]
pub struct ImpactBlastRadiusAnalyzer;

impl Analyzer for ImpactBlastRadiusAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: DETECTOR_IMPACT_BLAST_RADIUS.to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: true,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        if let Some(prepared) = ctx.prepared {
            return Ok(detect_impact_blast_radius_with_prepared(
                ctx.graph,
                prepared,
                ctx.path_prefix,
            ));
        }
        let prepared = PreparedScanGraph::build(ctx.graph);
        Ok(detect_impact_blast_radius_with_prepared(
            ctx.graph,
            &prepared,
            ctx.path_prefix,
        ))
    }
}

pub fn detect_impact_blast_radius(graph: &Graph, scope_path: &str) -> Vec<Finding> {
    let prepared = PreparedScanGraph::build(graph);
    detect_impact_blast_radius_with_prepared(graph, &prepared, scope_path)
}

#[derive(Clone)]
struct BitSet(Vec<u64>);

impl BitSet {
    fn with_words(words: usize) -> Self {
        Self(vec![0u64; words])
    }

    fn add(&mut self, index: usize) -> bool {
        let word = index / 64;
        let mask = 1u64 << (index % 64);
        let before = self.0[word];
        self.0[word] |= mask;
        before != self.0[word]
    }

    fn clear(&mut self, index: usize) {
        let word = index / 64;
        let mask = 1u64 << (index % 64);
        self.0[word] &= !mask;
    }

    fn has(&self, index: usize) -> bool {
        (self.0[index / 64] & (1u64 << (index % 64))) != 0
    }

    fn union_except(&mut self, source: &BitSet, excluded: usize) -> bool {
        let mut changed = false;
        let excluded_word = excluded / 64;
        let excluded_mask = 1u64 << (excluded % 64);
        for (idx, dst_word) in self.0.iter_mut().enumerate() {
            let mut addition = source.0[idx];
            if idx == excluded_word {
                addition &= !excluded_mask;
            }
            let before = *dst_word;
            *dst_word |= addition;
            if before != *dst_word {
                changed = true;
            }
        }
        changed
    }

    fn count(&self) -> usize {
        self.0.iter().map(|w| w.count_ones() as usize).sum()
    }
}

#[derive(Clone, Copy, Default)]
struct DirectImpactProfile {
    incoming: usize,
    trigger: usize,
    fraction: f64,
    percentile: f64,
    regions: usize,
    meaningful_incoming: usize,
}

struct ImpactCandidate {
    file: FileId,
    direct: Option<DirectImpactProfile>,
    reach: usize,
    regions: usize,
    fraction: f64,
    percentile: f64,
    amplification: f64,
    independent_branches: usize,
    dominant_branch_share: f64,
}

fn is_direct_evidence_relation(relation: &str) -> bool {
    matches!(
        relation,
        "calls"
            | "implements"
            | "extends"
            | "uses-trait"
            | "overrides"
            | "reads"
            | "writes"
            | "includes"
            | "depends-on"
            | "converts-to"
    )
}

fn meaningful_incoming_counts(graph: &Graph, prepared: &PreparedScanGraph) -> Vec<usize> {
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
            if !is_direct_evidence_relation(&rel.relation) {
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
    adj.incoming.iter().map(Vec::len).collect()
}

pub fn detect_impact_blast_radius_with_prepared(
    graph: &Graph,
    prepared: &PreparedScanGraph,
    scope_path: &str,
) -> Vec<Finding> {
    let unit_count = prepared.file_count();
    if unit_count < MINIMUM_IMPACT_PEERS {
        return Vec::new();
    }

    let transitive = transitive_dependents(&prepared.dep_graph);
    let active_reach = active_impact_reach(&transitive);
    let transitive_ready = active_reach.len() >= MINIMUM_IMPACT_PEERS / 2;
    let incoming_degrees = active_incoming_degrees(&prepared.dep_graph);
    let meaningful_incoming = meaningful_incoming_counts(graph, prepared);
    let peer_count = unit_count - 1;

    let mut direct_candidates = Vec::new();
    let mut transitive_candidates = Vec::new();

    for idx in 0..unit_count {
        let fid = FileId(idx as u32);
        if let Some(direct) = direct_impact_exposure(
            fid,
            &prepared.dep_graph,
            peer_count,
            &incoming_degrees,
            &prepared.semantic_regions,
            meaningful_incoming[idx],
        ) {
            direct_candidates.push(ImpactCandidate {
                file: fid,
                direct: Some(direct),
                reach: transitive[idx].count(),
                regions: 0,
                fraction: 0.0,
                percentile: 0.0,
                amplification: 0.0,
                independent_branches: 0,
                dominant_branch_share: 0.0,
            });
            continue;
        }
        if transitive_ready
            && let Some(candidate) = transitive_impact_candidate(
                idx,
                unit_count,
                &prepared.dep_graph,
                &transitive,
                &active_reach,
                &prepared.semantic_regions,
            )
        {
            transitive_candidates.push(candidate);
        }
    }

    if (transitive_candidates.len() as f64) / (unit_count as f64)
        > MAXIMUM_IMPACT_CANDIDATE_FRACTION
    {
        transitive_candidates.clear();
    }

    let mut candidates = direct_candidates;
    candidates.extend(transitive_candidates);
    candidates.sort_by(|lhs, rhs| {
        let lhs_direct = lhs.direct.map_or(0, |d| d.incoming);
        let rhs_direct = rhs.direct.map_or(0, |d| d.incoming);
        rhs_direct
            .cmp(&lhs_direct)
            .then_with(|| rhs.reach.cmp(&lhs.reach))
            .then_with(|| lhs.file.cmp(&rhs.file))
    });
    candidates.truncate(MAXIMUM_IMPACT_FINDINGS);

    candidates
        .into_iter()
        .map(|candidate| candidate.into_finding(prepared, scope_path, unit_count))
        .collect()
}

fn active_incoming_degrees(adj: &FileAdjGraph) -> Vec<usize> {
    let mut values: Vec<usize> = adj
        .incoming
        .iter()
        .map(Vec::len)
        .filter(|&deg| deg > 0)
        .collect();
    values.sort_unstable();
    values
}

fn transitive_dependents(adj: &FileAdjGraph) -> Vec<BitSet> {
    let n = adj.len();
    let word_count = n.div_ceil(64);
    let mut reach: Vec<BitSet> = (0..n).map(|_| BitSet::with_words(word_count)).collect();
    let mut queue = VecDeque::with_capacity(n);
    let mut queued = vec![false; n];

    for target in 0..n {
        for &source in &adj.incoming[target] {
            reach[target].add(source.0 as usize);
        }
        if reach[target].count() > 0 {
            queue.push_back(target);
            queued[target] = true;
        }
    }

    while let Some(source) = queue.pop_front() {
        queued[source] = false;
        for &target_fid in &adj.outgoing[source] {
            let target = target_fid.0 as usize;
            let mut changed = reach[target].add(source);
            let source_reach = reach[source].clone();
            if reach[target].union_except(&source_reach, target) {
                changed = true;
            }
            if changed && !queued[target] {
                queue.push_back(target);
                queued[target] = true;
            }
        }
    }

    reach
}

fn active_impact_reach(transitive: &[BitSet]) -> Vec<usize> {
    let mut active: Vec<usize> = transitive
        .iter()
        .map(BitSet::count)
        .filter(|&reach| reach > 0)
        .collect();
    active.sort_unstable();
    active
}

fn direct_impact_exposure(
    fid: FileId,
    adj: &FileAdjGraph,
    peer_count: usize,
    incoming_degrees: &[usize],
    semantic: &RegionTable,
    meaningful_incoming: usize,
) -> Option<DirectImpactProfile> {
    let idx = fid.0 as usize;
    let incoming = adj.incoming[idx].len();
    let trigger = MINIMUM_DIRECT_IMPACT_INCOMING
        .max(((peer_count as f64) * MINIMUM_DIRECT_IMPACT_FRACTION).ceil() as usize);
    if incoming < trigger || incoming_degrees.is_empty() {
        return None;
    }
    let fraction = (incoming as f64) / (peer_count.max(1) as f64);
    let rank = percentile(incoming_degrees, incoming);
    let regions = incoming_cross_region_count(&adj.incoming[idx], fid, semantic);
    if peer_count >= MINIMUM_DIRECT_PERCENTILE_PEERS
        && rank < MINIMUM_DIRECT_IMPACT_PERCENTILE
        && fraction < MINIMUM_DIRECT_IMPACT_EXCEPTIONAL_FRACTION
        && regions < MINIMUM_DIRECT_IMPACT_BROAD_REGIONS
    {
        return None;
    }
    if regions < MINIMUM_DIRECT_IMPACT_REGIONS {
        return None;
    }
    if meaningful_incoming < MINIMUM_DIRECT_IMPACT_EVIDENCE {
        return None;
    }
    if fraction < MINIMUM_DIRECT_IMPACT_STRONG_FRACTION
        && regions < MINIMUM_DIRECT_IMPACT_BROAD_REGIONS
    {
        return None;
    }
    Some(DirectImpactProfile {
        incoming,
        trigger,
        fraction,
        percentile: rank,
        regions,
        meaningful_incoming,
    })
}

fn incoming_cross_region_count(
    incoming: &[FileId],
    owner: FileId,
    semantic: &RegionTable,
) -> usize {
    let owner_region = semantic.file_region[owner.0 as usize];
    let mut regions = FxHashSet::default();
    for &peer in incoming {
        let region = semantic.file_region[peer.0 as usize];
        if region != owner_region {
            regions.insert(region);
        }
    }
    regions.len()
}

fn transitive_impact_candidate(
    idx: usize,
    unit_count: usize,
    adj: &FileAdjGraph,
    transitive: &[BitSet],
    active_reach: &[usize],
    semantic: &RegionTable,
) -> Option<ImpactCandidate> {
    let reach = transitive[idx].count();
    let fraction = (reach as f64) / ((unit_count - 1).max(1) as f64);
    let amplification = (reach as f64) / (adj.incoming[idx].len().max(1) as f64);
    let rank = percentile(active_reach, reach);
    let regions = impacted_region_count(&transitive[idx], unit_count, semantic);
    if reach < MINIMUM_IMPACT_REACH
        || fraction < MINIMUM_IMPACT_FRACTION
        || rank < MINIMUM_IMPACT_PERCENTILE
        || amplification < MINIMUM_IMPACT_AMPLIFICATION
        || regions < MINIMUM_IMPACT_REGIONS
    {
        return None;
    }
    let (branches, dominant) = independent_impact_branches(idx, unit_count, adj, transitive);
    if branches < MINIMUM_INDEPENDENT_IMPACT_BRANCHES
        || dominant > MAXIMUM_DOMINANT_IMPACT_BRANCH_SHARE
    {
        return None;
    }
    Some(ImpactCandidate {
        file: FileId(idx as u32),
        direct: None,
        reach,
        regions,
        fraction,
        percentile: rank,
        amplification,
        independent_branches: branches,
        dominant_branch_share: dominant,
    })
}

fn impacted_region_count(dependents: &BitSet, unit_count: usize, semantic: &RegionTable) -> usize {
    let mut regions = FxHashSet::default();
    for idx in 0..unit_count {
        if dependents.has(idx) {
            regions.insert(semantic.file_region[idx]);
        }
    }
    regions.len()
}

fn independent_impact_branches(
    candidate: usize,
    unit_count: usize,
    adj: &FileAdjGraph,
    transitive: &[BitSet],
) -> (usize, f64) {
    let incoming = &adj.incoming[candidate];
    if incoming.is_empty() {
        return (0, 1.0);
    }
    let mut branches = Vec::with_capacity(incoming.len());
    let mut membership = vec![0usize; unit_count];
    let mut largest = 0usize;

    for &source_fid in incoming {
        let source = source_fid.0 as usize;
        let mut branch = transitive[source].clone();
        branch.add(source);
        branch.clear(candidate);
        let size = branch.count();
        if size > largest {
            largest = size;
        }
        for (idx, count) in membership.iter_mut().enumerate() {
            if branch.has(idx) {
                *count += 1;
            }
        }
        branches.push(branch);
    }

    let reach = 1usize.max(transitive[candidate].count());
    let threshold =
        2usize.max(((reach as f64) * MINIMUM_UNIQUE_IMPACT_BRANCH_FRACTION).ceil() as usize);
    let mut independent = 0usize;
    for branch in &branches {
        let unique = (0..unit_count)
            .filter(|&idx| branch.has(idx) && membership[idx] == 1)
            .count();
        if unique >= threshold {
            independent += 1;
        }
    }

    (independent, (largest as f64) / (reach as f64))
}

impl ImpactCandidate {
    fn into_finding(
        self,
        prepared: &PreparedScanGraph,
        scope_path: &str,
        unit_count: usize,
    ) -> Finding {
        let path = &prepared.files[self.file.0 as usize];
        if let Some(profile) = self.direct {
            let severity = if profile.fraction >= 0.25
                && profile.regions >= 6
                && profile.meaningful_incoming >= 16
            {
                Severity::High
            } else {
                Severity::Warning
            };
            return Finding {
                id: finding_id(DETECTOR_IMPACT_BLAST_RADIUS, path),
                rule_id: String::new(),
                analyzer: String::new(),
                detector: DETECTOR_IMPACT_BLAST_RADIUS.to_owned(),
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
                summary: "File has unusually broad direct change exposure".to_owned(),
                rationale: "An unusually large and architecturally broad set of production files depends directly on this file, so even a cohesive or intentionally shared contract has a large immediate change surface.".to_owned(),
                evidence: vec![
                    Evidence {
                        kind: "direct-fan-in".to_owned(),
                        message: format!(
                            "{} direct production-file dependents ({:.0}% of {} peers); trigger is {}",
                            profile.incoming,
                            profile.fraction * 100.0,
                            unit_count - 1,
                            profile.trigger
                        ),
                    },
                    Evidence {
                        kind: "incoming-percentile".to_owned(),
                        message: format!(
                            "direct fan-in ranks at the {:.1}th percentile among active production peers",
                            profile.percentile
                        ),
                    },
                    Evidence {
                        kind: "source-regions".to_owned(),
                        message: format!("direct dependents span {} architectural regions", profile.regions),
                    },
                    Evidence {
                        kind: "direct-evidence".to_owned(),
                        message: format!(
                            "{} direct dependents are supported by behavioral, inheritance, include, or explicit dependency relations",
                            profile.meaningful_incoming
                        ),
                    },
                    Evidence {
                        kind: "scope".to_owned(),
                        message: format!("peer comparison is within scan scope {scope_path}"),
                    },
                ],
                required_outcome: "Keep changes to this shared surface intentionally compatible, or reduce its direct dependent breadth if the exposure is accidental.".to_owned(),
                recommended_action: "Treat this file as a high-impact contract: preserve compatibility deliberately, isolate volatile implementation behind stable boundaries, and split the surface only when its broad dependency role is accidental.".to_owned(),
                suggested_fix: None,
            };
        }

        let direct_incoming = prepared.dep_graph.incoming[self.file.0 as usize].len();
        let severity = if self.fraction >= 0.5
            && self.amplification >= 4.0
            && self.regions >= 6
            && self.independent_branches >= 4
        {
            Severity::High
        } else {
            Severity::Warning
        };
        Finding {
            id: finding_id(DETECTOR_IMPACT_BLAST_RADIUS, path),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: DETECTOR_IMPACT_BLAST_RADIUS.to_owned(),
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
            summary: "File has an unusually broad independent transitive change blast radius"
                .to_owned(),
            rationale: "Several independently expanding dependent branches amplify changes through a large and architecturally broad portion of the repository, rather than inheriting one gateway's downstream closure.".to_owned(),
            evidence: vec![
                Evidence {
                    kind: "transitive-dependents".to_owned(),
                    message: format!(
                        "{} transitive production-file dependents ({:.0}% of {} peers)",
                        self.reach,
                        self.fraction * 100.0,
                        unit_count - 1
                    ),
                },
                Evidence {
                    kind: "direct-fan-in".to_owned(),
                    message: format!(
                        "{direct_incoming} direct dependents; transitive amplification is {:.1}x",
                        self.amplification
                    ),
                },
                Evidence {
                    kind: "impact-branches".to_owned(),
                    message: format!(
                        "{} substantial independent first-hop branches; largest branch contributes {:.0}% of transitive reach",
                        self.independent_branches,
                        self.dominant_branch_share * 100.0
                    ),
                },
                Evidence {
                    kind: "impact-regions".to_owned(),
                    message: format!("transitive dependents span {} architectural regions", self.regions),
                },
                Evidence {
                    kind: "impact-rank".to_owned(),
                    message: format!(
                        "{:.1}th percentile of active transitive impact across {scope_path}",
                        self.percentile
                    ),
                },
            ],
            required_outcome: format!(
                "Reduce transitive reach below {:.0}% of production peers, reduce substantial independent dependent branches below {MINIMUM_INDEPENDENT_IMPACT_BRANCHES}, or concentrate at least {:.0}% of downstream reach behind one stable boundary.",
                MINIMUM_IMPACT_FRACTION * 100.0,
                MAXIMUM_DOMINANT_IMPACT_BRANCH_SHARE * 100.0
            ),
            recommended_action: "Introduce stable subsystem boundaries or redirect dependent branches so one implementation change cannot propagate independently through several large downstream regions.".to_owned(),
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

    fn add_impact_chain(graph: &mut Graph, root: u32, start: u32, end: u32) {
        let mut parent = root;
        for node in start..=end {
            add_dependency(graph, node, parent, "depends-on");
            parent = node;
        }
    }

    fn balanced_impact_branch_graph() -> Graph {
        let mut graph = dependency_test_graph(64);
        add_calibration_namespace_regions(&mut graph, 8);
        add_dependency(&mut graph, 2, 1, "depends-on");
        add_dependency(&mut graph, 3, 1, "depends-on");
        add_dependency(&mut graph, 4, 1, "depends-on");
        add_impact_chain(&mut graph, 2, 5, 23);
        add_impact_chain(&mut graph, 3, 24, 43);
        add_impact_chain(&mut graph, 4, 44, 64);
        graph
    }

    fn single_gateway_impact_graph() -> Graph {
        let mut graph = dependency_test_graph(64);
        add_calibration_namespace_regions(&mut graph, 8);
        add_dependency(&mut graph, 2, 1, "depends-on");
        add_dependency(&mut graph, 3, 2, "depends-on");
        add_dependency(&mut graph, 4, 2, "depends-on");
        add_dependency(&mut graph, 5, 2, "depends-on");
        add_impact_chain(&mut graph, 3, 6, 24);
        add_impact_chain(&mut graph, 4, 25, 44);
        add_impact_chain(&mut graph, 5, 45, 64);
        graph
    }

    fn dominant_impact_branch_graph() -> Graph {
        let mut graph = dependency_test_graph(64);
        add_calibration_namespace_regions(&mut graph, 8);
        add_dependency(&mut graph, 2, 1, "depends-on");
        add_dependency(&mut graph, 3, 1, "depends-on");
        add_dependency(&mut graph, 4, 1, "depends-on");
        add_impact_chain(&mut graph, 2, 5, 55);
        add_impact_chain(&mut graph, 3, 56, 59);
        add_impact_chain(&mut graph, 4, 60, 64);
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
    fn finds_independent_transitive_amplification() {
        let findings = detect_impact_blast_radius(&balanced_impact_branch_graph(), ".");
        assert!(!findings.is_empty());
        assert!(findings.iter().any(|f| {
            f.detector == DETECTOR_IMPACT_BLAST_RADIUS
                && f.disposition == Disposition::Advisory
                && f.scope.path == file_path(1)
                && f.evidence[0].kind == "transitive-dependents"
        }));
    }

    #[test]
    fn does_not_transfer_gateway_impact_to_foundation() {
        let findings = detect_impact_blast_radius(&single_gateway_impact_graph(), ".");
        assert!(!findings.iter().any(|f| f.scope.path == file_path(1)));
        assert!(findings.iter().any(|f| f.scope.path == file_path(2)));
    }

    #[test]
    fn keeps_dominant_branch_amplification_quiet() {
        assert!(detect_impact_blast_radius(&dominant_impact_branch_graph(), ".").is_empty());
    }

    #[test]
    fn finds_broad_direct_exposure_and_rejects_metadata_or_single_region() {
        let mut direct = dependency_test_graph(64);
        add_calibration_namespace_regions(&mut direct, 8);
        for source in 2..=40 {
            add_dependency(&mut direct, source, 1, "calls");
        }
        let findings = detect_impact_blast_radius(&direct, ".");
        assert!(
            findings
                .iter()
                .any(|f| { f.scope.path == file_path(1) && f.evidence[0].kind == "direct-fan-in" })
        );

        let mut refs_only = dependency_test_graph(64);
        add_calibration_namespace_regions(&mut refs_only, 8);
        for source in 2..=40 {
            add_dependency(&mut refs_only, source, 1, "references");
        }
        assert!(detect_impact_blast_radius(&refs_only, ".").is_empty());

        let mut single_region = dependency_test_graph(64);
        for source in 2..=40 {
            add_dependency(&mut single_region, source, 1, "calls");
        }
        assert!(detect_impact_blast_radius(&single_region, ".").is_empty());
    }

    #[test]
    fn keeps_healthy_and_family_wide_topologies_quiet() {
        for mut graph in [
            layered_calibration_graph(),
            modular_calibration_graph(),
            entangled_calibration_graph(),
            hub_heavy_calibration_graph(),
            dense_subsystem_calibration_graph(),
        ] {
            add_calibration_namespace_regions(&mut graph, 8);
            assert!(detect_impact_blast_radius(&graph, ".").is_empty());
        }
    }
}
