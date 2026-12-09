use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use pitlord_core::Graph;

use crate::evidence::diagnostic_from_evidence;
use crate::match_rules::{matches_kind, matching_areas};
use crate::model::{Area, Diagnostic, Evidence, Rule};

#[derive(Clone, Debug)]
pub(crate) struct AreaEdge {
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) evidence: Evidence,
}

pub fn evaluate_area_cycle_rule(
    rule: &Rule,
    areas: &BTreeMap<String, Area>,
    graph: &Graph,
) -> Option<Diagnostic> {
    let mut selected = BTreeMap::new();
    for area_id in &rule.areas {
        if let Some(area) = areas.get(area_id) {
            selected.insert(area_id.clone(), area.clone());
        }
    }
    let relations: HashSet<&str> = rule.relations.iter().map(String::as_str).collect();
    let edges = collect_area_edges(rule, &selected, &relations, graph);
    let components = cyclic_area_components(&rule.areas, &edges);
    if components.is_empty() {
        return None;
    }

    let mut evidence = Vec::new();
    for component in components {
        let members: HashSet<&str> = component.iter().map(String::as_str).collect();
        for edge in &edges {
            if !members.contains(edge.from.as_str()) || !members.contains(edge.to.as_str()) {
                continue;
            }
            let mut current = edge.evidence.clone();
            current.areas = component.clone();
            evidence.push(current);
        }
    }

    diagnostic_from_evidence(rule, evidence)
}

fn collect_area_edges(
    rule: &Rule,
    areas: &BTreeMap<String, Area>,
    relations: &HashSet<&str>,
    graph: &Graph,
) -> Vec<AreaEdge> {
    let mut best: BTreeMap<(String, String), (AreaEdge, String)> = BTreeMap::new();

    for source in &graph.sources {
        if !matches_kind(&source.kind, &rule.source_kinds) {
            continue;
        }
        let source_areas = matching_areas(source, areas);
        if source_areas.is_empty() {
            continue;
        }
        let Some(outgoing) = graph.outgoing.get(&source.node_id) else {
            continue;
        };
        for relationship in outgoing {
            if !relations.contains(relationship.relation.as_str()) {
                continue;
            }
            if !matches_kind(&relationship.node.kind, &rule.target_kinds) {
                continue;
            }
            let target_areas = matching_areas(&relationship.node, areas);
            for source_area in &source_areas {
                for target_area in &target_areas {
                    if source_area == target_area {
                        continue;
                    }
                    let candidate = AreaEdge {
                        from: source_area.clone(),
                        to: target_area.clone(),
                        evidence: Evidence {
                            issue: "area_cycle".to_owned(),
                            source: source.clone(),
                            relation: relationship.relation.clone(),
                            target: Some(relationship.node.clone()),
                            source_area: source_area.clone(),
                            target_area: target_area.clone(),
                            ..Evidence::default()
                        },
                    };
                    let sort_key = area_evidence_sort_key(&candidate.evidence);
                    let edge_key = (source_area.clone(), target_area.clone());
                    match best.get(&edge_key) {
                        Some((_, existing_key)) if *existing_key <= sort_key => {}
                        _ => {
                            best.insert(edge_key, (candidate, sort_key));
                        }
                    }
                }
            }
        }
    }

    best.into_values().map(|(edge, _)| edge).collect()
}

/// Preserves Go `strconv.Itoa` decimal-string ordering for line and column in tie-breaking.
pub(crate) fn area_evidence_sort_key(evidence: &Evidence) -> String {
    let (line, column) = evidence
        .source
        .span
        .as_ref()
        .map_or((0, 0), |s| (s.start_line, s.start_column));
    let (target_path, target_name) = evidence
        .target
        .as_ref()
        .map_or(("", ""), |t| (t.path.as_str(), t.name.as_str()));
    format!(
        "{}\x00{}\x00{}\x00{}\x00{}\x00{}\x00{}",
        evidence.source.path,
        line,
        column,
        evidence.source.name,
        evidence.relation,
        target_path,
        target_name
    )
}

pub(crate) fn cyclic_area_components(area_ids: &[String], edges: &[AreaEdge]) -> Vec<Vec<String>> {
    let mut adjacency: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for area_id in area_ids {
        adjacency.entry(area_id.clone()).or_default();
    }
    for edge in edges {
        adjacency
            .entry(edge.from.clone())
            .or_default()
            .insert(edge.to.clone());
    }

    let mut state = TarjanState {
        adjacency: adjacency
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect(),
        index: 0,
        indices: HashMap::with_capacity(area_ids.len()),
        lowlinks: HashMap::with_capacity(area_ids.len()),
        on_stack: HashSet::with_capacity(area_ids.len()),
        stack: Vec::with_capacity(area_ids.len()),
        components: Vec::new(),
    };

    let mut sorted_areas = area_ids.to_vec();
    sorted_areas.sort();
    for area_id in &sorted_areas {
        if !state.indices.contains_key(area_id) {
            state.visit(area_id);
        }
    }

    state
        .components
        .sort_by_cached_key(|component| component.join("\x00"));
    state.components
}

struct TarjanState {
    adjacency: BTreeMap<String, Vec<String>>,
    index: usize,
    indices: HashMap<String, usize>,
    lowlinks: HashMap<String, usize>,
    on_stack: HashSet<String>,
    stack: Vec<String>,
    components: Vec<Vec<String>>,
}

impl TarjanState {
    fn visit(&mut self, area_id: &str) {
        let current_index = self.index;
        self.index += 1;
        self.indices.insert(area_id.to_owned(), current_index);
        self.lowlinks.insert(area_id.to_owned(), current_index);
        self.stack.push(area_id.to_owned());
        self.on_stack.insert(area_id.to_owned());

        let neighbors = self.adjacency.get(area_id).cloned().unwrap_or_default();
        for neighbor in neighbors {
            if let Some(&neighbor_index) = self.indices.get(&neighbor) {
                if self.on_stack.contains(&neighbor) && neighbor_index < self.lowlinks[area_id] {
                    self.lowlinks.insert(area_id.to_owned(), neighbor_index);
                }
            } else {
                self.visit(&neighbor);
                let neighbor_low = self.lowlinks[&neighbor];
                if neighbor_low < self.lowlinks[area_id] {
                    self.lowlinks.insert(area_id.to_owned(), neighbor_low);
                }
            }
        }

        if self.lowlinks[area_id] != self.indices[area_id] {
            return;
        }

        let mut component = Vec::new();
        while let Some(member) = self.stack.pop() {
            self.on_stack.remove(&member);
            let done = member == area_id;
            component.push(member);
            if done {
                break;
            }
        }
        if component.len() > 1 {
            component.sort();
            self.components.push(component);
        }
    }
}
