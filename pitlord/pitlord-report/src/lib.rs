pub mod analyze;
pub mod check;
pub mod diff;
pub mod docs;
mod format;
pub mod inspect;
mod sarif;
pub mod scan;

pub use analyze::{write_area_analysis_dot, write_area_analysis_json, write_area_analysis_text};
pub use check::{write_check_json, write_check_sarif, write_check_text, write_diagnostic_text};
pub use diff::{write_diff_json, write_diff_sarif, write_diff_text};
pub use docs::{write_docs_json, write_docs_text};
pub use inspect::{write_architecture_json, write_architecture_text};
pub use scan::{write_scan_json, write_scan_sarif, write_scan_text};

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use pitlord_core::{
        Applicability, ArchitectureCommunity, ArchitectureSummary, CommunityPath, Disposition,
        Evidence as ScanEvidence, Finding as ScanFinding, Node, SCAN_SCHEMA, ScanResult, Scope,
        Severity, SourceSpan, Span, SuggestedFix, Summary as ScanSummary,
    };
    use pitlord_docguard::{
        FINDING_DOCUMENTATION_NOT_CHANGED, FINDING_MISSING_CODEMAP, Finding as DocFinding,
        REPORT_SCHEMA as DOC_REPORT_SCHEMA, Report as DocReport,
    };
    use pitlord_policy::snapshotdiff;
    use pitlord_policy::{
        AREA_ANALYSIS_SCHEMA_V1, AreaAnalysis, AreaAnalysisSummary, AreaDependency, AreaStatistics,
        Diagnostic, Evidence, Expectation, EXTERNAL_AREA, OwnershipStatistics, REPORT_SCHEMA_V1,
        Report, Summary,
    };
    use serde_json::Value;

    use super::*;

    #[test]
    fn check_text_includes_diagnostic_evidence_and_summary() {
        let report = Report {
            schema: REPORT_SCHEMA_V1.to_owned(),
            snapshot: "snap".to_owned(),
            policy_source: "pitlord.json".to_owned(),
            diagnostics: vec![Diagnostic {
                rule_id: "api-must-not-access-storage".to_owned(),
                message: "api must not access storage".to_owned(),
                severity: "error".to_owned(),
                evidence: vec![Evidence {
                    issue: "forbidden_dependency".to_owned(),
                    source: Node {
                        name: "CreateUser".to_owned(),
                        path: "api/handler.go".to_owned(),
                        span: Some(Span {
                            path: "api/handler.go".to_owned(),
                            start_line: 12,
                            start_column: 1,
                            end_line: 0,
                            end_column: 0,
                        }),
                        ..Node::default()
                    },
                    relation: "calls".to_owned(),
                    target: Some(Node {
                        name: "InsertUser".to_owned(),
                        path: "storage/users.go".to_owned(),
                        ..Node::default()
                    }),
                    ..Evidence::default()
                }],
            }],
            summary: Summary {
                rules_checked: 1,
                source_nodes_scanned: 1,
                relationships_scanned: 1,
                errors: 1,
                warnings: 0,
                suppressed_evidence: 2,
            },
            expectation: Some(Expectation {
                missing_ids: vec!["expected-missing".to_owned()],
                unexpected_ids: vec!["api-must-not-access-storage".to_owned()],
                matched: false,
                ..Expectation::default()
            }),
        };

        let mut out = Vec::new();
        write_check_text(&mut out, &report).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("ERROR api-must-not-access-storage: api must not access storage"));
        assert!(text.contains("api/handler.go:12:1 CreateUser --calls--> InsertUser"));
        assert!(text.contains("Pitlord: 1 errors, 0 warnings (1 rules, 1 source nodes, 1 relationships)."));
        assert!(text.contains("Pitlord: suppressed 2 baseline finding(s)."));
        assert!(text.contains("Missing expected diagnostics: expected-missing"));
        assert!(text.contains("Unexpected diagnostics: api-must-not-access-storage"));
    }

    #[test]
    fn check_text_includes_area_cycle_and_ownership() {
        let report = Report {
            diagnostics: vec![
                Diagnostic {
                    rule_id: "no-area-cycles".to_owned(),
                    message: "areas must not cycle".to_owned(),
                    severity: "error".to_owned(),
                    evidence: vec![Evidence {
                        issue: "area_cycle".to_owned(),
                        source: Node {
                            name: "A".to_owned(),
                            path: "src/a/a.go".to_owned(),
                            ..Node::default()
                        },
                        relation: "calls".to_owned(),
                        target: Some(Node {
                            name: "B".to_owned(),
                            path: "src/b/b.go".to_owned(),
                            ..Node::default()
                        }),
                        areas: vec!["a".to_owned(), "b".to_owned()],
                        source_area: "a".to_owned(),
                        target_area: "b".to_owned(),
                    }],
                },
                Diagnostic {
                    rule_id: "source-ownership".to_owned(),
                    message: "source files need one owner".to_owned(),
                    severity: "warning".to_owned(),
                    evidence: vec![
                        Evidence {
                            issue: "unowned".to_owned(),
                            source: Node {
                                name: "shared.go".to_owned(),
                                path: "src/shared.go".to_owned(),
                                ..Node::default()
                            },
                            ..Evidence::default()
                        },
                        Evidence {
                            issue: "multiple_owners".to_owned(),
                            source: Node {
                                name: "api.go".to_owned(),
                                path: "src/api/api.go".to_owned(),
                                ..Node::default()
                            },
                            areas: vec!["api".to_owned(), "root".to_owned()],
                            ..Evidence::default()
                        },
                    ],
                },
            ],
            summary: Summary {
                rules_checked: 2,
                source_nodes_scanned: 3,
                relationships_scanned: 1,
                errors: 1,
                warnings: 1,
                suppressed_evidence: 0,
            },
            ..Report::default()
        };

        let mut out = Vec::new();
        write_check_text(&mut out, &report).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("src/a/a.go A [a] --calls--> B [b] closes cycle among a, b"));
        assert!(text.contains("src/shared.go shared.go has no declared owner"));
        assert!(text.contains("src/api/api.go api.go matches multiple owners: api, root"));
    }

    #[test]
    fn check_json_and_sarif_preserve_schema_fingerprints_and_zero_omission() {
        let report = Report {
            schema: REPORT_SCHEMA_V1.to_owned(),
            snapshot: "snapshot".to_owned(),
            policy_source: "pitlord.json".to_owned(),
            diagnostics: vec![
                Diagnostic {
                    rule_id: "api-must-not-access-storage".to_owned(),
                    message: "api must not access storage".to_owned(),
                    severity: "error".to_owned(),
                    evidence: vec![Evidence {
                        issue: "forbidden_dependency".to_owned(),
                        source: Node {
                            identity: "source".to_owned(),
                            path: "api/create.go".to_owned(),
                            name: "Create".to_owned(),
                            span: Some(Span {
                                path: "api/create.go".to_owned(),
                                start_line: 7,
                                start_column: 2,
                                end_line: 0,
                                end_column: 0,
                            }),
                            ..Node::default()
                        },
                        relation: "calls".to_owned(),
                        target: Some(Node {
                            identity: "target".to_owned(),
                            path: "storage/write.go".to_owned(),
                            name: "Write".to_owned(),
                            ..Node::default()
                        }),
                        source_area: "api".to_owned(),
                        target_area: "storage".to_owned(),
                        ..Evidence::default()
                    }],
                },
                Diagnostic {
                    rule_id: "warn-rule".to_owned(),
                    message: "advisory".to_owned(),
                    severity: "warning".to_owned(),
                    evidence: vec![Evidence {
                        issue: "unowned".to_owned(),
                        source: Node {
                            identity: "unowned-id".to_owned(),
                            path: "misc/util.go".to_owned(),
                            name: "Util".to_owned(),
                            ..Node::default()
                        },
                        ..Evidence::default()
                    }],
                },
            ],
            ..Report::default()
        };

        let mut json_out = Vec::new();
        write_check_json(&mut json_out, &report).unwrap();
        let json_str = String::from_utf8(json_out).unwrap();
        assert!(json_str.ends_with('\n'));
        let json_val: Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(json_val["schema"], "pitlord.report.v1");

        let mut sarif_out = Vec::new();
        write_check_sarif(&mut sarif_out, &report, "0.2.0-test").unwrap();
        let sarif_str = String::from_utf8(sarif_out).unwrap();
        assert!(sarif_str.ends_with('\n'));
        let sarif: Value = serde_json::from_str(&sarif_str).unwrap();

        assert_eq!(sarif["version"], "2.1.0");
        assert_eq!(
            sarif["$schema"],
            "https://json.schemastore.org/sarif-2.1.0.json"
        );
        let run = &sarif["runs"][0];
        assert_eq!(run["tool"]["driver"]["name"], "Pitlord");
        assert_eq!(run["tool"]["driver"]["version"], "0.2.0-test");
        let rules = run["tool"]["driver"]["rules"].as_array().unwrap();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0]["id"], "api-must-not-access-storage");
        assert_eq!(rules[0]["defaultConfiguration"]["level"], "error");
        assert_eq!(rules[1]["id"], "warn-rule");
        assert_eq!(rules[1]["defaultConfiguration"]["level"], "warning");

        let results = run["results"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        let r0 = &results[0];
        assert_eq!(r0["ruleId"], "api-must-not-access-storage");
        assert_eq!(r0["level"], "error");
        let fp = r0["partialFingerprints"]["pitlordEvidenceFingerprint/v1"]
            .as_str()
            .unwrap();
        assert!(fp.starts_with("sha256:"));
        assert_eq!(fp.len(), 71);

        // Source location omits id=0, includes region with zero-omitted endLine/endColumn
        let loc0 = &r0["locations"][0];
        assert!(loc0.get("id").is_none());
        let region0 = &loc0["physicalLocation"]["region"];
        assert_eq!(region0["startLine"], 7);
        assert_eq!(region0["startColumn"], 2);
        assert!(region0.get("endLine").is_none());
        assert!(region0.get("endColumn").is_none());

        // Related location emits id=1
        let rel0 = &r0["relatedLocations"][0];
        assert_eq!(rel0["id"], 1);
        assert_eq!(rel0["message"]["text"], "dependency target");

        assert_eq!(r0["properties"]["issue"], "forbidden_dependency");
        assert_eq!(r0["properties"]["relation"], "calls");
        assert_eq!(r0["properties"]["sourceArea"], "api");
        assert_eq!(r0["properties"]["targetArea"], "storage");

        assert_eq!(run["properties"]["snapshot"], "snapshot");
        assert_eq!(run["properties"]["policySource"], "pitlord.json");
        assert_eq!(run["properties"]["suppressedEvidence"], 0);
    }

    #[test]
    fn diff_renderers_cover_text_json_and_introduced_sarif() {
        let persistent = Evidence {
            issue: "unowned".to_owned(),
            source: Node {
                identity: "persistent".to_owned(),
                path: "src/persistent.go".to_owned(),
                ..Node::default()
            },
            ..Evidence::default()
        };
        let resolved = Evidence {
            issue: "unowned".to_owned(),
            source: Node {
                identity: "resolved".to_owned(),
                path: "src/resolved.go".to_owned(),
                ..Node::default()
            },
            ..Evidence::default()
        };
        let introduced = Evidence {
            issue: "unowned".to_owned(),
            source: Node {
                identity: "introduced".to_owned(),
                path: "src/introduced.go".to_owned(),
                ..Node::default()
            },
            ..Evidence::default()
        };
        let before = vec![Diagnostic {
            rule_id: "ownership".to_owned(),
            message: "ownership".to_owned(),
            severity: "error".to_owned(),
            evidence: vec![persistent.clone(), resolved],
        }];
        let after = vec![Diagnostic {
            rule_id: "ownership".to_owned(),
            message: "ownership".to_owned(),
            severity: "error".to_owned(),
            evidence: vec![persistent, introduced],
        }];

        let diff = snapshotdiff::compare("pitlord.json", "before", "after", &before, &after);

        let mut text_out = Vec::new();
        write_diff_text(&mut text_out, &diff).unwrap();
        let text = String::from_utf8(text_out).unwrap();
        assert!(text.contains("Pitlord snapshot diff: 1 introduced, 1 resolved, 1 persistent finding(s)."));
        assert!(text.contains("\nIntroduced:\n"));
        assert!(text.contains("src/introduced.go"));
        assert!(text.contains("\nResolved:\n"));
        assert!(text.contains("src/resolved.go"));

        let mut json_out = Vec::new();
        write_diff_json(&mut json_out, &diff).unwrap();
        let json_val: Value = serde_json::from_slice(&json_out).unwrap();
        assert_eq!(json_val["schema"], "pitlord.snapshot-diff.v1");
        assert_eq!(json_val["summary"]["introduced"], 1);

        let mut sarif_out = Vec::new();
        write_diff_sarif(&mut sarif_out, &diff, "0.2.0").unwrap();
        let sarif: Value = serde_json::from_slice(&sarif_out).unwrap();
        let results = sarif["runs"][0]["results"].as_array().unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
            "src/introduced.go"
        );
    }

    #[test]
    fn scan_renderers_cover_empty_and_populated_text_json_sarif() {
        let empty = ScanResult {
            schema: SCAN_SCHEMA.to_owned(),
            scope: Scope {
                kind: "repository".to_owned(),
                path: ".".to_owned(),
                ..Scope::default()
            },
            findings: Vec::new(),
            summary: ScanSummary::default(),
        };

        let mut empty_text = Vec::new();
        write_scan_text(&mut empty_text, &empty).unwrap();
        assert_eq!(
            String::from_utf8(empty_text).unwrap(),
            "Pitlord scan: no findings in ..\n"
        );

        let mut empty_json = Vec::new();
        write_scan_json(&mut empty_json, &empty).unwrap();
        let empty_json_str = String::from_utf8(empty_json).unwrap();
        assert!(empty_json_str.contains("\"findings\": []"));
        assert!(empty_json_str.contains("\"schema\": \"pitlord.scan.v1\""));

        let populated = ScanResult {
            schema: SCAN_SCHEMA.to_owned(),
            scope: Scope {
                kind: "repository".to_owned(),
                path: ".".to_owned(),
                ..Scope::default()
            },
            findings: vec![ScanFinding {
                id: "rust-lints:1234abcd".to_owned(),
                rule_id: "needless-clone".to_owned(),
                analyzer: "rust-lints".to_owned(),
                detector: "rust-lints".to_owned(),
                language: "rust".to_owned(),
                category: "performance".to_owned(),
                disposition: Disposition::Advisory,
                severity: Severity::Warning,
                scope: Scope {
                    kind: "file".to_owned(),
                    path: "src/lib.rs".to_owned(),
                    ..Scope::default()
                },
                location: Some(SourceSpan {
                    path: "src/lib.rs".to_owned(),
                    start_line: 7,
                    start_column: 3,
                    end_line: 0,
                    end_column: 0,
                }),
                summary: "Clone is unnecessary".to_owned(),
                rationale: "Moves avoid extra allocation".to_owned(),
                evidence: vec![ScanEvidence {
                    kind: "ast".to_owned(),
                    message: "value is unused after clone".to_owned(),
                }],
                required_outcome: "Remove redundant clone".to_owned(),
                recommended_action: "Pass value by move".to_owned(),
                suggested_fix: Some(SuggestedFix {
                    message: "remove the clone".to_owned(),
                    applicability: Applicability::Machine,
                    edits: Vec::new(),
                }),
            }],
            summary: ScanSummary {
                finding_count: 1,
                advisory: 1,
                warnings: 1,
                ..ScanSummary::default()
            },
        };

        let mut text_out = Vec::new();
        write_scan_text(&mut text_out, &populated).unwrap();
        let text = String::from_utf8(text_out).unwrap();
        assert!(text.contains("WARNING ADVISORY needless-clone: Clone is unnecessary"));
        assert!(text.contains("  Location: src/lib.rs:7:3"));
        assert!(text.contains("  Why: Moves avoid extra allocation"));
        assert!(text.contains("  Evidence: value is unused after clone"));
        assert!(text.contains("  Fix (machine-applicable): remove the clone"));
        assert!(text.contains("Pitlord scan: 1 findings (0 guard, 1 advisory; 0 critical, 0 high, 1 warnings, 0 info)."));

        let mut sarif_out = Vec::new();
        write_scan_sarif(&mut sarif_out, &populated, "0.2.0").unwrap();
        let sarif: Value = serde_json::from_slice(&sarif_out).unwrap();
        assert_eq!(sarif["version"], "2.1.0");
        let r0 = &sarif["runs"][0]["results"][0];
        assert_eq!(r0["ruleId"], "needless-clone");
        assert_eq!(r0["level"], "warning");
        assert_eq!(
            r0["partialFingerprints"]["pitlordFindingId/v1"],
            "rust-lints:1234abcd"
        );
        assert!(r0["locations"][0]["physicalLocation"]["region"].get("endLine").is_none());
    }

    #[test]
    fn analyze_renderers_cover_text_json_and_dot() {
        let mut api_kinds = BTreeMap::new();
        api_kinds.insert("file".to_owned(), 1);
        api_kinds.insert("function".to_owned(), 3);

        let mut storage_kinds = BTreeMap::new();
        storage_kinds.insert("file".to_owned(), 1);
        storage_kinds.insert("function".to_owned(), 1);

        let mut calls_rel = BTreeMap::new();
        calls_rel.insert("calls".to_owned(), 5);

        let mut imports_rel = BTreeMap::new();
        imports_rel.insert("imports".to_owned(), 1);

        let analysis = AreaAnalysis {
            schema: AREA_ANALYSIS_SCHEMA_V1.to_owned(),
            scope_paths: vec!["src".to_owned()],
            areas: vec![
                AreaStatistics {
                    id: "api".to_owned(),
                    node_count: 4,
                    kind_counts: api_kinds,
                    internal_relationships: 2,
                },
                AreaStatistics {
                    id: "storage".to_owned(),
                    node_count: 2,
                    kind_counts: storage_kinds,
                    internal_relationships: 0,
                },
            ],
            ownership: OwnershipStatistics {
                checked_nodes: 3,
                owned_nodes: 2,
                unowned_nodes: 1,
                overlapping_nodes: 0,
                ..OwnershipStatistics::default()
            },
            dependencies: vec![
                AreaDependency {
                    source_area: "api".to_owned(),
                    target_area: "storage".to_owned(),
                    edge_count: 5,
                    relation_counts: calls_rel,
                    representative: Evidence {
                        issue: "area_dependency".to_owned(),
                        source: Node {
                            name: "Create".to_owned(),
                            path: "api/create.go".to_owned(),
                            ..Node::default()
                        },
                        relation: "calls".to_owned(),
                        target: Some(Node {
                            name: "Write".to_owned(),
                            path: "storage/store.go".to_owned(),
                            ..Node::default()
                        }),
                        source_area: "api".to_owned(),
                        target_area: "storage".to_owned(),
                        ..Evidence::default()
                    },
                },
                AreaDependency {
                    source_area: "api".to_owned(),
                    target_area: EXTERNAL_AREA.to_owned(),
                    edge_count: 1,
                    relation_counts: imports_rel,
                    representative: Evidence {
                        issue: "area_dependency".to_owned(),
                        source: Node {
                            name: "Create".to_owned(),
                            path: "api/create.go".to_owned(),
                            ..Node::default()
                        },
                        relation: "imports".to_owned(),
                        target: Some(Node {
                            name: "fmt".to_owned(),
                            path: "fmt".to_owned(),
                            ..Node::default()
                        }),
                        source_area: "api".to_owned(),
                        target_area: EXTERNAL_AREA.to_owned(),
                        ..Evidence::default()
                    },
                },
            ],
            cycles: vec![vec!["api".to_owned(), "storage".to_owned()]],
            summary: AreaAnalysisSummary {
                area_count: 2,
                dependency_count: 2,
                cycle_count: 1,
                ..AreaAnalysisSummary::default()
            },
        };

        let mut text_out = Vec::new();
        write_area_analysis_text(&mut text_out, &analysis).unwrap();
        let text = String::from_utf8(text_out).unwrap();
        assert!(text.contains("2 areas, 2 cross-area/external dependencies, 1 cycle(s)."));
        assert!(text.contains("api -> storage: 5 edges (calls=5)"));
        assert!(text.contains("api <-> storage"));

        let mut json_out = Vec::new();
        write_area_analysis_json(&mut json_out, &analysis).unwrap();
        let json_str = String::from_utf8(json_out).unwrap();
        assert!(json_str.contains("\"<external>\""));
        let json_val: Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(json_val["schema"], "pitlord.area-analysis.v1");

        let mut dot_out = Vec::new();
        write_area_analysis_dot(&mut dot_out, &analysis).unwrap();
        let dot = String::from_utf8(dot_out).unwrap();
        assert!(dot.contains("digraph pitlord_architecture {"));
        assert!(dot.contains("external [label=\"external\", shape=box, style=dashed];"));
        assert!(dot.contains("\"api\" -> \"storage\" [label=\"calls=5\", penwidth=3, color=red];"));
        assert!(dot.contains("\"api\" -> external [label=\"imports=1\", penwidth=1];"));
    }

    #[test]
    fn inspect_and_docs_renderers_cover_text_and_json() {
        let summary = ArchitectureSummary {
            path_prefix: "src".to_owned(),
            relations: vec!["calls".to_owned(), "imports".to_owned()],
            node_count: 10,
            internal_edge_count: 7,
            boundary_edge_count: 3,
            component_count: 2,
            community_count: 2,
            returned: 1,
            truncated: true,
            min_community_size: 2,
            excluded_node_count: 0,
            communities: vec![ArchitectureCommunity {
                community_id: 1,
                node_count: 5,
                edge_count: 4,
                relation_counts: std::collections::BTreeMap::new(),
                incoming_boundary_counts: std::collections::BTreeMap::new(),
                outgoing_boundary_counts: std::collections::BTreeMap::new(),
                kind_counts: std::collections::BTreeMap::new(),
                paths: vec![CommunityPath {
                    path: "api".to_owned(),
                    node_count: 5,
                }],
                representative_nodes: vec![Node {
                    name: "CreateUser".to_owned(),
                    path: "api/user.go".to_owned(),
                    ..Node::default()
                }],
            }],
        };

        let mut inspect_text = Vec::new();
        write_architecture_text(&mut inspect_text, &summary).unwrap();
        let text = String::from_utf8(inspect_text).unwrap();
        assert!(text.contains(
            "Architecture: 10 nodes, 7 internal edges, 3 boundary edges, 2 communities (1 returned)."
        ));
        assert!(text.contains("Path prefix: src"));
        assert!(text.contains("Relations: calls, imports"));
        assert!(text.contains("Paths: api (5)"));
        assert!(text.contains("Representatives: CreateUser [api/user.go]"));
        assert!(text.contains("Result truncated; increase --limit to inspect more communities."));

        let mut inspect_json = Vec::new();
        write_architecture_json(&mut inspect_json, &summary).unwrap();
        let inspect_val: Value = serde_json::from_slice(&inspect_json).unwrap();
        assert_eq!(inspect_val["node_count"], 10);

        let doc_report = DocReport {
            schema: DOC_REPORT_SCHEMA.to_owned(),
            changed_from: "HEAD~1".to_owned(),
            code_files: 3,
            mapped_code_files: 2,
            changed_code: 2,
            changed_docs: 0,
            findings: vec![
                DocFinding {
                    code: FINDING_MISSING_CODEMAP.to_owned(),
                    code_path: "src/new.rs".to_owned(),
                    documents: Vec::new(),
                },
                DocFinding {
                    code: FINDING_DOCUMENTATION_NOT_CHANGED.to_owned(),
                    code_path: "src/lib.rs".to_owned(),
                    documents: vec!["README.md".to_owned()],
                },
            ],
        };

        let mut doc_text = Vec::new();
        write_docs_text(&mut doc_text, &doc_report).unwrap();
        let doc_str = String::from_utf8(doc_text).unwrap();
        assert!(doc_str.contains("documentation guard: FAIL"));
        assert!(doc_str.contains("- src/new.rs: no codemap ownership"));
        assert!(doc_str.contains("- src/lib.rs: change requires one of [README.md]"));

        let mut doc_json = Vec::new();
        write_docs_json(&mut doc_json, &doc_report).unwrap();
        let doc_val: Value = serde_json::from_slice(&doc_json).unwrap();
        assert_eq!(doc_val["schema"], "pitlord.documentation-guard.v1");
    }
}
