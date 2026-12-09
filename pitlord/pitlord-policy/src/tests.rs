use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pitlord_core::{
    ArchitectureSummary, Graph, GraphSource, InspectOptions, LoadOptions, Node, PitlordError,
    Relationship, Span,
};

use crate::area_cycles::area_evidence_sort_key;
use crate::baseline::{BASELINE_VERSION, BaselineDocument, BaselineEntry};
use crate::filesystem::{IGNORED_REPOSITORY_DIRS, repository_entries_for_document};
use crate::match_rules::{matches_glob, matches_kind};
use crate::model::{
    Area, AreaAnalysisOptions, Diagnostic, Document, EXTERNAL_AREA, Evidence,
    RULE_FORBID_AREA_CYCLES, RULE_FORBID_CONTENT, RULE_FORBID_DEPENDENCY, RULE_FORBID_PATH,
    RULE_REQUIRE_CONTENT, RULE_REQUIRE_OWNERSHIP, RULE_REQUIRE_PATH, Rule, VERSION,
};
use crate::schema::schema_bytes;
use crate::validate::validate_repo_glob;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pitlord-policy-test-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn join(&self, rel: &str) -> PathBuf {
        let mut out = self.path.clone();
        for part in rel.split('/') {
            if !part.is_empty() {
                out.push(part);
            }
        }
        out
    }

    fn write_file(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let full = self.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(&full, bytes).expect("write test file");
        full
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct MockGraphSource {
    graph: Graph,
    fail_if_called: bool,
}

impl GraphSource for MockGraphSource {
    fn load_graph_with_options(
        &self,
        _snapshot: &Path,
        _options: &LoadOptions,
    ) -> Result<Graph, PitlordError> {
        if self.fail_if_called {
            return Err(PitlordError::arcana("GraphSource should not be called"));
        }
        Ok(self.graph.clone())
    }

    fn resolve_qualified(&self, _snapshot: &Path, _qualified: &str) -> Result<Vec<Node>, PitlordError> {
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

fn make_node(id: u32, kind: &str, path: &str, name: &str, line: Option<u32>) -> Node {
    Node {
        node_id: id,
        key: format!("k{id}"),
        identity: String::new(),
        kind: kind.to_owned(),
        path: path.to_owned(),
        name: name.to_owned(),
        span: line.map(|l| Span {
            path: path.to_owned(),
            start_line: l,
            start_column: 1,
            end_line: l,
            end_column: 5,
        }),
    }
}

#[test]
fn embedded_schemas_are_valid_and_match_originals() {
    let policy_raw = schema_bytes("policy").expect("policy schema");
    let baseline_raw = schema_bytes("baseline").expect("baseline schema");

    let policy_json: serde_json::Value = serde_json::from_slice(policy_raw).expect("valid json");
    let baseline_json: serde_json::Value =
        serde_json::from_slice(baseline_raw).expect("valid json");

    assert_eq!(
        policy_json.get("$schema").and_then(|v| v.as_str()),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    assert_eq!(
        baseline_json.get("$schema").and_then(|v| v.as_str()),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    assert_eq!(
        policy_json.get("$id").and_then(|v| v.as_str()),
        Some("https://warlock-toolchain.local/pitlord/policy-v1.schema.json")
    );
    assert_eq!(
        baseline_json.get("$id").and_then(|v| v.as_str()),
        Some("https://warlock-toolchain.local/pitlord/baseline-v1.schema.json")
    );

    let err = schema_bytes("unknown").unwrap_err().to_string();
    assert!(err.contains("unsupported schema kind \"unknown\""));
}

#[test]
fn load_flattens_dedupes_includes_and_detects_cycles() {
    let dir = TempDir::new("load-includes");
    let shared = dir.write_file(
        "shared.json",
        br#"{
          "version": 1,
          "areas": [{"id": "core", "paths": ["core"]}],
          "rules": [{"id": "r-shared", "from_paths": ["a"], "to_paths": ["b"]}]
        }"#,
    );
    assert!(shared.exists());

    dir.write_file(
        "child.json",
        br#"{
          "version": 1,
          "includes": ["./shared.json"],
          "rules": [{"id": "r-child", "from_paths": ["c"], "to_paths": ["d"]}]
        }"#,
    );
    let root = dir.write_file(
        "root.json",
        br#"{
          "version": 1,
          "includes": ["child.json", "shared.json"],
          "rules": [{"id": "r-root", "from_paths": ["e"], "to_paths": ["f"]}]
        }"#,
    );

    let doc = crate::load(&root).expect("load nested includes");
    assert!(doc.includes.is_empty());
    assert_eq!(doc.areas.len(), 1);
    assert_eq!(doc.rules.len(), 3);
    assert_eq!(doc.rules[0].id, "r-shared");
    assert_eq!(doc.rules[1].id, "r-child");
    assert_eq!(doc.rules[2].id, "r-root");

    let written = dir.join("written.json");
    crate::write(&written, &doc).expect("write policy");
    let reloaded = crate::load(&written).expect("reload written policy");
    assert_eq!(reloaded, doc);

    // Cycle detection
    let cyc_a = dir.write_file(
        "cyc_a.json",
        br#"{"version": 1, "includes": ["cyc_b.json"], "rules": []}"#,
    );
    dir.write_file(
        "cyc_b.json",
        br#"{"version": 1, "includes": ["cyc_a.json"], "rules": []}"#,
    );
    let err = crate::load(&cyc_a).unwrap_err().to_string();
    assert!(err.contains("policy include cycle:"), "got: {err}");

    // Duplicate rule across includes
    dir.write_file(
        "dup_inc.json",
        br#"{"version": 1, "rules": [{"id": "dup", "from_paths": ["a"], "to_paths": ["b"]}]}"#,
    );
    let dup_root = dir.write_file(
        "dup_root.json",
        br#"{"version": 1, "includes": ["dup_inc.json"], "rules": [{"id": "dup", "from_paths": ["c"], "to_paths": ["d"]}]}"#,
    );
    let err = crate::load(&dup_root).unwrap_err().to_string();
    assert!(err.contains("duplicate rule id \"dup\""), "got: {err}");
}

#[test]
fn load_rejects_unknown_fields_strictly() {
    let dir = TempDir::new("unknown-field");
    let bad = dir.write_file(
        "bad.json",
        br#"{
          "version": 1,
          "extra_root": true,
          "rules": [{"id": "r1", "from_paths": ["a"], "to_paths": ["b"]}]
        }"#,
    );
    let err = crate::load(&bad).unwrap_err().to_string();
    assert!(err.contains("decode policy"), "got: {err}");
    assert!(err.contains("unknown field"), "got: {err}");

    let bad_rule = dir.write_file(
        "bad_rule.json",
        br#"{
          "version": 1,
          "rules": [{"id": "r1", "from_paths": ["a"], "to_paths": ["b"], "bogus": 1}]
        }"#,
    );
    let err = crate::load(&bad_rule).unwrap_err().to_string();
    assert!(err.contains("unknown field"), "got: {err}");
}

