use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use pitlord_core::process::run_command_with_timeout;
use pitlord_core::{
    ArchitectureSummary, Graph, GraphSource, InspectOptions, LoadOptions, Node, PitlordError,
};

use crate::codefiles::{extract_code_files, load_code_files};
use crate::dataset::{decode_dataset, resolve_ddocs_command};
use crate::evaluate::evaluate;
use crate::git::{load_changes, parse_changes};
use crate::model::{
    Change, Dataset, DatasetEntry, Entry, FINDING_DOCUMENTATION_NOT_CHANGED,
    FINDING_MISSING_CODEMAP, REPORT_SCHEMA, Resolution, SemanticNode, TargetMatch,
};
use crate::report::format_report_text;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pitlord-docguard-{prefix}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct MockGraphSource {
    nodes: Vec<Node>,
    expected_snapshot: PathBuf,
}

impl GraphSource for MockGraphSource {
    fn load_graph_with_options(
        &self,
        snapshot: &Path,
        options: &LoadOptions,
    ) -> Result<Graph, PitlordError> {
        assert_eq!(snapshot, self.expected_snapshot);
        assert_eq!(options.source_prefixes, vec![".".to_owned()]);
        assert!(options.outgoing_prefixes.is_empty());
        Ok(Graph {
            sources: self.nodes.clone(),
            ..Graph::default()
        })
    }

    fn resolve_qualified(&self, _snapshot: &Path, _qualified: &str) -> Result<Vec<Node>, PitlordError> {
        unreachable!("not used by docguard")
    }

    fn has_qualified_relationship(
        &self,
        _snapshot: &Path,
        _source_qualified: &str,
        _relation: &str,
        _target_qualified: &str,
    ) -> Result<bool, PitlordError> {
        unreachable!("not used by docguard")
    }

    fn inspect_architecture(
        &self,
        _snapshot: &Path,
        _options: &InspectOptions,
    ) -> Result<ArchitectureSummary, PitlordError> {
        unreachable!("not used by docguard")
    }
}

#[test]
fn evaluate_requires_per_file_codemap_coverage() {
    let dataset = Dataset {
        schema_version: 1,
        entries: vec![
            DatasetEntry {
                entry: Entry {
                    document_path: "docs/runtime.md".to_owned(),
                    kind: "file".to_owned(),
                    ..Entry::default()
                },
                resolution: Resolution {
                    resolved_path: "src/a.go".to_owned(),
                    ..Resolution::default()
                },
            },
            DatasetEntry {
                entry: Entry {
                    document_path: "docs/storage.md".to_owned(),
                    kind: "glob".to_owned(),
                    ..Entry::default()
                },
                resolution: Resolution {
                    matches: vec![TargetMatch {
                        path: "src/b.go".to_owned(),
                        is_dir: false,
                    }],
                    ..Resolution::default()
                },
            },
            DatasetEntry {
                entry: Entry {
                    document_path: "docs/service.md".to_owned(),
                    kind: "symbol".to_owned(),
                    ..Entry::default()
                },
                resolution: Resolution {
                    semantic_node: Some(SemanticNode {
                        path: "src/service.go".to_owned(),
                    }),
                    ..Resolution::default()
                },
            },
            DatasetEntry {
                entry: Entry {
                    document_path: "docs/package.md".to_owned(),
                    kind: "directory".to_owned(),
                    ..Entry::default()
                },
                resolution: Resolution {
                    resolved_path: "src/pkg".to_owned(),
                    ..Resolution::default()
                },
            },
        ],
    };

    let code_files = vec![
        "src/a.go".to_owned(),
        "src/b.go".to_owned(),
        "src/service.go".to_owned(),
        "src/pkg/c.go".to_owned(),
    ];
    let report = evaluate(&code_files, &dataset, &[], "base");
    assert_eq!(report.schema, REPORT_SCHEMA);
    assert_eq!(report.code_files, 4);
    assert_eq!(report.mapped_code_files, 3);
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].code, FINDING_MISSING_CODEMAP);
    assert_eq!(report.findings[0].code_path, "src/pkg/c.go");
}

#[test]
fn evaluate_changed_unmapped_code_reports_coverage_once() {
    let report = evaluate(
        &["src/unmapped.go".to_owned()],
        &Dataset {
            schema_version: 1,
            entries: Vec::new(),
        },
        &[Change {
            status: "M".to_owned(),
            path: "src/unmapped.go".to_owned(),
            old_path: String::new(),
        }],
        "base",
    );
    assert_eq!(report.changed_code, 1);
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].code, FINDING_MISSING_CODEMAP);
    assert_eq!(report.findings[0].code_path, "src/unmapped.go");
}

