use pitlord_core::{
    Disposition, Evidence, Finding, Graph, Node, PitlordError, Scope, Severity, SourceSpan, Span,
    finding_id,
};
use rustc_hash::FxHashSet;

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::normalized_unit_path;
use crate::semantic_capability::SemanticCapability;

pub const ANALYZER_SWALLOWED_ERROR: &str = "swallowed-error";

const SEMANTIC_CAPABILITY_PREFIX: &str = "semantic-capabilities:";

const SWALLOWED_ERROR_CAPABILITIES: &[SemanticCapability] = &[
    SemanticCapability::ControlFlow,
    SemanticCapability::ErrorHandling,
    SemanticCapability::Calls,
    SemanticCapability::SourceSpans,
];

#[derive(Debug, Default)]
pub struct SwallowedErrorAnalyzer;

impl Analyzer for SwallowedErrorAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: ANALYZER_SWALLOWED_ERROR.to_owned(),
            category: "error-handling".to_owned(),
            language: String::new(),
            requires_graph: true,
            requires_prepared_graph: false,
            capabilities: SWALLOWED_ERROR_CAPABILITIES.to_vec(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        let supported_paths = semantic_capability_paths(ctx.graph, SWALLOWED_ERROR_CAPABILITIES);
        let mut findings = Vec::new();
        for node in &ctx.graph.sources {
            if node.kind != "protocol" || !node.name.starts_with("error-handler:") {
                continue;
            }
            if !supported_paths.contains(&normalized_unit_path(&node.path)) {
                continue;
            }
            if handler_has_disposition(ctx.graph, node.node_id) {
                continue;
            }
            findings.push(swallowed_error_finding(node));
        }
        Ok(findings)
    }
}

pub(crate) fn semantic_capability_paths(
    graph: &Graph,
    required: &[SemanticCapability],
) -> FxHashSet<String> {
    let mut paths = FxHashSet::default();
    for node in &graph.sources {
        if node.kind == "protocol"
            && node.name.starts_with(SEMANTIC_CAPABILITY_PREFIX)
            && capability_node_satisfies(&node.name, required)
        {
            paths.insert(normalized_unit_path(&node.path));
        }
    }
    paths
}