#[test]
fn loads_repo_tools_pitlord_policy_json() {
    let policy_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tools")
        .join("pitlord")
        .join("policy.json");
    let doc = crate::load(&policy_path).expect("tools/pitlord/policy.json must load cleanly");
    assert_eq!(doc.version, VERSION);
    assert_eq!(doc.rules.len(), 17);
    assert!(!crate::requires_graph(&doc));
    assert!(crate::requires_repository(&doc));
}

#[test]
fn validate_rules_and_defaults() {
    // Unknown area ref
    let mut doc = Document {
        version: 1,
        areas: vec![Area {
            id: "api".to_owned(),
            paths: vec!["api".to_owned()],
            ..Area::default()
        }],
        rules: vec![Rule {
            id: "r1".to_owned(),
            from_areas: vec!["missing".to_owned()],
            to_areas: vec!["api".to_owned()],
            ..Rule::default()
        }],
        ..Document::default()
    };
    let err = doc.normalize_and_validate().unwrap_err().to_string();
    assert!(err.contains("references unknown area \"missing\""), "got: {err}");

    // No-op ownership
    let mut noop_own = Document {
        version: 1,
        areas: vec![Area {
            id: "api".to_owned(),
            paths: vec!["api".to_owned()],
            ..Area::default()
        }],
        rules: vec![Rule {
            id: "own".to_owned(),
            rule_type: RULE_REQUIRE_OWNERSHIP.to_owned(),
            scope_paths: vec![".".to_owned()],
            allow_unowned: true,
            allow_overlaps: true,
            ..Rule::default()
        }],
        ..Document::default()
    };
    let err = noop_own.normalize_and_validate().unwrap_err().to_string();
    assert!(err.contains("would enforce nothing"), "got: {err}");

    // Default forbid_area_cycles areas & relations
    let mut cyc = Document {
        version: 0,
        areas: vec![
            Area {
                id: "b".to_owned(),
                paths: vec!["b".to_owned()],
                ..Area::default()
            },
            Area {
                id: "a".to_owned(),
                paths: vec!["a".to_owned()],
                ..Area::default()
            },
        ],
        rules: vec![Rule {
            id: "cyc".to_owned(),
            rule_type: RULE_FORBID_AREA_CYCLES.to_owned(),
            ..Rule::default()
        }],
        ..Document::default()
    };
    cyc.normalize_and_validate().expect("valid cycle rule");
    assert_eq!(cyc.version, 1);
    assert_eq!(cyc.rules[0].areas, vec!["a", "b"]);
    assert!(cyc.rules[0].relations.iter().any(|r| r == "depends-on"));

    // Content pattern validation & glob validation
    assert!(validate_repo_glob("/etc/passwd").is_err());
    assert!(validate_repo_glob("C:/Windows/win.ini").is_err());
    assert!(validate_repo_glob("../escape").is_err());
    assert!(validate_repo_glob("src/[unclosed").is_err());
    assert!(validate_repo_glob("src/[]").is_err());
    assert!(validate_repo_glob("src/**/*.rs").is_ok());

    let mut bad_content = Document {
        version: 1,
        rules: vec![Rule {
            id: "c1".to_owned(),
            rule_type: RULE_FORBID_CONTENT.to_owned(),
            include_paths: vec!["src/**".to_owned()],
            literal: "x".to_owned(),
            pattern_type: "literal".to_owned(),
            ..Rule::default()
        }],
        ..Document::default()
    };
    let err = bad_content.normalize_and_validate().unwrap_err().to_string();
    assert!(err.contains("cannot combine pattern_type"), "got: {err}");
}

