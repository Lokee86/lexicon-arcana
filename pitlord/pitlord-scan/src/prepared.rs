use std::collections::BTreeMap;

use pitlord_core::path::posix_dir;
use pitlord_core::{Graph, Node};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::source_role::{
    SourceRole, classify_source_role, is_compatibility_path, is_conventional_composition_seam,
};

pub const DEPENDENCY_RELATIONS: &[&str] = &[
    "references",
    "imports",
    "calls",
    "implements",
    "extends",
    "uses-trait",
    "overrides",
    "reads",
    "writes",
    "annotates",
    "includes",
    "depends-on",
    "converts-to",
];

pub const DEPENDENCY_KNOT_RELATIONS: &[&str] = &[
    "imports",
    "implements",
    "extends",
    "uses-trait",
    "overrides",
    "includes",
    "depends-on",
    "converts-to",
];

pub const DEPENDENCY_DEPTH_RELATIONS: &[&str] = &[
    "calls",
    "implements",
    "extends",
    "uses-trait",
    "overrides",
    "includes",
    "depends-on",
    "converts-to",
];

pub const BEHAVIORAL_RELATIONS: &[&str] = &["calls", "reads", "writes"];

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct FileId(pub u32);

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct RegionId(pub u32);

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct SourceRoleFlags(u8);

impl SourceRoleFlags {
    pub const PRODUCTION: u8 = 1 << 0;
    pub const COMPAT: u8 = 1 << 1;
    pub const COMPOSITION_SEAM: u8 = 1 << 2;

    pub fn new(bits: u8) -> Self {
        Self(bits)
    }

    pub fn is_production(self) -> bool {
        self.0 & Self::PRODUCTION != 0
    }

    pub fn is_compat(self) -> bool {
        self.0 & Self::COMPAT != 0
    }

    pub fn is_composition_seam(self) -> bool {
        self.0 & Self::COMPOSITION_SEAM != 0
    }
}

/// Dense directed graph over production files (`FileId(i)` order == path ASC order).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileAdjGraph {
    pub outgoing: Vec<Vec<FileId>>,
    pub incoming: Vec<Vec<FileId>>,
}

impl FileAdjGraph {
    pub fn with_len(len: usize) -> Self {
        Self {
            outgoing: vec![Vec::new(); len],
            incoming: vec![Vec::new(); len],
        }
    }

    pub fn len(&self) -> usize {
        self.outgoing.len()
    }

    pub fn is_empty(&self) -> bool {
        self.outgoing.is_empty()
    }

    pub fn add_edge(&mut self, from: FileId, to: FileId) {
        if from == to {
            return;
        }
        self.outgoing[from.0 as usize].push(to);
        self.incoming[to.0 as usize].push(from);
    }

