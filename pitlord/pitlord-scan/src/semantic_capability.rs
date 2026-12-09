use std::collections::HashSet;

use pitlord_core::{Graph, PitlordError};

use crate::analyzer::AnalyzerMetadata;

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum SemanticCapability {
    ControlFlow,
    ErrorHandling,
    Calls,
    SourceSpans,
    OutcomeObligations,
}

impl SemanticCapability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ControlFlow => "control-flow",
            Self::ErrorHandling => "error-handling",
            Self::Calls => "calls",
            Self::SourceSpans => "source-spans",
            Self::OutcomeObligations => "outcome-obligations",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "control-flow" => Some(Self::ControlFlow),
            "error-handling" => Some(Self::ErrorHandling),
            "calls" => Some(Self::Calls),
            "source-spans" => Some(Self::SourceSpans),
            "outcome-obligations" => Some(Self::OutcomeObligations),
            _ => None,
        }
    }
}

const SEMANTIC_CAPABILITY_PREFIX: &str = "semantic-capabilities:";

/// Validates that at least one `protocol` node in `graph.sources` advertises
/// every semantic capability required by `metadata`.
pub fn validate_analyzer_capabilities(
    metadata: &AnalyzerMetadata,
    graph: &Graph,
) -> Result<(), PitlordError> {
    if metadata.capabilities.is_empty() {
        return Ok(());
    }
    for node in &graph.sources {
        if node.kind != "protocol" || !node.name.starts_with(SEMANTIC_CAPABILITY_PREFIX) {
            continue;
        }
        if capability_node_satisfies(&node.name, &metadata.capabilities) {
            return Ok(());
        }
    }
    Err(PitlordError::invalid(format!(
        "scan analyzer \"{}\" requires semantic capabilities: {}",
        metadata.id,
        join_capabilities(&metadata.capabilities)
    )))
}

fn capability_node_satisfies(name: &str, required: &[SemanticCapability]) -> bool {
    let mut parts = name.splitn(3, ':');
    let (_p0, _p1, Some(raw_caps)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let available: HashSet<&str> = raw_caps.split(',').map(str::trim).collect();
    required
        .iter()
        .all(|cap| available.contains(cap.as_str()))
}

fn join_capabilities(capabilities: &[SemanticCapability]) -> String {
    let mut out = String::new();
    for (idx, cap) in capabilities.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(cap.as_str());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pitlord_core::Node;

    fn semantic_meta(caps: Vec<SemanticCapability>) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: "swallowed-error".to_owned(),
            category: "error-handling".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: false,
            capabilities: caps,
        }
    }

    #[test]
    fn empty_capabilities_pass_without_protocol_nodes() {
        let meta = AnalyzerMetadata {
            id: "dependency-pressure".to_owned(),
            category: "architecture".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: true,
            capabilities: Vec::new(),
        };
        assert!(validate_analyzer_capabilities(&meta, &Graph::default()).is_ok());
    }

    #[test]
    fn single_protocol_node_must_satisfy_all_required_capabilities() {
        let meta = semantic_meta(vec![
            SemanticCapability::ControlFlow,
            SemanticCapability::ErrorHandling,
            SemanticCapability::Calls,
            SemanticCapability::SourceSpans,
        ]);

        // Split across two protocol nodes must fail closed (parity with Go).
        let split_graph = Graph {
            sources: vec![
                Node {
                    node_id: 1,
                    kind: "protocol".to_owned(),
                    name: "semantic-capabilities:v1:control-flow,error-handling".to_owned(),
                    ..Default::default()
                },
                Node {
                    node_id: 2,
                    kind: "protocol".to_owned(),
                    name: "semantic-capabilities:v1:calls,source-spans".to_owned(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let err = validate_analyzer_capabilities(&meta, &split_graph).unwrap_err();
        assert_eq!(
            err.to_string(),
            "scan analyzer \"swallowed-error\" requires semantic capabilities: control-flow, error-handling, calls, source-spans"
        );

        let valid_graph = Graph {
            sources: vec![Node {
                node_id: 1,
                kind: "protocol".to_owned(),
                name: "semantic-capabilities:v1:calls, source-spans, control-flow, error-handling"
                    .to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(validate_analyzer_capabilities(&meta, &valid_graph).is_ok());
    }
}