#[test]
fn evaluate_forbid_dependency_ownership_and_area_cycles() {
    let api_node = make_node(1, "file", "api/handler.rs", "handler.rs", Some(10));
    let svc_node = make_node(2, "file", "service/auth.rs", "auth.rs", Some(5));
    let sto_node = make_node(3, "file", "storage/db.rs", "db.rs", Some(2));
    let unowned = make_node(4, "file", "misc/util.rs", "util.rs", None);
    let overlap = make_node(5, "file", "api/shared.rs", "shared.rs", None);
    let ignored_sym = make_node(6, "function", "misc/fn.rs", "fn", None);

    let mut outgoing = BTreeMap::new();
    outgoing.insert(
        1,
        vec![
            Relationship {
                relation: "calls".to_owned(),
                node: svc_node.clone(),
            },
            Relationship {
                relation: "imports".to_owned(),
                node: sto_node.clone(),
            },
        ],
    );
    outgoing.insert(
        2,
        vec![Relationship {
            relation: "calls".to_owned(),
            node: sto_node.clone(),
        }],
    );
    outgoing.insert(
        3,
        vec![Relationship {
            relation: "calls".to_owned(),
            node: api_node.clone(),
        }],
    );

    let graph = Graph {
        sources: vec![
            api_node.clone(),
            svc_node.clone(),
            sto_node.clone(),
            unowned.clone(),
            overlap.clone(),
            ignored_sym,
        ],
        outgoing,
        relationships: 4,
    };

    let mut doc = Document {
        version: 1,
        areas: vec![
            Area {
                id: "api".to_owned(),
                paths: vec!["api".to_owned()],
                ..Area::default()
            },
            Area {
                id: "service".to_owned(),
                paths: vec!["service".to_owned()],
                ..Area::default()
            },
            Area {
                id: "storage".to_owned(),
                paths: vec!["storage".to_owned()],
                ..Area::default()
            },
            Area {
                id: "shared".to_owned(),
                paths: vec!["api/shared.rs".to_owned()],
                ..Area::default()
            },
        ],
        rules: vec![
            Rule {
                id: "api-no-storage".to_owned(),
                rule_type: RULE_FORBID_DEPENDENCY.to_owned(),
                from_areas: vec!["api".to_owned()],
                to_areas: vec!["storage".to_owned()],
                relations: vec!["imports".to_owned()],
                ..Rule::default()
            },
            Rule {
                id: "own-files".to_owned(),
                rule_type: RULE_REQUIRE_OWNERSHIP.to_owned(),
                scope_paths: vec![".".to_owned()],
                ..Rule::default()
            },
            Rule {
                id: "no-cycles".to_owned(),
                rule_type: RULE_FORBID_AREA_CYCLES.to_owned(),
                areas: vec![
                    "api".to_owned(),
                    "service".to_owned(),
                    "storage".to_owned(),
                ],
                relations: vec!["calls".to_owned(), "imports".to_owned()],
                ..Rule::default()
            },
        ],
        ..Document::default()
    };
    doc.normalize_and_validate().expect("valid policy");
    assert!(crate::requires_graph(&doc));
    assert!(!crate::requires_repository(&doc));
    assert_eq!(
        crate::relationship_source_prefixes(&doc),
        vec!["api", "service", "storage"]
    );

    let diags = crate::evaluate(&doc, &graph, Path::new("."));
    assert_eq!(diags.len(), 3);
    assert_eq!(diags[0].rule_id, "api-no-storage");
    assert_eq!(diags[0].evidence.len(), 1);
    assert_eq!(diags[0].evidence[0].issue, "forbidden_dependency");

    assert_eq!(diags[1].rule_id, "no-cycles");
    assert_eq!(diags[1].evidence.len(), 4); // api->service, api->storage, service->storage, storage->api
    assert_eq!(
        diags[1].evidence[0].areas,
        vec!["api", "service", "storage"]
    );

    assert_eq!(diags[2].rule_id, "own-files");
    assert_eq!(diags[2].evidence.len(), 2);
    assert_eq!(diags[2].evidence[0].issue, "multiple_owners");
    assert_eq!(diags[2].evidence[0].areas, vec!["api", "shared"]);
    assert_eq!(diags[2].evidence[1].issue, "unowned");
}