#[test]
fn evaluate_changed_code_requires_mapped_document_change() {
    let dataset = Dataset {
        schema_version: 1,
        entries: vec![DatasetEntry {
            entry: Entry {
                document_path: "docs/runtime.md".to_owned(),
                kind: "file".to_owned(),
                ..Entry::default()
            },
            resolution: Resolution {
                resolved_path: "src/runtime.go".to_owned(),
                ..Resolution::default()
            },
        }],
    };
    let changes = vec![Change {
        status: "M".to_owned(),
        path: "src/runtime.go".to_owned(),
        old_path: String::new(),
    }];

    let report = evaluate(&["src/runtime.go".to_owned()], &dataset, &changes, "base");
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].code, FINDING_DOCUMENTATION_NOT_CHANGED);
    assert_eq!(report.findings[0].documents, vec!["docs/runtime.md"]);

    let text = format_report_text(&report);
    assert_eq!(
        text,
        "documentation guard: FAIL\n\
         code coverage: 1/1 mapped\n\
         change check: 1 code file(s), 0 mapped document(s) changed\n\
         - src/runtime.go: change requires one of [docs/runtime.md]\n"
    );
}

#[test]
fn evaluate_changed_mapped_document_satisfies_expectation() {
    let dataset = Dataset {
        schema_version: 1,
        entries: vec![DatasetEntry {
            entry: Entry {
                document_path: "docs/runtime.md".to_owned(),
                kind: "file".to_owned(),
                ..Entry::default()
            },
            resolution: Resolution {
                resolved_path: "src/runtime.go".to_owned(),
                ..Resolution::default()
            },
        }],
    };
    let changes = vec![
        Change {
            status: "M".to_owned(),
            path: "src/runtime.go".to_owned(),
            old_path: String::new(),
        },
        Change {
            status: "M".to_owned(),
            path: "docs/runtime.md".to_owned(),
            old_path: String::new(),
        },
    ];

    let report = evaluate(&["src/runtime.go".to_owned()], &dataset, &changes, "base");
    assert!(report.findings.is_empty());
    assert!(!report.has_findings());
    assert_eq!(report.changed_code, 1);
    assert_eq!(report.changed_docs, 1);

    let json = serde_json::to_value(&report).expect("serialize report");
    assert_eq!(json["schema"], "pitlord.documentation-guard.v1");
    assert_eq!(json["findings"], serde_json::json!([]));
    assert_eq!(
        format_report_text(&report),
        "documentation guard: PASS\n\
         code coverage: 1/1 mapped\n\
         change check: 1 code file(s), 1 mapped document(s) changed\n"
    );
}

#[test]
fn evaluate_deleted_mapped_file_checks_owning_document() {
    let dataset = Dataset {
        schema_version: 1,
        entries: vec![DatasetEntry {
            entry: Entry {
                document_path: "docs/runtime.md".to_owned(),
                kind: "file".to_owned(),
                ..Entry::default()
            },
            resolution: Resolution {
                resolved_path: "src/removed.go".to_owned(),
                ..Resolution::default()
            },
        }],
    };
    let changes = vec![Change {
        status: "D".to_owned(),
        path: "src/removed.go".to_owned(),
        old_path: "src/removed.go".to_owned(),
    }];

    let report = evaluate(&[], &dataset, &changes, "base");
    assert_eq!(report.changed_code, 1);
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].code, FINDING_DOCUMENTATION_NOT_CHANGED);
    assert_eq!(report.findings[0].code_path, "src/removed.go");
}

#[test]
fn parse_changes_preserves_rename_destination_and_deletions() {
    let changes = parse_changes(b"R100\0src/old.go\0src/new.go\0M\0docs/runtime.md\0D\0src/gone.go\0");
    assert_eq!(changes.len(), 3);
    assert_eq!(
        changes[0],
        Change {
            status: "R100".to_owned(),
            path: "src/new.go".to_owned(),
            old_path: "src/old.go".to_owned(),
        }
    );
    assert_eq!(
        changes[1],
        Change {
            status: "M".to_owned(),
            path: "docs/runtime.md".to_owned(),
            old_path: String::new(),
        }
    );
    assert_eq!(
        changes[2],
        Change {
            status: "D".to_owned(),
            path: "src/gone.go".to_owned(),
            old_path: "src/gone.go".to_owned(),
        }
    );
}

