use serde_json::{Value, json};

use crate::repository::{
    ArchitectureSummaryError, ArchitectureSummaryOptions, RepositoryArchitectureCommunity,
};

use super::response::node_value;
use super::session::{ProtocolSnapshot, RequestFailure};

impl ProtocolSnapshot {
    pub(crate) fn architecture_summary(
        &self,
        path_prefix: Option<&str>,
        relations: Option<&[String]>,
        min_community_size: Option<usize>,
        limit: Option<usize>,
    ) -> Result<Value, RequestFailure> {
        let summary = self
            .query
            .architecture_summary(&ArchitectureSummaryOptions {
                path_prefix: path_prefix.map(str::to_owned),
                relations: relations.map(<[String]>::to_vec),
                min_community_size,
                limit,
            })
            .map_err(map_architecture_error)?;

        let communities = summary
            .communities
            .into_iter()
            .map(community_value)
            .collect::<Vec<_>>();

        Ok(json!({
            "path_prefix": summary.path_prefix,
            "relations": summary.relations,
            "node_count": summary.node_count,
            "internal_edge_count": summary.internal_edge_count,
            "boundary_edge_count": summary.boundary_edge_count,
            "component_count": summary.component_count,
            "community_count": summary.community_count,
            "returned": summary.returned,
            "truncated": summary.truncated,
            "min_community_size": summary.min_community_size,
            "excluded_node_count": summary.excluded_node_count,
            "communities": communities,
        }))
    }
}

fn community_value(community: RepositoryArchitectureCommunity) -> Value {
    let representative_nodes = community
        .representative_nodes
        .iter()
        .map(node_value)
        .collect::<Vec<_>>();
    let paths = community
        .paths
        .into_iter()
        .map(|entry| {
            json!({
                "path": entry.path,
                "node_count": entry.node_count,
            })
        })
        .collect::<Vec<_>>();

    json!({
        "community_id": community.community_id,
        "node_count": community.node_count,
        "edge_count": community.edge_count,
        "relation_counts": community.relation_counts,
        "incoming_boundary_counts": community.incoming_boundary_counts,
        "outgoing_boundary_counts": community.outgoing_boundary_counts,
        "kind_counts": community.kind_counts,
        "paths": paths,
        "representative_nodes": representative_nodes,
    })
}

fn map_architecture_error(error: ArchitectureSummaryError) -> RequestFailure {
    match error {
        ArchitectureSummaryError::InvalidPath(err) => {
            RequestFailure::new("invalid_path", err.to_string())
        }
        ArchitectureSummaryError::InvalidPathQuery(err) => {
            RequestFailure::new("invalid_path", err.to_string())
        }
        ArchitectureSummaryError::InvalidRelation(value) => {
            RequestFailure::new("invalid_relation", format!("unknown relation '{value}'"))
        }
        ArchitectureSummaryError::QueryFailed(err) => {
            RequestFailure::new("query_failed", err.to_string())
        }
        ArchitectureSummaryError::UnknownEdgeKind(kind) => {
            RequestFailure::new("corrupt_graph", format!("unknown edge kind {kind}"))
        }
        ArchitectureSummaryError::Store(err) => RequestFailure::from(err),
    }
}
