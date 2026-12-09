use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use crate::repository_store::RepositoryStoreReadError;
use crate::snapshot::Direction;
use crate::storage::QueryError;
use crate::synthetic::NodeId;

use super::{
    CatalogueEntry, RelationKind, RepositoryPathError, RepositoryQuerySnapshot,
    edge_kind_to_relation, normalize_repository_path, relation_to_edge_kind,
};

const DEFAULT_MIN_COMMUNITY_SIZE: usize = 2;
const REPRESENTATIVE_LIMIT: usize = 5;
const DEFAULT_RESULT_LIMIT: usize = 1_000;
const MAX_RESULT_LIMIT: usize = 10_000;

/// Options controlling repository architecture community summarization.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ArchitectureSummaryOptions {
    pub path_prefix: Option<String>,
    pub relations: Option<Vec<String>>,
    pub min_community_size: Option<usize>,
    pub limit: Option<usize>,
}

/// Summary of connected architecture communities within a repository snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryArchitectureSummary {
    pub path_prefix: Option<String>,
    pub relations: Vec<&'static str>,
    pub node_count: usize,
    pub internal_edge_count: usize,
    pub boundary_edge_count: usize,
    pub component_count: usize,
    pub community_count: usize,
    pub returned: usize,
    pub truncated: bool,
    pub min_community_size: usize,
    pub excluded_node_count: usize,
    pub communities: Vec<RepositoryArchitectureCommunity>,
}

/// One connected community in a repository architecture summary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryArchitectureCommunity {
    pub community_id: u32,
    pub node_count: usize,
    pub edge_count: usize,
    pub relation_counts: BTreeMap<&'static str, usize>,
    pub incoming_boundary_counts: BTreeMap<&'static str, usize>,
    pub outgoing_boundary_counts: BTreeMap<&'static str, usize>,
    pub kind_counts: BTreeMap<&'static str, usize>,
    pub paths: Vec<RepositoryCommunityPath>,
    pub representative_nodes: Vec<CatalogueEntry>,
}

/// Directory path concentration inside one architecture community.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepositoryCommunityPath {
    pub path: String,
    pub node_count: usize,
}

/// Failures raised while computing a repository architecture summary.
#[derive(Debug)]
pub enum ArchitectureSummaryError {
    InvalidPath(RepositoryPathError),
    InvalidPathQuery(RepositoryStoreReadError),
    InvalidRelation(String),
    QueryFailed(QueryError),
    UnknownEdgeKind(u16),
    Store(RepositoryStoreReadError),
}

impl fmt::Display for ArchitectureSummaryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath(error) => error.fmt(formatter),
            Self::InvalidPathQuery(error) => error.fmt(formatter),
            Self::InvalidRelation(value) => write!(formatter, "unknown relation '{value}'"),
            Self::QueryFailed(error) => error.fmt(formatter),
            Self::UnknownEdgeKind(kind) => write!(formatter, "unknown edge kind {kind}"),
            Self::Store(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for ArchitectureSummaryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidPath(error) => Some(error),
            Self::InvalidPathQuery(error) | Self::Store(error) => Some(error),
            Self::QueryFailed(error) => Some(error),
            Self::InvalidRelation(_) | Self::UnknownEdgeKind(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RelationMask(u32);

impl RelationMask {
    pub(crate) const fn empty() -> Self {
        Self(0)
    }

    pub(crate) fn insert(&mut self, relation: &RelationKind) {
        self.0 |= relation_bit(relation);
    }

    pub(crate) fn contains(self, relation: &RelationKind) -> bool {
        self.0 & relation_bit(relation) != 0
    }

    pub(crate) fn relation_names(self) -> Vec<&'static str> {
        RELATION_ORDER
            .iter()
            .filter(|relation| self.contains(relation))
            .map(RelationKind::as_str)
            .collect()
    }
}

const RELATION_ORDER: [RelationKind; 32] = [
    RelationKind::Contains,
    RelationKind::Defines,
    RelationKind::References,
    RelationKind::Imports,
    RelationKind::Calls,
    RelationKind::PossibleCalls,
    RelationKind::PassesTo,
    RelationKind::ObservedCalls,
    RelationKind::ConvertsTo,
    RelationKind::Implements,
    RelationKind::Extends,
    RelationKind::UsesTrait,
    RelationKind::Overrides,
    RelationKind::Reads,
    RelationKind::Writes,
    RelationKind::Annotates,
    RelationKind::Includes,
    RelationKind::DependsOn,
    RelationKind::RoutesTo,
    RelationKind::CommunicatesWith,
    RelationKind::Tests,
    RelationKind::Documents,
    RelationKind::Generates,
    RelationKind::SimilarTo,
    RelationKind::CallsEndpoint,
    RelationKind::HandledBy,
    RelationKind::Publishes,
    RelationKind::Consumes,
    RelationKind::ReadsConfig,
    RelationKind::InvokesProcess,
    RelationKind::ProducesMessage,
    RelationKind::ConsumesMessage,
];

#[inline]
fn relation_bit(relation: &RelationKind) -> u32 {
    1u32 << (relation_to_edge_kind(relation).0 - 1)
}

pub(crate) fn bounded_result_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(DEFAULT_RESULT_LIMIT).min(MAX_RESULT_LIMIT)
}