    pub fn finalize(&mut self) {
        for adj in &mut self.outgoing {
            adj.sort_unstable();
            adj.dedup();
        }
        for adj in &mut self.incoming {
            adj.sort_unstable();
            adj.dedup();
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RegionTable {
    pub ids: Vec<String>,
    pub labels: Vec<String>,
    pub file_region: Vec<RegionId>,
}

impl RegionTable {
    pub fn distinct_count(&self) -> usize {
        if self.file_region.is_empty() {
            return 0;
        }
        let mut seen = vec![false; self.ids.len()];
        let mut count = 0usize;
        for &rid in &self.file_region {
            let idx = rid.0 as usize;
            if !seen[idx] {
                seen[idx] = true;
                count += 1;
            }
        }
        count
    }

    pub fn id_of(&self, file: FileId) -> &str {
        &self.ids[self.file_region[file.0 as usize].0 as usize]
    }

    pub fn label_of(&self, file: FileId) -> &str {
        &self.labels[self.file_region[file.0 as usize].0 as usize]
    }
}

/// Precomputed dense scan index built once per `ScanEngine::run` and shared
/// across all architecture detectors.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PreparedScanGraph {
    pub files: Vec<String>,
    pub file_by_path: FxHashMap<String, FileId>,
    pub dir_regions: RegionTable,
    pub semantic_regions: RegionTable,
    pub roles: Vec<SourceRoleFlags>,
    pub dep_graph: FileAdjGraph,
    pub knot_graph: FileAdjGraph,
    pub depth_graph: FileAdjGraph,
    pub behavioral_graph: FileAdjGraph,
    pub knot_sccs: Vec<Vec<FileId>>,
    pub depth_cyclic_mask: Vec<bool>,
}

impl PreparedScanGraph {
    pub fn build(graph: &Graph) -> Self {
        let mut files: Vec<String> = Vec::new();
        let mut seen_files: FxHashSet<String> = FxHashSet::default();
        for node in &graph.sources {
            if node.kind != "file" {
                continue;
            }
            let path = normalized_unit_path(&node.path);
            if path.is_empty()
                || path.starts_with('@')
                || classify_source_role(&path) != SourceRole::Production
            {
                continue;
            }
            if seen_files.insert(path.clone()) {
                files.push(path);
            }
        }
        files.sort_unstable();

        let n = files.len();
        let mut file_by_path = FxHashMap::with_capacity_and_hasher(n, Default::default());
        let mut roles = Vec::with_capacity(n);
        for (idx, path) in files.iter().enumerate() {
            file_by_path.insert(path.clone(), FileId(idx as u32));
            let mut bits = SourceRoleFlags::PRODUCTION;
            if is_compatibility_path(path) {
                bits |= SourceRoleFlags::COMPAT;
            }
            if is_conventional_composition_seam(path) {
                bits |= SourceRoleFlags::COMPOSITION_SEAM;
            }
            roles.push(SourceRoleFlags::new(bits));
        }

        let dir_regions = build_dir_regions(&files);
        let semantic_regions = build_semantic_regions(graph, &files, &file_by_path);

        let mut dep_graph = FileAdjGraph::with_len(n);
        let mut knot_graph = FileAdjGraph::with_len(n);
        let mut depth_graph = FileAdjGraph::with_len(n);
        let mut behavioral_graph = FileAdjGraph::with_len(n);

        for source in &graph.sources {
            let source_path = normalized_unit_path(&source.path);
            let Some(&src_id) = file_by_path.get(&source_path) else {
                continue;
            };
            let Some(rels) = graph.outgoing.get(&source.node_id) else {
                continue;
            };
            for rel in rels {
                let mask = relation_family_mask(&rel.relation);
                if mask == 0 {
                    continue;
                }
                let target_path = normalized_unit_path(&rel.node.path);
                let Some(&dst_id) = file_by_path.get(&target_path) else {
                    continue;
                };
                if dst_id == src_id {
                    continue;
                }
                if mask & REL_DEP != 0 {
                    dep_graph.add_edge(src_id, dst_id);
                }
                if mask & REL_KNOT != 0 {
                    knot_graph.add_edge(src_id, dst_id);
                }
                if mask & REL_DEPTH != 0 {
                    depth_graph.add_edge(src_id, dst_id);
                }
                if mask & REL_BEHAV != 0 {
                    behavioral_graph.add_edge(src_id, dst_id);
                }
            }
        }

        dep_graph.finalize();
        knot_graph.finalize();
        depth_graph.finalize();
        behavioral_graph.finalize();

        let knot_sccs = strongly_connected_components(&knot_graph);
        let depth_sccs = strongly_connected_components(&depth_graph);
        let mut depth_cyclic_mask = vec![false; n];
        for component in &depth_sccs {
            if component.len() >= 2 {
                for &fid in component {
                    depth_cyclic_mask[fid.0 as usize] = true;
                }
            }
        }

        Self {
            files,
            file_by_path,
            dir_regions,
            semantic_regions,
            roles,
            dep_graph,
            knot_graph,
            depth_graph,
            behavioral_graph,
            knot_sccs,
            depth_cyclic_mask,
        }
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }
}

const REL_DEP: u8 = 1 << 0;
const REL_KNOT: u8 = 1 << 1;
const REL_DEPTH: u8 = 1 << 2;
const REL_BEHAV: u8 = 1 << 3;

fn relation_family_mask(relation: &str) -> u8 {
    match relation {
        "references" | "annotates" => REL_DEP,
        "imports" => REL_DEP | REL_KNOT,
        "calls" => REL_DEP | REL_DEPTH | REL_BEHAV,
        "reads" | "writes" => REL_DEP | REL_BEHAV,
        "implements" | "extends" | "uses-trait" | "overrides" | "includes" | "depends-on"
        | "converts-to" => REL_DEP | REL_KNOT | REL_DEPTH,
        _ => 0,
    }
}

fn build_dir_regions(files: &[String]) -> RegionTable {
    let mut table = RegionTable {
        ids: Vec::new(),
        labels: Vec::new(),
        file_region: Vec::with_capacity(files.len()),
    };
    let mut interner: FxHashMap<String, RegionId> = FxHashMap::default();
    for file in files {
        let dir = posix_dir(file);
        let rid = if let Some(&existing) = interner.get(dir) {
            existing
        } else {
            let rid = RegionId(table.ids.len() as u32);
            table.ids.push(format!("directory:{dir}"));
            table.labels.push(dir.to_owned());
            interner.insert(dir.to_owned(), rid);
            rid
        };
        table.file_region.push(rid);
    }
    table
}

fn build_semantic_regions(
    graph: &Graph,
    files: &[String],
    file_by_path: &FxHashMap<String, FileId>,
) -> RegionTable {
    let mut assigned: Vec<Option<RegionId>> = vec![None; files.len()];
    let mut ids: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut id_to_region: FxHashMap<String, RegionId> = FxHashMap::default();

    let mut containers: Vec<&Node> = graph
        .sources
        .iter()
        .filter(|n| n.kind == "namespace" || n.kind == "module")
        .collect();
    containers.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.key.cmp(&b.key)));

