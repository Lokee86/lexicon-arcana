use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

use pitlord_core::{GraphSource, PitlordError};
use serde::{Deserialize, Serialize};

pub const CONTRACT_VERSION: i64 = 1;
pub const VERIFICATION_SCHEMA: &str = "pitlord.mutation-verification.v1";

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: i64,
    pub mutation_id: String,
    pub kind: String,
    pub language: String,
    #[serde(default)]
    pub summary: String,
    pub source_repository: String,
    #[serde(default)]
    pub source_was_dirty: bool,
    pub base_commit: String,
    pub worktree: String,
    #[serde(default)]
    pub edits: Vec<Edit>,
    #[serde(default)]
    pub expected_added_relationships: Vec<Relationship>,
    #[serde(default)]
    pub expected_removed_relationships: Vec<Relationship>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<SelectionEvidence>,
    #[serde(default)]
    pub verification: Vec<VerificationResult>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relationship {
    pub source: String,
    pub relation: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_area: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_area: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub before_sha256: String,
    pub after_sha256: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub created: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionEvidence {
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group_id: String,
    pub boundary_candidates: i64,
    pub eligible_candidates: i64,
    #[serde(default)]
    pub selected_candidate_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub depth: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub generated_symbols: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationResult {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dir: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub expectation: String,
    pub relationship: Relationship,
    pub baseline_present: bool,
    pub mutated_present: bool,
    pub matched: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Result {
    pub schema: String,
    pub manifest_path: String,
    pub mutation_id: String,
    pub kind: String,
    pub language: String,
    pub base_commit: String,
    pub baseline_snapshot: String,
    pub mutated_snapshot: String,
    pub checks: Vec<Check>,
    pub matched: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifyRequest {
    pub manifest_path: PathBuf,
    pub baseline_snapshot: PathBuf,
    pub mutated_snapshot: PathBuf,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero_i64(value: &i64) -> bool {
    *value == 0
}

pub fn load_manifest(path: &Path) -> std::result::Result<Manifest, PitlordError> {
    let file = File::open(path)
        .map_err(|e| PitlordError::io(format!("open Homunculus mutation manifest: {e}")))?;
    decode_manifest(BufReader::new(file))
}

pub fn decode_manifest(reader: impl Read) -> std::result::Result<Manifest, PitlordError> {
    let mut manifest: Manifest = serde_json::from_reader(reader)
        .map_err(|e| PitlordError::invalid(format!("decode Homunculus mutation manifest: {e}")))?;
    manifest.validate()?;
    Ok(manifest)
}

impl Manifest {
    pub fn validate(&mut self) -> std::result::Result<(), PitlordError> {
        if self.version != CONTRACT_VERSION {
            return Err(PitlordError::invalid(format!(
                "unsupported Homunculus mutation contract version {}",
                self.version
            )));
        }
        self.mutation_id = self.mutation_id.trim().to_owned();
        self.kind = self.kind.trim().to_owned();
        self.language = self.language.trim().to_owned();
        self.base_commit = self.base_commit.trim().to_owned();
        self.source_repository = self.source_repository.trim().to_owned();
        self.worktree = self.worktree.trim().to_owned();
        if self.mutation_id.is_empty()
            || self.kind.is_empty()
            || self.language.is_empty()
            || self.base_commit.is_empty()
        {
            return Err(PitlordError::invalid(
                "Homunculus mutation manifest is missing mutation_id, kind, language, or base_commit",
            ));
        }
        if self.source_repository.is_empty() || self.worktree.is_empty() {
            return Err(PitlordError::invalid(
                "Homunculus mutation manifest is missing source_repository or worktree",
            ));
        }
        if self.expected_added_relationships.is_empty()
            && self.expected_removed_relationships.is_empty()
        {
            return Err(PitlordError::invalid(
                "Homunculus mutation manifest has no relationship expectations",
            ));
        }

        let mut seen = HashSet::new();
        for (index, relationship) in self.expected_added_relationships.iter_mut().enumerate() {
            normalize_relationship(relationship).map_err(|e| {
                PitlordError::invalid(format!(
                    "invalid expected added relationship {}: {e}",
                    index + 1
                ))
            })?;
            let key = format!("added\x00{}", relationship_key(relationship));
            if !seen.insert(key) {
                return Err(PitlordError::invalid(format!(
                    "duplicate expected added relationship {}",
                    index + 1
                )));
            }
        }
        for (index, relationship) in self.expected_removed_relationships.iter_mut().enumerate() {
            normalize_relationship(relationship).map_err(|e| {
                PitlordError::invalid(format!(
                    "invalid expected removed relationship {}: {e}",
                    index + 1
                ))
            })?;
            let key = format!("removed\x00{}", relationship_key(relationship));
            if !seen.insert(key) {
                return Err(PitlordError::invalid(format!(
                    "duplicate expected removed relationship {}",
                    index + 1
                )));
            }
        }

        sort_relationships(&mut self.expected_added_relationships);
        sort_relationships(&mut self.expected_removed_relationships);
        Ok(())
    }
}

fn normalize_relationship(relationship: &mut Relationship) -> std::result::Result<(), PitlordError> {
    relationship.source = relationship.source.trim().to_owned();
    relationship.relation = relationship.relation.trim().to_ascii_lowercase();
    relationship.target = relationship.target.trim().to_owned();
    relationship.source_area = relationship.source_area.trim().to_owned();
    relationship.target_area = relationship.target_area.trim().to_owned();
    if relationship.source.is_empty()
        || relationship.relation.is_empty()
        || relationship.target.is_empty()
    {
        return Err(PitlordError::invalid(
            "source, relation, and target are required",
        ));
    }
    if !relationship.source.contains("::") || !relationship.target.contains("::") {
        return Err(PitlordError::invalid(
            "source and target must use Lexicon path::name qualified symbols",
        ));
    }
    Ok(())
}

fn sort_relationships(relationships: &mut [Relationship]) {
    relationships.sort_by(|a, b| relationship_key(a).cmp(&relationship_key(b)));
}

fn relationship_key(relationship: &Relationship) -> String {
    format!(
        "{}\x00{}\x00{}\x00{}\x00{}",
        relationship.source,
        relationship.relation,
        relationship.target,
        relationship.source_area,
        relationship.target_area
    )
}

pub fn verify_mutation(
    graph_source: &dyn GraphSource,
    request: &VerifyRequest,
) -> std::result::Result<Result, PitlordError> {
    let manifest = load_manifest(&request.manifest_path)?;
    verify_loaded_mutation(graph_source, &manifest, request)
}

pub fn verify_loaded_mutation(
    graph_source: &dyn GraphSource,
    manifest: &Manifest,
    request: &VerifyRequest,
) -> std::result::Result<Result, PitlordError> {
    if request.baseline_snapshot.as_os_str().is_empty()
        || request.mutated_snapshot.as_os_str().is_empty()
    {
        return Err(PitlordError::invalid(
            "baseline and mutated Arcana snapshots are required",
        ));
    }

    let mut checks = Vec::with_capacity(
        manifest.expected_added_relationships.len() + manifest.expected_removed_relationships.len(),
    );
    for relationship in &manifest.expected_added_relationships {
        checks.push(verify_relationship(
            graph_source,
            request,
            "added",
            relationship,
        )?);
    }
    for relationship in &manifest.expected_removed_relationships {
        checks.push(verify_relationship(
            graph_source,
            request,
            "removed",
            relationship,
        )?);
    }

    let matched = checks.iter().all(|c| c.matched);
    Ok(Result {
        schema: VERIFICATION_SCHEMA.to_owned(),
        manifest_path: request.manifest_path.to_string_lossy().into_owned(),
        mutation_id: manifest.mutation_id.clone(),
        kind: manifest.kind.clone(),
        language: manifest.language.clone(),
        base_commit: manifest.base_commit.clone(),
        baseline_snapshot: request.baseline_snapshot.to_string_lossy().into_owned(),
        mutated_snapshot: request.mutated_snapshot.to_string_lossy().into_owned(),
        checks,
        matched,
    })
}

fn verify_relationship(
    graph_source: &dyn GraphSource,
    request: &VerifyRequest,
    expectation: &str,
    relationship: &Relationship,
) -> std::result::Result<Check, PitlordError> {
    let baseline_present = graph_source
        .has_qualified_relationship(
            &request.baseline_snapshot,
            &relationship.source,
            &relationship.relation,
            &relationship.target,
        )
        .map_err(|e| {
            prefix_error(
                &format!("check baseline relationship {}", relationship_key(relationship)),
                e,
            )
        })?;
    let mutated_present = graph_source
        .has_qualified_relationship(
            &request.mutated_snapshot,
            &relationship.source,
            &relationship.relation,
            &relationship.target,
        )
        .map_err(|e| {
            prefix_error(
                &format!("check mutated relationship {}", relationship_key(relationship)),
                e,
            )
        })?;

    let matched = match expectation {
        "added" => !baseline_present && mutated_present,
        "removed" => baseline_present && !mutated_present,
        _ => false,
    };

    Ok(Check {
        expectation: expectation.to_owned(),
        relationship: relationship.clone(),
        baseline_present,
        mutated_present,
        matched,
    })
}

fn prefix_error(prefix: &str, err: PitlordError) -> PitlordError {
    let msg = format!("{prefix}: {err}");
    match err {
        PitlordError::InvalidInput(_) => PitlordError::InvalidInput(msg),
        PitlordError::Snapshot(_) => PitlordError::Snapshot(msg),
        PitlordError::Arcana(_) => PitlordError::Arcana(msg),
        PitlordError::Policy(_) => PitlordError::Policy(msg),
        PitlordError::Io(_) => PitlordError::Io(msg),
        PitlordError::Timeout(_) => PitlordError::Timeout(msg),
        PitlordError::Process(_) => PitlordError::Process(msg),
    }
}

pub fn format_text(result: &Result) -> String {
    let mut out = String::new();
    let mut matched = 0usize;
    for check in &result.checks {
        let status = if check.matched {
            matched += 1;
            "PASS"
        } else {
            "FAIL"
        };
        let _ = writeln!(
            out,
            "{status} {} {} --{}--> {} (baseline={} mutated={})",
            check.expectation,
            check.relationship.source,
            check.relationship.relation,
            check.relationship.target,
            check.baseline_present,
            check.mutated_present
        );
    }
    let _ = writeln!(
        out,
        "Pitlord mutation verification {}: {}/{} expectation(s) matched.",
        result.mutation_id,
        matched,
        result.checks.len()
    );
    out
}

pub fn write_text(result: &Result, writer: &mut dyn Write) -> std::result::Result<(), PitlordError> {
    writer.write_all(format_text(result).as_bytes())?;
    Ok(())
}

pub fn write_json(result: &Result, writer: &mut dyn Write) -> std::result::Result<(), PitlordError> {
    serde_json::to_writer_pretty(&mut *writer, result)?;
    writer.write_all(b"\n")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::time::{SystemTime, UNIX_EPOCH};

    use pitlord_core::{ArchitectureSummary, Graph, InspectOptions, LoadOptions, Node};

    use super::*;

    #[test]
    fn load_valid_v1_manifest_without_optional_fields() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("pitlord-mutation-test-{nanos}.json"));
        let content = r#"{
  "version": 1,
  "mutation_id": "mutation-1",
  "kind": "call-bypass",
  "language": "go",
  "summary": "bypass",
  "source_repository": "repository",
  "source_was_dirty": false,
  "base_commit": "abc123",
  "worktree": "worktree",
  "expected_added_relationships": [
    {"source": "api/api.go::CreateUser", "relation": "CALLS", "target": "storage/users.go::InsertUser"}
  ],
  "expected_removed_relationships": []
}"#;
        std::fs::write(&path, content).unwrap();
        let manifest = load_manifest(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        assert_eq!(manifest.mutation_id, "mutation-1");
        assert_eq!(manifest.expected_added_relationships.len(), 1);
        assert_eq!(manifest.expected_added_relationships[0].relation, "calls");
    }

    #[test]
    fn validate_rejects_unqualified_symbol_and_unknown_field_and_duplicates() {
        let mut manifest = Manifest {
            version: 1,
            mutation_id: "mutation".to_owned(),
            kind: "call-bypass".to_owned(),
            language: "go".to_owned(),
            source_repository: "repository".to_owned(),
            base_commit: "abc".to_owned(),
            worktree: "worktree".to_owned(),
            expected_added_relationships: vec![Relationship {
                source: "CreateUser".to_owned(),
                relation: "calls".to_owned(),
                target: "InsertUser".to_owned(),
                ..Relationship::default()
            }],
            ..Manifest::default()
        };
        let err = manifest.validate().unwrap_err();
        assert!(
            err.to_string()
                .contains("must use Lexicon path::name qualified symbols"),
            "got {err}"
        );

        let dup = decode_manifest(
            br#"{
                "version": 1,
                "mutation_id": "m1",
                "kind": "k",
                "language": "rust",
                "source_repository": "repo",
                "base_commit": "abc",
                "worktree": "wt",
                "expected_added_relationships": [
                    {"source": "a.rs::f", "relation": "calls", "target": "b.rs::g"},
                    {"source": "a.rs::f", "relation": "CALLS", "target": "b.rs::g"}
                ],
                "expected_removed_relationships": []
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(
            dup.to_string()
                .contains("duplicate expected added relationship"),
            "got {dup}"
        );

        let unknown = decode_manifest(
            br#"{
                "version": 1,
                "mutation_id": "m1",
                "kind": "k",
                "language": "rust",
                "source_repository": "repo",
                "base_commit": "abc",
                "worktree": "wt",
                "extra": 123,
                "expected_added_relationships": [
                    {"source": "a.rs::f", "relation": "calls", "target": "b.rs::g"}
                ],
                "expected_removed_relationships": []
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(unknown.to_string().contains("unknown field"), "got {unknown}");
    }

    struct MockGraphSource {
        edges_by_snapshot: HashMap<PathBuf, Vec<(String, String, String)>>,
    }

    impl GraphSource for MockGraphSource {
        fn load_graph_with_options(
            &self,
            _snapshot: &Path,
            _options: &LoadOptions,
        ) -> std::result::Result<Graph, PitlordError> {
            Ok(Graph::default())
        }

        fn resolve_qualified(
            &self,
            _snapshot: &Path,
            _qualified: &str,
        ) -> std::result::Result<Vec<Node>, PitlordError> {
            Ok(Vec::new())
        }

        fn has_qualified_relationship(
            &self,
            snapshot: &Path,
            source_qualified: &str,
            relation: &str,
            target_qualified: &str,
        ) -> std::result::Result<bool, PitlordError> {
            let edges = self
                .edges_by_snapshot
                .get(snapshot)
                .ok_or_else(|| PitlordError::snapshot("missing snapshot"))?;
            Ok(edges.iter().any(|(s, r, t)| {
                s == source_qualified && r == relation && t == target_qualified
            }))
        }

        fn inspect_architecture(
            &self,
            _snapshot: &Path,
            _options: &InspectOptions,
        ) -> std::result::Result<ArchitectureSummary, PitlordError> {
            Ok(ArchitectureSummary::default())
        }
    }

    #[test]
    fn verify_mutation_checks_added_and_removed_truth_table_and_reports() {
        let base = PathBuf::from("base.arcana");
        let mut_snap = PathBuf::from("mut.arcana");
        let mut edges_by_snapshot = HashMap::new();
        edges_by_snapshot.insert(
            base.clone(),
            vec![(
                "api/a.rs::entry".to_owned(),
                "calls".to_owned(),
                "core/b.rs::old_edge".to_owned(),
            )],
        );
        edges_by_snapshot.insert(
            mut_snap.clone(),
            vec![(
                "api/a.rs::entry".to_owned(),
                "calls".to_owned(),
                "storage/c.rs::bypass".to_owned(),
            )],
        );
        let source = MockGraphSource { edges_by_snapshot };

        let mut manifest = Manifest {
            version: 1,
            mutation_id: "mut-42".to_owned(),
            kind: "call-bypass".to_owned(),
            language: "rust".to_owned(),
            source_repository: "repo".to_owned(),
            base_commit: "deadbeef".to_owned(),
            worktree: "wt".to_owned(),
            expected_added_relationships: vec![Relationship {
                source: "api/a.rs::entry".to_owned(),
                relation: "calls".to_owned(),
                target: "storage/c.rs::bypass".to_owned(),
                ..Relationship::default()
            }],
            expected_removed_relationships: vec![Relationship {
                source: "api/a.rs::entry".to_owned(),
                relation: "calls".to_owned(),
                target: "core/b.rs::old_edge".to_owned(),
                ..Relationship::default()
            }],
            ..Manifest::default()
        };
        manifest.validate().unwrap();

        let req = VerifyRequest {
            manifest_path: PathBuf::from("manifest.json"),
            baseline_snapshot: base.clone(),
            mutated_snapshot: mut_snap.clone(),
        };
        let res = verify_loaded_mutation(&source, &manifest, &req).unwrap();
        assert!(res.matched);
        assert_eq!(res.schema, VERIFICATION_SCHEMA);
        assert_eq!(res.checks.len(), 2);
        assert!(res.checks[0].matched);
        assert!(!res.checks[0].baseline_present && res.checks[0].mutated_present);
        assert!(res.checks[1].matched);
        assert!(res.checks[1].baseline_present && !res.checks[1].mutated_present);

        let mut text_buf = Vec::new();
        write_text(&res, &mut text_buf).unwrap();
        let text = String::from_utf8(text_buf).unwrap();
        assert!(text.contains(
            "PASS added api/a.rs::entry --calls--> storage/c.rs::bypass (baseline=false mutated=true)"
        ));
        assert!(text.contains(
            "PASS removed api/a.rs::entry --calls--> core/b.rs::old_edge (baseline=true mutated=false)"
        ));
        assert!(text.contains("Pitlord mutation verification mut-42: 2/2 expectation(s) matched."));

        let mut json_buf = Vec::new();
        write_json(&res, &mut json_buf).unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&json_buf).unwrap();
        assert_eq!(parsed["schema"], VERIFICATION_SCHEMA);
        assert_eq!(parsed["matched"], true);

        // Fail case: added expectation already present in baseline
        let same_req = VerifyRequest {
            manifest_path: PathBuf::from("manifest.json"),
            baseline_snapshot: mut_snap.clone(),
            mutated_snapshot: mut_snap,
        };
        let fail_res = verify_loaded_mutation(&source, &manifest, &same_req).unwrap();
        assert!(!fail_res.matched);
        assert!(!fail_res.checks[0].matched);
        assert!(!fail_res.checks[1].matched);
    }

    #[test]
    fn decode_full_manifest_with_edits_selection_and_verification() {
        let manifest = decode_manifest(
            br#"{
                "version": 1,
                "mutation_id": "mut-full",
                "kind": "symbol-intermediary-bypass",
                "language": "go",
                "summary": "bypass test",
                "source_repository": "/tmp/repo",
                "source_was_dirty": true,
                "base_commit": "361dcdb4054725c8f1bb58727ff402fcfedf6d18",
                "worktree": "/tmp/wt",
                "edits": [
                    {
                        "path": "pkg/a.go",
                        "before_sha256": "1111",
                        "after_sha256": "2222",
                        "created": false
                    }
                ],
                "expected_added_relationships": [
                    {
                        "source": "pkg/a.go::F",
                        "relation": "calls",
                        "target": "pkg/b.go::G",
                        "source_area": "pkg/a",
                        "target_area": "pkg/b"
                    }
                ],
                "expected_removed_relationships": [],
                "selection": {
                    "mode": "seeded",
                    "seed": 42,
                    "group_id": "g1",
                    "boundary_candidates": 10,
                    "eligible_candidates": 3,
                    "selected_candidate_ids": ["c1"],
                    "depth": 2,
                    "generated_symbols": ["Helper"]
                },
                "verification": [
                    {
                        "name": "go test",
                        "args": ["./..."],
                        "dir": ".",
                        "output": "ok"
                    }
                ],
                "created_at": "2026-11-17T12:00:00Z"
            }"#
            .as_slice(),
        )
        .unwrap();

        assert_eq!(manifest.edits.len(), 1);
        assert_eq!(manifest.verification.len(), 1);
        let sel = manifest.selection.as_ref().unwrap();
        assert_eq!(sel.seed, Some(42));
        assert_eq!(sel.depth, 2);
        assert_eq!(manifest.created_at, "2026-11-17T12:00:00Z");
    }

    #[test]
    fn verify_mutation_reads_manifest_file_and_propagates_snapshot_error() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("pitlord-verify-mut-{nanos}.json"));
        let content = r#"{
  "version": 1,
  "mutation_id": "m-file",
  "kind": "call-bypass",
  "language": "rust",
  "source_repository": "repo",
  "base_commit": "abc",
  "worktree": "wt",
  "expected_added_relationships": [
    {"source": "a.rs::f", "relation": "calls", "target": "b.rs::g"}
  ],
  "expected_removed_relationships": []
}"#;
        std::fs::write(&path, content).unwrap();

        let source = MockGraphSource {
            edges_by_snapshot: HashMap::new(),
        };
        let req = VerifyRequest {
            manifest_path: path.clone(),
            baseline_snapshot: PathBuf::from("missing-base"),
            mutated_snapshot: PathBuf::from("missing-mut"),
        };
        let err = verify_mutation(&source, &req).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(
            err.to_string().contains("check baseline relationship"),
            "got {err}"
        );
    }
}