fn capability_node_satisfies(name: &str, required: &[SemanticCapability]) -> bool {
    let mut parts = name.splitn(3, ':');
    let (_p0, _p1, Some(raw_caps)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let available: FxHashSet<&str> = raw_caps.split(',').map(str::trim).collect();
    required
        .iter()
        .all(|cap| available.contains(cap.as_str()))
}

fn handler_has_disposition(graph: &Graph, node_id: u32) -> bool {
    let Some(relationships) = graph.outgoing.get(&node_id) else {
        return false;
    };
    for relationship in relationships {
        if relationship.relation != "contains" || relationship.node.kind != "protocol" {
            continue;
        }
        if matches!(
            relationship.node.name.as_str(),
            "error-action:propagate"
                | "error-action:record"
                | "error-action:recover"
                | "error-flow:fallback"
                | "error-flow:enclosing-propagation"
                | "error-flow:intentional-suppression"
        ) {
            return true;
        }
    }
    false
}

fn swallowed_error_finding(node: &Node) -> Finding {
    let language = node
        .name
        .strip_prefix("error-handler:")
        .unwrap_or("")
        .to_owned();
    let scope_key = semantic_node_scope_key(node);
    Finding {
        id: finding_id(ANALYZER_SWALLOWED_ERROR, &scope_key),
        rule_id: ANALYZER_SWALLOWED_ERROR.to_owned(),
        analyzer: String::new(),
        detector: ANALYZER_SWALLOWED_ERROR.to_owned(),
        language: language.clone(),
        category: String::new(),
        disposition: Disposition::Advisory,
        severity: Severity::Warning,
        scope: Scope {
            kind: "file".to_owned(),
            id: String::new(),
            path: normalized_unit_path(&node.path),
            name: String::new(),
        },
        location: source_span_from_arcana(node),
        summary: "Error handler has no explicit action or proven downstream disposition".to_owned(),
        rationale: "The language adapter identified an error-handling branch without a semantic error action or suppressing error-flow disposition.".to_owned(),
        evidence: vec![Evidence {
            kind: "semantic-error-handler".to_owned(),
            message: language,
        }],
        required_outcome: "The handler must propagate, record, recover, reach a proven fallback or enclosing propagation path, or explicitly suppress the error.".to_owned(),
        recommended_action: "Handle the error explicitly instead of silently discarding it.".to_owned(),
        suggested_fix: None,
    }
}

pub(crate) fn semantic_node_scope_key(node: &Node) -> String {
    if !node.identity.is_empty() {
        return node.identity.clone();
    }
    let mut key = node.path.clone();
    if let Some(span) = &node.span {
        key.push(':');
        key.push_str(&span_identity(span));
    }
    key
}

pub(crate) fn source_span_from_arcana(node: &Node) -> Option<SourceSpan> {
    node.span.as_ref().map(|span| SourceSpan {
        path: normalized_unit_path(&span.path),
        start_line: span.start_line,
        start_column: span.start_column,
        end_line: span.end_line,
        end_column: span.end_column,
    })
}

pub(crate) fn span_identity(span: &Span) -> String {
    format!(
        "{}:{}:{}:{}",
        span.start_line, span.start_column, span.end_line, span.end_column
    )
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use pitlord_core::{ArchitectureSummary, GraphSource, InspectOptions, LoadOptions, Relationship};

    use super::*;
    use crate::analyzer::{ScanEngine, ScanInput};

    struct StaticGraphLoader(Graph);

    impl GraphSource for StaticGraphLoader {
        fn load_graph_with_options(
            &self,
            _snapshot: &Path,
            _options: &LoadOptions,
        ) -> Result<Graph, PitlordError> {
            Ok(self.0.clone())
        }

        fn resolve_qualified(
            &self,
            _snapshot: &Path,
            _qualified: &str,
        ) -> Result<Vec<Node>, PitlordError> {
            Ok(Vec::new())
        }

        fn has_qualified_relationship(
            &self,
            _snapshot: &Path,
            _source_qualified: &str,
            _relation: &str,
            _target_qualified: &str,
        ) -> Result<bool, PitlordError> {
            Ok(false)
        }

        fn inspect_architecture(
            &self,
            _snapshot: &Path,
            _options: &InspectOptions,
        ) -> Result<ArchitectureSummary, PitlordError> {
            Ok(ArchitectureSummary::default())
        }
    }

    fn semantic_fixture_graph() -> Graph {
        let caps = |lang: &str| {
            format!("semantic-capabilities:{lang}:control-flow,error-handling,calls,source-spans")
        };
        let nodes = vec![
            Node {
                node_id: 1,
                kind: "protocol".to_owned(),
                path: "src/lib.rs".to_owned(),
                name: caps("rust"),
                ..Default::default()
            },
            Node {
                node_id: 2,
                kind: "protocol".to_owned(),
                path: "src/lib.rs".to_owned(),
                name: "error-handler:rust".to_owned(),
                identity: "rust-swallowed".to_owned(),
                span: Some(Span {
                    path: "src/lib.rs".to_owned(),
                    start_line: 4,
                    start_column: 9,
                    end_line: 4,
                    end_column: 20,
                }),
                ..Default::default()
            },
            Node {
                node_id: 3,
                kind: "protocol".to_owned(),
                path: "src/handled.rs".to_owned(),
                name: "error-handler:rust".to_owned(),
                identity: "rust-handled".to_owned(),
                ..Default::default()
            },
            Node {
                node_id: 4,
                kind: "protocol".to_owned(),
                path: "src/handled.rs".to_owned(),
                name: caps("rust"),
                ..Default::default()
            },
            Node {
                node_id: 5,
                kind: "protocol".to_owned(),
                path: "src/handled.rs".to_owned(),
                name: "error-action:record".to_owned(),
                ..Default::default()
            },
            Node {
                node_id: 6,
                kind: "protocol".to_owned(),
                path: "src/app.ts".to_owned(),
                name: caps("typescript"),
                ..Default::default()
            },
            Node {
                node_id: 7,
                kind: "protocol".to_owned(),
                path: "src/app.ts".to_owned(),
                name: "error-handler:typescript".to_owned(),
                identity: "ts-swallowed".to_owned(),
                span: Some(Span {
                    path: "src/app.ts".to_owned(),
                    start_line: 7,
                    start_column: 18,
                    end_line: 7,
                    end_column: 28,
                }),
                ..Default::default()
            },
            Node {
                node_id: 8,
                kind: "protocol".to_owned(),
                path: "src/app.py".to_owned(),
                name: caps("python"),
                ..Default::default()
            },
            Node {
                node_id: 9,
                kind: "protocol".to_owned(),
                path: "src/app.py".to_owned(),
                name: "error-handler:python".to_owned(),
                identity: "python-swallowed".to_owned(),
                span: Some(Span {
                    path: "src/app.py".to_owned(),
                    start_line: 6,
                    start_column: 5,
                    end_line: 7,
                    end_column: 13,
                }),
                ..Default::default()
            },
            Node {
                node_id: 10,
                kind: "protocol".to_owned(),
                path: "src/fallback.py".to_owned(),
                name: caps("python"),
                ..Default::default()
            },
            Node {
                node_id: 11,
                kind: "protocol".to_owned(),
                path: "src/fallback.py".to_owned(),
                name: "error-handler:python".to_owned(),
                identity: "python-fallback".to_owned(),
                ..Default::default()
            },
            Node {
                node_id: 12,
                kind: "protocol".to_owned(),
                path: "src/fallback.py".to_owned(),
                name: "error-flow:fallback".to_owned(),
                ..Default::default()
            },
            Node {
                node_id: 13,
                kind: "protocol".to_owned(),
                path: "src/continued.py".to_owned(),
                name: caps("python"),
                ..Default::default()
            },
            Node {
                node_id: 14,
                kind: "protocol".to_owned(),
                path: "src/continued.py".to_owned(),
                name: "error-handler:python".to_owned(),
                identity: "python-continued".to_owned(),
                span: Some(Span {
                    path: "src/continued.py".to_owned(),
                    start_line: 3,
                    start_column: 5,
                    end_line: 4,
                    end_column: 13,
                }),
                ..Default::default()
            },
            Node {
                node_id: 15,
                kind: "protocol".to_owned(),
                path: "src/continued.py".to_owned(),
                name: "error-flow:continuation".to_owned(),
                ..Default::default()
            },
        ];
        let mut outgoing = BTreeMap::new();
        outgoing.insert(
            3,
            vec![Relationship {
                relation: "contains".to_owned(),
                node: nodes[4].clone(),
            }],
        );
        outgoing.insert(
            11,
            vec![Relationship {
                relation: "contains".to_owned(),
                node: nodes[11].clone(),
            }],
        );
        outgoing.insert(
            14,
            vec![Relationship {
                relation: "contains".to_owned(),
                node: nodes[14].clone(),
            }],
        );
        Graph {
            sources: nodes,
            outgoing,
            relationships: 3,
        }
    }

    #[test]
    fn uses_normalized_semantic_facts_across_languages() {
        let loader = StaticGraphLoader(semantic_fixture_graph());
        let result = ScanEngine {
            loader: Some(&loader),
            analyzers: Some(vec![Arc::new(SwallowedErrorAnalyzer)]),
        }
        .run(&ScanInput {
            snapshot_path: PathBuf::from("snapshot"),
            ..Default::default()
        })
        .unwrap();

        assert_eq!(result.findings.len(), 4);
        let languages: HashSet<&str> = result
            .findings
            .iter()
            .map(|f| f.language.as_str())
            .collect();
        assert!(languages.contains("rust"));
        assert!(languages.contains("typescript"));
        assert!(languages.contains("python"));
        for finding in &result.findings {
            assert_eq!(finding.rule_id, ANALYZER_SWALLOWED_ERROR);
            assert!(finding.location.is_some());
            assert_ne!(finding.scope.path, "src/fallback.py");
        }
    }

    #[test]
    fn rejects_missing_capabilities() {
        let loader = StaticGraphLoader(Graph::default());
        let err = ScanEngine {
            loader: Some(&loader),
            analyzers: Some(vec![Arc::new(SwallowedErrorAnalyzer)]),
        }
        .run(&ScanInput {
            snapshot_path: PathBuf::from("snapshot"),
            ..Default::default()
        })
        .unwrap_err();
        assert!(
            err.to_string().contains("requires semantic capabilities"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn handles_all_suppressing_dispositions_and_empty_identity_fallback() {
        let suppressors = [
            "error-action:propagate",
            "error-action:record",
            "error-action:recover",
            "error-flow:fallback",
            "error-flow:enclosing-propagation",
            "error-flow:intentional-suppression",
        ];
        for (idx, suppressor) in suppressors.iter().enumerate() {
            let mut outgoing = BTreeMap::new();
            let disp_node = Node {
                node_id: 3,
                kind: "protocol".to_owned(),
                path: "src/a.rs".to_owned(),
                name: (*suppressor).to_owned(),
                ..Default::default()
            };
            outgoing.insert(
                2,
                vec![Relationship {
                    relation: "contains".to_owned(),
                    node: disp_node.clone(),
                }],
            );
            let graph = Graph {
                sources: vec![
                    Node {
                        node_id: 1,
                        kind: "protocol".to_owned(),
                        path: "src/a.rs".to_owned(),
                        name: "semantic-capabilities:rust:control-flow,error-handling,calls,source-spans".to_owned(),
                        ..Default::default()
                    },
                    Node {
                        node_id: 2,
                        kind: "protocol".to_owned(),
                        path: "src/a.rs".to_owned(),
                        name: "error-handler:rust".to_owned(),
                        identity: format!("id-{idx}"),
                        ..Default::default()
                    },
                    disp_node,
                ],
                outgoing,
                relationships: 1,
            };
            let ctx = AnalyzerContext {
                graph: &graph,
                prepared: None,
                path_prefix: ".",
                repo_root: Path::new("."),
                snapshot_path: Path::new(""),
                timeout: None,
            };
            let findings = SwallowedErrorAnalyzer.analyze(&ctx).unwrap();
            assert!(findings.is_empty(), "suppressor={suppressor}");
        }

        // Empty identity falls back to raw node.path + ":" + span_identity.
        let fallback_node = Node {
            node_id: 2,
            kind: "protocol".to_owned(),
            path: "./src\\a.rs".to_owned(),
            name: "error-handler:rust".to_owned(),
            identity: String::new(),
            span: Some(Span {
                path: "./src\\a.rs".to_owned(),
                start_line: 10,
                start_column: 2,
                end_line: 12,
                end_column: 3,
            }),
            ..Default::default()
        };
        let finding = swallowed_error_finding(&fallback_node);
        assert_eq!(
            finding.id,
            finding_id(ANALYZER_SWALLOWED_ERROR, "./src\\a.rs:10:2:12:3")
        );
        assert_eq!(finding.scope.path, "src/a.rs");
        assert_eq!(finding.location.as_ref().unwrap().path, "src/a.rs");
    }

    #[test]
    fn metadata_matches_contract() {
        let meta = SwallowedErrorAnalyzer.metadata();
        assert_eq!(meta.id, ANALYZER_SWALLOWED_ERROR);
        assert_eq!(meta.category, "error-handling");
        assert!(meta.requires_graph);
        assert!(!meta.requires_prepared_graph);
        assert_eq!(meta.capabilities, SWALLOWED_ERROR_CAPABILITIES);
    }
}