pub(crate) fn architecture_relations() -> RelationMask {
    let mut relations = RelationMask::empty();
    for relation in [
        RelationKind::Imports,
        RelationKind::Calls,
        RelationKind::PossibleCalls,
        RelationKind::ObservedCalls,
        RelationKind::Implements,
        RelationKind::Extends,
        RelationKind::UsesTrait,
        RelationKind::Overrides,
        RelationKind::Includes,
        RelationKind::DependsOn,
        RelationKind::RoutesTo,
        RelationKind::CommunicatesWith,
        RelationKind::CallsEndpoint,
        RelationKind::HandledBy,
        RelationKind::Publishes,
        RelationKind::Consumes,
        RelationKind::ReadsConfig,
        RelationKind::InvokesProcess,
        RelationKind::ProducesMessage,
        RelationKind::ConsumesMessage,
    ] {
        relations.insert(&relation);
    }
    relations
}

#[derive(Debug)]
struct CommunityData {
    nodes: Vec<NodeId>,
    edge_count: usize,
    relation_counts: BTreeMap<&'static str, usize>,
    incoming_boundary_counts: BTreeMap<&'static str, usize>,
    outgoing_boundary_counts: BTreeMap<&'static str, usize>,
}

impl RepositoryQuerySnapshot {
    /// Computes connected architecture communities over the filtered repository subgraph.
    pub fn architecture_summary(
        &self,
        options: &ArchitectureSummaryOptions,
    ) -> Result<RepositoryArchitectureSummary, ArchitectureSummaryError> {
        let path_prefix = options
            .path_prefix
            .as_deref()
            .map(normalize_repository_path)
            .transpose()
            .map_err(ArchitectureSummaryError::InvalidPath)?;
        let relation_mask = match options.relations.as_deref() {
            Some(values) => {
                let mut mask = RelationMask::empty();
                for value in values {
                    let relation = RelationKind::parse(value)
                        .ok_or_else(|| ArchitectureSummaryError::InvalidRelation(value.clone()))?;
                    mask.insert(&relation);
                }
                mask
            }
            None => architecture_relations(),
        };

        let selected = match path_prefix.as_deref() {
            Some(prefix) => self
                .node_ids_by_path_prefix(prefix)
                .map_err(ArchitectureSummaryError::InvalidPathQuery)?,
            None => (0..self.graph().node_count()).map(NodeId).collect(),
        };
        let graph_size = self.graph().node_count() as usize;
        let mut selected_mask = vec![false; graph_size];
        for &id in &selected {
            if (id.0 as usize) < graph_size {
                selected_mask[id.0 as usize] = true;
            }
        }
        let mut adjacency: Vec<Vec<NodeId>> = vec![Vec::new(); graph_size];
        let mut internal_edges = Vec::new();
        let mut boundary_events = Vec::new();

        for source in &selected {
            let outgoing = self
                .graph()
                .forward_neighbors_iter(*source)
                .map_err(ArchitectureSummaryError::QueryFailed)?;
            for neighbor in outgoing {
                let relation = edge_kind_to_relation(neighbor.kind)
                    .ok_or(ArchitectureSummaryError::UnknownEdgeKind(neighbor.kind.0))?;
                if !relation_mask.contains(&relation) {
                    continue;
                }
                let target = neighbor.node;
                if selected_mask[target.0 as usize] {
                    adjacency[source.0 as usize].push(target);
                    adjacency[target.0 as usize].push(*source);
                    internal_edges.push((*source, target, relation));
                } else {
                    boundary_events.push((*source, Direction::Forward, relation));
                }
            }

            let incoming = self
                .graph()
                .reverse_neighbors_iter(*source)
                .map_err(ArchitectureSummaryError::QueryFailed)?;
            for neighbor in incoming {
                let relation = edge_kind_to_relation(neighbor.kind)
                    .ok_or(ArchitectureSummaryError::UnknownEdgeKind(neighbor.kind.0))?;
                if !relation_mask.contains(&relation) {
                    continue;
                }
                if !selected_mask[neighbor.node.0 as usize] {
                    boundary_events.push((*source, Direction::Reverse, relation));
                }
            }
        }

        let (components, component_of) = connected_components(&selected, &adjacency, graph_size);
        let component_count = components.len();
        let mut degrees = vec![0usize; graph_size];
        let mut communities = components
            .into_iter()
            .map(|nodes| CommunityData {
                nodes,
                edge_count: 0,
                relation_counts: BTreeMap::new(),
                incoming_boundary_counts: BTreeMap::new(),
                outgoing_boundary_counts: BTreeMap::new(),
            })
            .collect::<Vec<_>>();

        for (source, target, relation) in &internal_edges {
            let index = component_of[source.0 as usize]
                .expect("selected nodes always belong to a component");
            let community = &mut communities[index];
            community.edge_count += 1;
            *community
                .relation_counts
                .entry(relation.as_str())
                .or_default() += 1;
            degrees[source.0 as usize] += 1;
            if target != source {
                degrees[target.0 as usize] += 1;
            }
        }

        let boundary_edge_count = boundary_events.len();
        for (node, direction, relation) in boundary_events {
            let index =
                component_of[node.0 as usize].expect("selected nodes always belong to a component");
            let counts = match direction {
                Direction::Reverse => &mut communities[index].incoming_boundary_counts,
                Direction::Forward => &mut communities[index].outgoing_boundary_counts,
            };
            *counts.entry(relation.as_str()).or_default() += 1;
        }

        let min_community_size = options
            .min_community_size
            .unwrap_or(DEFAULT_MIN_COMMUNITY_SIZE)
            .max(1);
        let excluded_node_count = communities
            .iter()
            .filter(|community| community.nodes.len() < min_community_size)
            .map(|community| community.nodes.len())
            .sum::<usize>();
        communities.retain(|community| community.nodes.len() >= min_community_size);
        communities.sort_unstable_by(|left, right| {
            right
                .nodes
                .len()
                .cmp(&left.nodes.len())
                .then(right.edge_count.cmp(&left.edge_count))
                .then(left.nodes[0].cmp(&right.nodes[0]))
        });

        let community_count = communities.len();
        let limit = bounded_result_limit(options.limit);
        let top: Vec<CommunityData> = communities.into_iter().take(limit).collect();
        let total_top_nodes: usize = top.iter().map(|c| c.nodes.len()).sum();
        let mut all_top_ids = Vec::with_capacity(total_top_nodes);
        for community in &top {
            all_top_ids.extend_from_slice(&community.nodes);
        }
        let all_kinds_and_paths = self
            .load_node_kinds_and_paths(&all_top_ids)
            .map_err(ArchitectureSummaryError::Store)?;

        let mut offset = 0usize;
        let mut summaries = Vec::with_capacity(top.len());
        for community in top {
            let len = community.nodes.len();
            let slice = &all_kinds_and_paths[offset..offset + len];
            offset += len;
            summaries.push(build_community(self, community, &degrees, slice)?);
        }
        let returned = summaries.len();

        Ok(RepositoryArchitectureSummary {
            path_prefix,
            relations: relation_mask.relation_names(),
            node_count: selected.len(),
            internal_edge_count: internal_edges.len(),
            boundary_edge_count,
            component_count,
            community_count,
            returned,
            truncated: community_count > returned,
            min_community_size,
            excluded_node_count,
            communities: summaries,
        })
    }
}