#[test]
fn area_evidence_sort_key_preserves_decimal_string_ordering() {
    let ev2 = Evidence {
        issue: "area_cycle".to_owned(),
        source: make_node(1, "file", "a.rs", "a", Some(2)),
        ..Evidence::default()
    };
    let ev10 = Evidence {
        issue: "area_cycle".to_owned(),
        source: make_node(2, "file", "a.rs", "a", Some(10)),
        ..Evidence::default()
    };
    assert!(area_evidence_sort_key(&ev10) < area_evidence_sort_key(&ev2));
}

#[test]
fn filesystem_rules_single_pass_non_utf8_trailing_newline_and_ignored_dirs() {
    let dir = TempDir::new("fs-rules");
    // Ignored dir should be skipped
    for ignored in IGNORED_REPOSITORY_DIRS {
        dir.write_file(&format!("{ignored}/secret.txt"), b"FORBIDDEN\n");
    }
    // Non-UTF-8 bytes + trailing newline + CRLF
    dir.write_file(
        "src/bin_data.rs",
        b"// ok\r\n// \xff\xfe BAD_TOKEN \x80\n",
    );
    dir.write_file("src/clean.rs", b"// clean\n");
    dir.write_file("src/empty_nl.txt", b"hello\n");
    dir.write_file("src/excluded/skip.rs", b"BAD_TOKEN\n");
    dir.write_file("docs/readme.md", b"# Title\n");
    dir.write_file("tmp/bad.tmp", b"x");

    let mut doc = Document {
        version: 1,
        rules: vec![
            Rule {
                id: "no-bad-token".to_owned(),
                rule_type: RULE_FORBID_CONTENT.to_owned(),
                include_paths: vec!["src/**".to_owned()],
                exclude_paths: vec!["src/excluded/**".to_owned()],
                regex: r"BAD_[A-Z]+".to_owned(),
                ..Rule::default()
            },
            Rule {
                id: "trailing-nl-empty-line".to_owned(),
                rule_type: RULE_FORBID_CONTENT.to_owned(),
                include_paths: vec!["src/empty_nl.txt".to_owned()],
                pattern: "^$".to_owned(),
                pattern_type: "regex".to_owned(),
                ..Rule::default()
            },
            Rule {
                id: "req-header".to_owned(),
                rule_type: RULE_REQUIRE_CONTENT.to_owned(),
                include_paths: vec!["src/*.rs".to_owned()],
                literal: "// license".to_owned(),
                ..Rule::default()
            },
            Rule {
                id: "req-missing-glob".to_owned(),
                rule_type: RULE_REQUIRE_CONTENT.to_owned(),
                include_paths: vec!["nonexistent/*.rs".to_owned()],
                literal: "anything".to_owned(),
                ..Rule::default()
            },
            Rule {
                id: "req-readme".to_owned(),
                rule_type: RULE_REQUIRE_PATH.to_owned(),
                path: "docs/*.md".to_owned(),
                ..Rule::default()
            },
            Rule {
                id: "req-missing-path".to_owned(),
                rule_type: RULE_REQUIRE_PATH.to_owned(),
                path: "LICENSE".to_owned(),
                ..Rule::default()
            },
            Rule {
                id: "no-tmp".to_owned(),
                rule_type: RULE_FORBID_PATH.to_owned(),
                path: "**/*.tmp".to_owned(),
                ..Rule::default()
            },
        ],
        ..Document::default()
    };
    doc.normalize_and_validate().expect("valid fs policy");

    // Check ignored dirs excluded from walk
    let entries = repository_entries_for_document(&dir.path, &doc);
    assert!(!entries.iter().any(|e| e.path.contains(".git")));
    assert!(!entries.iter().any(|e| e.path.contains("node_modules")));

    // Checker run should NOT invoke GraphSource for repo-only policy
    let policy_file = dir.write_file(
        "policy.json",
        serde_json::to_string_pretty(&doc).unwrap().as_bytes(),
    );
    let mock = MockGraphSource {
        graph: Graph::default(),
        fail_if_called: true,
    };
    let res = crate::checker::run(
        &crate::CheckRequest {
            repository: dir.path.clone(),
            snapshot: None,
            policy_path: Some(policy_file),
            homunculus_manifest: None,
        },
        &mock,
    )
    .expect("repo-only check succeeds without graph");
    assert_eq!(res.report.snapshot, "");

    let by_id: BTreeMap<&str, &Diagnostic> = res
        .report
        .diagnostics
        .iter()
        .map(|d| (d.rule_id.as_str(), d))
        .collect();
    assert!(!by_id.contains_key("req-readme"));
    assert_eq!(by_id["no-bad-token"].evidence.len(), 1);
    assert_eq!(
        by_id["no-bad-token"].evidence[0].source.path,
        "src/bin_data.rs"
    );
    assert_eq!(
        by_id["no-bad-token"].evidence[0]
            .source
            .span
            .as_ref()
            .unwrap()
            .start_line,
        2
    );
    assert_eq!(
        by_id["trailing-nl-empty-line"].evidence[0]
            .source
            .span
            .as_ref()
            .unwrap()
            .start_line,
        2
    );
    assert_eq!(by_id["req-header"].evidence.len(), 2);
    assert_eq!(by_id["req-missing-glob"].evidence.len(), 1);
    assert_eq!(
        by_id["req-missing-glob"].evidence[0].source.path,
        "nonexistent/*.rs"
    );
    assert_eq!(by_id["req-missing-path"].evidence[0].issue, "missing_path");
    assert_eq!(by_id["no-tmp"].evidence[0].source.path, "tmp/bad.tmp");

    assert!(matches_glob("a/b/c.rs", "**/*.rs"));
    assert!(matches_glob("c.rs", "**/*.rs"));
    assert!(!matches_glob("a/b/c.rs", "*.rs"));
    assert!(matches_kind("FILE ", &["file".to_owned()]));
}