    for &(kind, require_multi_file) in &[("namespace", false), ("module", true)] {
        for container in &containers {
            if container.kind != kind {
                continue;
            }
            let members = container_production_files(graph, container, file_by_path);
            if require_multi_file && members.len() < 2 {
                continue;
            }
            let region_id_str = format!("{kind}:{}", container.key);
            let label = semantic_region_label(container, &members, files);
            for fid in members {
                if assigned[fid.0 as usize].is_some() {
                    continue;
                }
                let rid = intern_region(
                    &mut ids,
                    &mut labels,
                    &mut id_to_region,
                    &region_id_str,
                    &label,
                );
                assigned[fid.0 as usize] = Some(rid);
            }
        }
    }

    let mut file_region = Vec::with_capacity(files.len());
    for (idx, slot) in assigned.into_iter().enumerate() {
        let rid = match slot {
            Some(existing) => existing,
            None => {
                let dir = posix_dir(&files[idx]);
                let region_id_str = format!("directory:{dir}");
                intern_region(&mut ids, &mut labels, &mut id_to_region, &region_id_str, dir)
            }
        };
        file_region.push(rid);
    }

    RegionTable {
        ids,
        labels,
        file_region,
    }
}

fn intern_region(
    ids: &mut Vec<String>,
    labels: &mut Vec<String>,
    id_to_region: &mut FxHashMap<String, RegionId>,
    id: &str,
    label: &str,
) -> RegionId {
    if let Some(&existing) = id_to_region.get(id) {
        return existing;
    }
    let rid = RegionId(ids.len() as u32);
    ids.push(id.to_owned());
    labels.push(label.to_owned());
    id_to_region.insert(id.to_owned(), rid);
    rid
}