fn connected_components(
    selected: &[NodeId],
    adjacency: &[Vec<NodeId>],
    graph_size: usize,
) -> (Vec<Vec<NodeId>>, Vec<Option<usize>>) {
    let mut component_of = vec![None; graph_size];
    let mut components = Vec::new();
    for start in selected {
        if component_of[start.0 as usize].is_some() {
            continue;
        }
        let index = components.len();
        let mut nodes = Vec::new();
        let mut queue = VecDeque::from([*start]);
        component_of[start.0 as usize] = Some(index);
        while let Some(node) = queue.pop_front() {
            nodes.push(node);
            for neighbor in &adjacency[node.0 as usize] {
                if component_of[neighbor.0 as usize].is_none() {
                    component_of[neighbor.0 as usize] = Some(index);
                    queue.push_back(*neighbor);
                }
            }
        }
        nodes.sort_unstable();
        components.push(nodes);
    }
    (components, component_of)
}

fn build_community(
    snapshot: &RepositoryQuerySnapshot,
    community: CommunityData,
    degrees: &[usize],
    kinds_and_paths: &[(&'static str, String)],
) -> Result<RepositoryArchitectureCommunity, ArchitectureSummaryError> {
    let mut representatives = community.nodes.clone();
    representatives.sort_unstable_by(|left, right| {
        degrees[right.0 as usize]
            .cmp(&degrees[left.0 as usize])
            .then(left.cmp(right))
    });
    representatives.truncate(REPRESENTATIVE_LIMIT);

    let mut kind_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut path_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (kind, path) in kinds_and_paths {
        *kind_counts.entry(*kind).or_default() += 1;
        *path_counts.entry(parent_path(path).to_owned()).or_default() += 1;
    }
    let mut paths = path_counts
        .into_iter()
        .map(|(path, node_count)| RepositoryCommunityPath { path, node_count })
        .collect::<Vec<_>>();
    paths.sort_unstable_by(|left, right| {
        right
            .node_count
            .cmp(&left.node_count)
            .then(left.path.cmp(&right.path))
    });

    let representative_nodes = snapshot
        .load_entries(&representatives)
        .map_err(ArchitectureSummaryError::Store)?;

    Ok(RepositoryArchitectureCommunity {
        community_id: community.nodes[0].0,
        node_count: community.nodes.len(),
        edge_count: community.edge_count,
        relation_counts: community.relation_counts,
        incoming_boundary_counts: community.incoming_boundary_counts,
        outgoing_boundary_counts: community.outgoing_boundary_counts,
        kind_counts,
        paths,
        representative_nodes,
    })
}

fn parent_path(path: &str) -> &str {
    path.rsplit_once('/').map_or(".", |(parent, _)| parent)
}