#[test]
fn analyze_areas_computes_stats_external_and_cycles() {
    let n_api = make_node(1, "file", "api/a.rs", "a.rs", Some(1));
    let n_svc = make_node(2, "file", "svc/b.rs", "b.rs", Some(1));
    let n_ext = make_node(3, "external", "ext/c.rs", "c.rs", None);
    let n_unowned = make_node(4, "file", "other/u.rs", "u.rs", None);

    let mut outgoing = BTreeMap::new();
    outgoing.insert(
        1,
        vec![
            Relationship {
                relation: "calls".to_owned(),
                node: n_svc.clone(),
            },
            Relationship {
                relation: "imports".to_owned(),
                node: n_ext,
            },
        ],
    );
    outgoing.insert(
        2,
        vec![Relationship {
            relation: "calls".to_owned(),
            node: n_api.clone(),
        }],
    );

    let graph = Graph {
        sources: vec![n_api, n_svc, n_unowned],
        outgoing,
        relationships: 3,
    };

    let mut doc = Document {
        version: 1,
        areas: vec![
            Area {
                id: "svc".to_owned(),
                paths: vec!["svc".to_owned()],
                ..Area::default()
            },
            Area {
                id: "api".to_owned(),
                paths: vec!["api".to_owned()],
                ..Area::default()
            },
        ],
        rules: vec![Rule {
            id: "dummy".to_owned(),
            from_areas: vec!["api".to_owned()],
            to_areas: vec!["svc".to_owned()],
            ..Rule::default()
        }],
        ..Document::default()
    };
    doc.normalize_and_validate().unwrap();
    assert_eq!(crate::area_paths(&doc), vec!["api", "svc"]);

    let analysis = crate::analyze_areas(&doc, &graph, &AreaAnalysisOptions::default());
    assert_eq!(analysis.areas.len(), 2);
    assert_eq!(analysis.ownership.checked_nodes, 3);
    assert_eq!(analysis.ownership.owned_nodes, 2);
    assert_eq!(analysis.ownership.unowned_nodes, 1);
    assert_eq!(analysis.cycles, vec![vec!["api", "svc"]]);
    assert!(
        analysis
            .dependencies
            .iter()
            .any(|d| d.source_area == "api" && d.target_area == EXTERNAL_AREA)
    );
}