fn container_production_files(
    graph: &Graph,
    container: &Node,
    file_by_path: &FxHashMap<String, FileId>,
) -> Vec<FileId> {
    let Some(rels) = graph.outgoing.get(&container.node_id) else {
        return Vec::new();
    };
    let mut members: Vec<FileId> = Vec::new();
    for rel in rels {
        if rel.relation != "contains" && rel.relation != "defines" {
            continue;
        }
        let member_path = normalized_unit_path(&rel.node.path);
        if let Some(&fid) = file_by_path.get(&member_path) {
            members.push(fid);
            continue;
        }
        if let Some(span) = &rel.node.span {
            let span_path = normalized_unit_path(&span.path);
            if let Some(&fid) = file_by_path.get(&span_path) {
                members.push(fid);
            }
        }
    }
    members.sort_unstable();
    members.dedup();
    members
}

fn semantic_region_label(container: &Node, members: &[FileId], files: &[String]) -> String {
    if container.kind == "namespace" && !container.name.is_empty() {
        return format!("namespace {}", container.name);
    }
    if container.kind == "module" && !container.path.is_empty() {
        return format!("module {}", normalized_unit_path(&container.path));
    }
    if let Some(&first) = members.first() {
        return posix_dir(&files[first.0 as usize]).to_owned();
    }
    format!("{} {}", container.kind, container.key)
}

/// Iterative Kosaraju SCCs matching Go `stronglyConnectedDependencyComponents`
/// tie-breaking and component ordering.
pub fn strongly_connected_components(adj: &FileAdjGraph) -> Vec<Vec<FileId>> {
    let n = adj.len();
    if n == 0 {
        return Vec::new();
    }

    let mut visited = vec![false; n];
    let mut order = Vec::with_capacity(n);
    let mut stack: Vec<(u32, usize)> = Vec::new();

    for start in 0..n {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        stack.push((start as u32, 0));
        while let Some(top) = stack.last_mut() {
            let node = top.0 as usize;
            let neighbors = &adj.outgoing[node];
            if top.1 < neighbors.len() {
                let neighbor = neighbors[top.1].0 as usize;
                top.1 += 1;
                if !visited[neighbor] {
                    visited[neighbor] = true;
                    stack.push((neighbor as u32, 0));
                }
            } else {
                order.push(FileId(top.0));
                stack.pop();
            }
        }
    }

    visited.fill(false);
    let mut components: Vec<Vec<FileId>> = Vec::new();
    let mut collect_stack: Vec<FileId> = Vec::new();

    for &start in order.iter().rev() {
        if visited[start.0 as usize] {
            continue;
        }
        visited[start.0 as usize] = true;
        collect_stack.push(start);
        let mut component = Vec::new();
        while let Some(node) = collect_stack.pop() {
            component.push(node);
            let neighbors = &adj.incoming[node.0 as usize];
            for &neighbor in neighbors.iter().rev() {
                if !visited[neighbor.0 as usize] {
                    visited[neighbor.0 as usize] = true;
                    collect_stack.push(neighbor);
                }
            }
        }
        component.sort_unstable();
        components.push(component);
    }

    components.sort_unstable_by_key(|c| c[0]);
    components
}

pub fn normalized_unit_path(value: &str) -> String {
    let trimmed_ws = value.trim();
    let replaced = if trimmed_ws.contains('\\') {
        std::borrow::Cow::Owned(trimmed_ws.replace('\\', "/"))
    } else {
        std::borrow::Cow::Borrowed(trimmed_ws)
    };
    let trimmed = replaced.trim_matches('/');
    trimmed.strip_prefix("./").unwrap_or(trimmed).to_owned()
}

pub fn active_outgoing_degrees(adj: &FileAdjGraph) -> Vec<usize> {
    let mut values: Vec<usize> = adj
        .outgoing
        .iter()
        .map(Vec::len)
        .filter(|&deg| deg > 0)
        .collect();
    values.sort_unstable();
    values
}

pub fn median_int(sorted_values: &[usize]) -> usize {
    let len = sorted_values.len();
    if len == 0 {
        return 0;
    }
    if len % 2 == 1 {
        return sorted_values[len / 2];
    }
    let sum = sorted_values[len / 2 - 1] + sorted_values[len / 2];
    sum.div_ceil(2)
}