#[test]
fn decode_dataset_allows_extra_fields_and_validates_schema_version() {
    let valid = br#"{
        "schema_version": 1,
        "entries": [
            {
                "entry": {"document_path": "docs/a.md", "target": "src/a.rs", "kind": "symbol"},
                "resolution": {
                    "status": "resolved",
                    "semantic_node": {"path": "src/a.rs", "extra": 42},
                    "semantic_candidates": [{"path": "src/b.rs"}]
                }
            }
        ]
    }"#;
    let ds = decode_dataset(valid).expect("decode valid schema 1 dataset");
    assert_eq!(ds.schema_version, 1);
    assert_eq!(ds.entries.len(), 1);
    assert_eq!(
        ds.entries[0]
            .resolution
            .semantic_node
            .as_ref()
            .map(|n| n.path.as_str()),
        Some("src/a.rs")
    );

    let bad_schema = br#"{"schema_version": 2, "entries": []}"#;
    let err = decode_dataset(bad_schema).unwrap_err().to_string();
    assert!(err.contains("unsupported ddocs codemap dataset schema 2"));

    let missing = resolve_ddocs_command(Some(Path::new("nonexistent-ddocs-binary-xyz")))
        .unwrap_err()
        .to_string();
    assert!(missing.contains("Demon Docs executable"));
}

#[test]
fn load_code_files_filters_normalizes_and_sorts_file_nodes() {
    let nodes = vec![
        Node {
            node_id: 1,
            kind: "directory".to_owned(),
            path: "src".to_owned(),
            ..Node::default()
        },
        Node {
            node_id: 2,
            kind: "file".to_owned(),
            path: "./src\\z.rs".to_owned(),
            ..Node::default()
        },
        Node {
            node_id: 3,
            kind: "file".to_owned(),
            path: "src/a.rs".to_owned(),
            ..Node::default()
        },
        Node {
            node_id: 4,
            kind: "file".to_owned(),
            path: "src/a.rs".to_owned(),
            ..Node::default()
        },
        Node {
            node_id: 5,
            kind: "file".to_owned(),
            path: ".".to_owned(),
            ..Node::default()
        },
    ];
    assert_eq!(
        extract_code_files(&nodes),
        vec!["src/a.rs".to_owned(), "src/z.rs".to_owned()]
    );

    let snap = PathBuf::from("mock-snapshot");
    let source = MockGraphSource {
        nodes,
        expected_snapshot: snap.clone(),
    };
    let loaded = load_code_files(&source, &snap).expect("load code files via GraphSource");
    assert_eq!(loaded, vec!["src/a.rs".to_owned(), "src/z.rs".to_owned()]);
}

#[test]
fn load_changes_requires_changed_from_and_reads_working_tree() {
    let err = load_changes(Path::new("."), "   ", Duration::from_secs(5))
        .unwrap_err()
        .to_string();
    assert!(err.contains("changed-from revision is required"));

    let git_check = run_command_with_timeout("git", &["--version"], None, Duration::from_secs(5));
    if !matches!(git_check, Ok(ref out) if out.success) {
        return;
    }

    let tmp = TempDir::new("git");
    let root = &tmp.path;
    run_git(root, &["init", "-q"]);
    run_git(root, &["config", "user.email", "pitlord@example.invalid"]);
    run_git(root, &["config", "user.name", "Pitlord Test"]);

    let source_path = root.join("source.go");
    std::fs::write(&source_path, "package sample\n").expect("write initial source.go");
    run_git(root, &["add", "source.go"]);
    run_git(root, &["commit", "-q", "-m", "base"]);

    std::fs::write(&source_path, "package sample\n\nvar changed = true\n")
        .expect("modify source.go");
    std::fs::write(root.join("new.go"), "package sample\n").expect("write untracked new.go");

    let changes = load_changes(root, "HEAD", Duration::from_secs(10)).expect("load git changes");
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].status, "M");
    assert_eq!(changes[0].path, "source.go");
    assert_eq!(changes[1].status, "A");
    assert_eq!(changes[1].path, "new.go");
}

fn run_git(root: &Path, args: &[&str]) {
    let mut full_args = vec!["-C", root.to_str().expect("utf8 path")];
    full_args.extend_from_slice(args);
    let out = run_command_with_timeout("git", &full_args, None, Duration::from_secs(10))
        .expect("spawn git");
    assert!(
        out.success,
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