#[test]
fn homunculus_conversion_and_expectation_matching() {
    let dir = TempDir::new("homunculus");
    let manifest = dir.write_file(
        "manifest.json",
        br#"{
          "version": 1,
          "architecture": {
            "areas": ["./api", "storage"],
            "forbidden": ["api -> storage"]
          },
          "mutations": [
            {"expected_diagnostics": ["api-must-not-access-storage"]}
          ]
        }"#,
    );
    let (doc, expected) = crate::from_homunculus(&manifest).expect("valid homunculus");
    assert_eq!(doc.rules.len(), 1);
    assert_eq!(doc.rules[0].id, "api-must-not-access-storage");
    assert_eq!(expected, vec!["api-must-not-access-storage"]);

    let exp = crate::compare_expectation(
        Some(&expected),
        &[Diagnostic {
            rule_id: "api-must-not-access-storage".to_owned(),
            message: "m".to_owned(),
            severity: "error".to_owned(),
            evidence: Vec::new(),
        }],
    )
    .unwrap();
    assert!(exp.matched);

    let bad = dir.write_file(
        "bad.json",
        br#"{
          "version": 1,
          "architecture": {
            "areas": ["api"],
            "forbidden": ["api -> ghost"]
          }
        }"#,
    );
    let err = crate::from_homunculus(&bad).unwrap_err().to_string();
    assert!(err.contains("references unknown area \"ghost\""), "got: {err}");
}