pub fn percentile(sorted_values: &[usize], value: usize) -> f64 {
    if sorted_values.is_empty() {
        return 0.0;
    }
    let count = sorted_values.partition_point(|&v| v <= value);
    100.0 * (count as f64) / (sorted_values.len() as f64)
}

pub fn summarized_paths(values: &[String], limit: usize) -> String {
    if values.len() <= limit {
        return values.join(", ");
    }
    format!(
        "{}, \u{2026} (+{} more)",
        values[..limit].join(", "),
        values.len() - limit
    )
}

pub fn is_highly_reused_central_hub(incoming: usize, outgoing: usize) -> bool {
    const MINIMUM_CENTRAL_FAN_IN: usize = 20;
    const CENTRAL_FAN_IN_OUT_RATIO: f64 = 1.0;
    if outgoing == 0 || incoming < MINIMUM_CENTRAL_FAN_IN {
        return false;
    }
    (incoming as f64) / (outgoing as f64) >= CENTRAL_FAN_IN_OUT_RATIO
}

/// Helper for unit tests and internal callers building a `PreparedScanGraph`
/// directly from `(path, outgoing_paths)` tuples without constructing raw Arcana nodes.
pub fn prepared_from_unit_edges(
    units: &[(&str, &[&str])],
    relation: &str,
) -> PreparedScanGraph {
    let mut graph = Graph {
        sources: Vec::new(),
        outgoing: BTreeMap::new(),
        relationships: 0,
    };
    let mut id_by_path: FxHashMap<&str, u32> = FxHashMap::default();
    for (idx, (path, _)) in units.iter().enumerate() {
        let fid = (idx + 1) as u32;
        id_by_path.insert(*path, fid);
        graph.sources.push(Node {
            node_id: fid,
            kind: "file".to_owned(),
            path: (*path).to_owned(),
            name: (*path).to_owned(),
            ..Default::default()
        });
    }
    for (idx, (_, outgoing)) in units.iter().enumerate() {
        let src_id = (idx + 1) as u32;
        let rels: Vec<pitlord_core::Relationship> = outgoing
            .iter()
            .filter_map(|dst| {
                let dst_id = *id_by_path.get(*dst)?;
                Some(pitlord_core::Relationship {
                    relation: relation.to_owned(),
                    node: Node {
                        node_id: dst_id,
                        kind: "file".to_owned(),
                        path: (*dst).to_owned(),
                        ..Default::default()
                    },
                })
            })
            .collect();
        graph.relationships += rels.len();
        graph.outgoing.insert(src_id, rels);
    }
    PreparedScanGraph::build(&graph)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pitlord_core::{Relationship, Span};

    #[test]
    fn semantic_regions_prefer_language_namespace_over_directory() {
        let mut outgoing = BTreeMap::new();
        outgoing.insert(
            3,
            vec![
                Relationship {
                    relation: "contains".to_owned(),
                    node: Node {
                        node_id: 4,
                        kind: "type".to_owned(),
                        path: "src/Api/A.cs".to_owned(),
                        span: Some(Span {
                            path: "src/Api/A.cs".to_owned(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                },
                Relationship {
                    relation: "contains".to_owned(),
                    node: Node {
                        node_id: 5,
                        kind: "type".to_owned(),
                        path: "src/Utilities/B.cs".to_owned(),
                        span: Some(Span {
                            path: "src/Utilities/B.cs".to_owned(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                },
            ],
        );
        let graph = Graph {
            sources: vec![
                Node {
                    node_id: 1,
                    key: "file-a".to_owned(),
                    kind: "file".to_owned(),
                    path: "src/Api/A.cs".to_owned(),
                    name: "A.cs".to_owned(),
                    ..Default::default()
                },
                Node {
                    node_id: 2,
                    key: "file-b".to_owned(),
                    kind: "file".to_owned(),
                    path: "src/Utilities/B.cs".to_owned(),
                    name: "B.cs".to_owned(),
                    ..Default::default()
                },
                Node {
                    node_id: 3,
                    key: "namespace".to_owned(),
                    kind: "namespace".to_owned(),
                    path: "src/Api/A.cs".to_owned(),
                    name: "Product".to_owned(),
                    ..Default::default()
                },
            ],
            outgoing,
            relationships: 2,
        };

        let prepared = PreparedScanGraph::build(&graph);
        let a = prepared.file_by_path["src/Api/A.cs"];
        let b = prepared.file_by_path["src/Utilities/B.cs"];
        assert_eq!(
            prepared.semantic_regions.id_of(a),
            prepared.semantic_regions.id_of(b)
        );
        assert_eq!(prepared.semantic_regions.label_of(a), "namespace Product");
    }

    #[test]
    fn semantic_regions_use_multi_file_module_ownership() {
        let mut outgoing = BTreeMap::new();
        outgoing.insert(
            3,
            vec![
                Relationship {
                    relation: "defines".to_owned(),
                    node: Node {
                        node_id: 4,
                        kind: "function".to_owned(),
                        path: "internal/net/a.go".to_owned(),
                        span: Some(Span {
                            path: "internal/net/a.go".to_owned(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                },
                Relationship {
                    relation: "defines".to_owned(),
                    node: Node {
                        node_id: 5,
                        kind: "function".to_owned(),
                        path: "internal/net/b.go".to_owned(),
                        span: Some(Span {
                            path: "internal/net/b.go".to_owned(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                },
            ],
        );
        let graph = Graph {
            sources: vec![
                Node {
                    node_id: 1,
                    key: "file-a".to_owned(),
                    kind: "file".to_owned(),
                    path: "internal/net/a.go".to_owned(),
                    name: "a.go".to_owned(),
                    ..Default::default()
                },
                Node {
                    node_id: 2,
                    key: "file-b".to_owned(),
                    kind: "file".to_owned(),
                    path: "internal/net/b.go".to_owned(),
                    name: "b.go".to_owned(),
                    ..Default::default()
                },
                Node {
                    node_id: 3,
                    key: "module".to_owned(),
                    kind: "module".to_owned(),
                    path: "internal/net".to_owned(),
                    name: "net".to_owned(),
                    ..Default::default()
                },
            ],
            outgoing,
            relationships: 2,
        };

        let prepared = PreparedScanGraph::build(&graph);
        let a = prepared.file_by_path["internal/net/a.go"];
        let b = prepared.file_by_path["internal/net/b.go"];
        assert_eq!(
            prepared.semantic_regions.id_of(a),
            prepared.semantic_regions.id_of(b)
        );
        assert_eq!(
            prepared.semantic_regions.label_of(a),
            "module internal/net"
        );
    }

    #[test]
    fn strongly_connected_components_are_deterministic() {
        let prepared = prepared_from_unit_edges(
            &[
                ("c", &["a"]),
                ("a", &["b"]),
                ("b", &["c"]),
                ("d", &[]),
            ],
            "imports",
        );
        let sccs: Vec<Vec<&str>> = prepared
            .knot_sccs
            .iter()
            .map(|c| c.iter().map(|fid| prepared.files[fid.0 as usize].as_str()).collect())
            .collect();
        assert_eq!(sccs, vec![vec!["a", "b", "c"], vec!["d"]]);
    }

    #[test]
    fn stats_helpers_match_go_semantics() {
        assert_eq!(median_int(&[]), 0);
        assert_eq!(median_int(&[3]), 3);
        assert_eq!(median_int(&[1, 2]), 2); // ceil(1.5) == 2
        assert_eq!(median_int(&[1, 3]), 2);
        assert_eq!(percentile(&[1, 2, 3, 4], 3), 75.0);
        assert_eq!(
            summarized_paths(&["a".into(), "b".into(), "c".into()], 2),
            "a, b, \u{2026} (+1 more)"
        );
    }
}