#[test]
fn baseline_fingerprint_stability_and_apply_and_snapshotdiff() {
    let mut src_a = make_node(1, "file", "a/old.rs", "old.rs", Some(1));
    src_a.identity = "stable-id-1".to_owned();
    let tgt = make_node(2, "file", "b/tgt.rs", "tgt.rs", None);

    let ev1 = Evidence {
        issue: "forbidden_dependency".to_owned(),
        source: src_a.clone(),
        relation: "calls".to_owned(),
        target: Some(tgt.clone()),
        areas: vec!["b".to_owned(), "a".to_owned()],
        ..Evidence::default()
    };
    let fp1 = crate::baseline::fingerprint("rule-1", &ev1);
    assert!(fp1.starts_with("sha256:"));
    assert_eq!(fp1.len(), 71);

    // Renaming path preserves fingerprint when identity is set
    let mut ev1_renamed = ev1.clone();
    ev1_renamed.source.path = "a/new.rs".to_owned();
    ev1_renamed.areas = vec!["a".to_owned(), "b".to_owned()];
    assert_eq!(fp1, crate::baseline::fingerprint("rule-1", &ev1_renamed));

    let ev2 = Evidence {
        issue: "unowned".to_owned(),
        source: make_node(3, "file", "c/u.rs", "u.rs", None),
        ..Evidence::default()
    };

    let before = vec![Diagnostic {
        rule_id: "rule-1".to_owned(),
        message: "m1".to_owned(),
        severity: "error".to_owned(),
        evidence: vec![ev1.clone(), ev2.clone()],
    }];
    let mut baseline_doc = crate::baseline::build(&before[..1]);
    assert_eq!(baseline_doc.version, BASELINE_VERSION);
    assert_eq!(baseline_doc.entries.len(), 2);

    // Save + reload baseline
    let dir = TempDir::new("baseline");
    let bl_path = dir.join("pitlord.baseline.json");
    baseline_doc.entries.truncate(1); // suppress only 1 of 2
    crate::baseline::write(&bl_path, &baseline_doc).expect("write baseline");
    let loaded = crate::baseline::load(&bl_path).expect("load baseline");
    assert_eq!(loaded, baseline_doc);

    let (filtered, suppressed) = crate::baseline::apply(&loaded, &before);
    assert_eq!(suppressed, 1);
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].evidence.len(), 1);

    // Validate rejects bad baseline
    let bad_bl = BaselineDocument {
        version: 1,
        entries: vec![BaselineEntry {
            fingerprint: "md5:123".to_owned(),
            rule_id: "r".to_owned(),
            issue: "i".to_owned(),
            ..BaselineEntry::default()
        }],
    };
    assert!(crate::baseline::validate(&bad_bl).is_err());

    // Snapshotdiff compare & to_diagnostics
    let ev3 = Evidence {
        issue: "unowned".to_owned(),
        source: make_node(4, "file", "d/new.rs", "new.rs", None),
        ..Evidence::default()
    };
    let after = vec![
        Diagnostic {
            rule_id: "rule-1".to_owned(),
            message: "m1".to_owned(),
            severity: "error".to_owned(),
            evidence: vec![ev1],
        },
        Diagnostic {
            rule_id: "rule-2".to_owned(),
            message: "m2".to_owned(),
            severity: "warning".to_owned(),
            evidence: vec![ev3],
        },
    ];
    let diff = crate::snapshotdiff::compare("p.json", "s1", "s2", &before, &after);
    assert_eq!(diff.summary.before_findings, 2);
    assert_eq!(diff.summary.after_findings, 2);
    assert_eq!(diff.summary.introduced, 1);
    assert_eq!(diff.summary.resolved, 1);
    assert_eq!(diff.summary.persistent, 1);
    assert_eq!(diff.introduced[0].rule_id, "rule-2");

    let regrouped = crate::snapshotdiff::to_diagnostics(&diff.introduced);
    assert_eq!(regrouped.len(), 1);
    assert_eq!(regrouped[0].rule_id, "rule-2");
}
