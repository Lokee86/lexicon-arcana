use std::path::PathBuf;

use crate::{
    AdapterHost, AdapterMode, AdapterRequest, FactRecord, LanguageAdapter, ValidationError,
};

use super::{CSharpAdapter, decode_output};

#[test]
fn default_host_registers_csharp_with_stable_fingerprint() {
    let host = AdapterHost::new(PathBuf::from("adapters"));
    assert!(host.has_adapter("csharp"));
    let first = host.fingerprint("csharp").unwrap();
    let second = host.fingerprint("csharp").unwrap();
    assert!(first.starts_with("sha256:"));
    assert_eq!(first, second);
}

#[test]
fn bridge_defers_canonical_order_to_rust_host() {
    let source = format!("sha256:{}", "a".repeat(64));
    let target = format!("sha256:{}", "b".repeat(64));
    let records = [
        serde_json::json!({
            "adapter_version": "0.2.0",
            "language": "csharp",
            "record": "lexicon",
            "repository": "repo",
            "schema_version": 1
        }),
        serde_json::json!({
            "id": source,
            "kind": "method",
            "name": "Run",
            "path": "src/App.cs",
            "qualified_name": "Demo.App.Run",
            "record": "node"
        }),
        serde_json::json!({
            "id": target,
            "kind": "method",
            "name": "Helper",
            "path": "src/App.cs",
            "qualified_name": "Demo.App.Helper",
            "record": "node"
        }),
        serde_json::json!({
            "record": "edge",
            "relation": "calls",
            "source": source,
            "target": target
        }),
        serde_json::json!({
            "owner": "src/App.cs",
            "record": "edge",
            "relation": "calls",
            "source": source,
            "target": target
        }),
    ];
    let input = records
        .iter()
        .map(serde_json::Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";

    let mut analysis = decode_output(&input).expect("bridge should decode noncanonical output");
    assert_eq!(analysis.validate(), Err(ValidationError::NonCanonicalOrder));

    analysis.canonicalize().unwrap();
    analysis.validate().unwrap();
    let edges = analysis
        .records
        .iter()
        .filter_map(|record| match record {
            FactRecord::Edge(edge) => Some(edge),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(edges.len(), 2);
    assert_eq!(edges[0].owner.as_deref(), Some("src/App.cs"));
    assert_eq!(edges[1].owner, None);
}

#[test]
fn incremental_arguments_forward_changed_and_removed_paths() {
    let adapter = CSharpAdapter::with_executable("adapters/csharp/lexicon-csharp");
    let request = AdapterRequest {
        language: "csharp".into(),
        mode: AdapterMode::Incremental,
        repository: PathBuf::from("repo"),
        changed_files: vec!["src\\Changed.cs".into()],
        removed_files: vec!["src\\Removed.cs".into()],
        ..AdapterRequest::default()
    };
    let arguments = adapter
        .command_arguments(&request)
        .iter()
        .map(|value| value.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        arguments,
        vec![
            "--repo",
            "repo",
            "--output",
            "-",
            "--changed-file",
            "src/Changed.cs",
            "--removed-file",
            "src/Removed.cs",
        ]
    );
}

#[test]
fn full_arguments_do_not_forward_incremental_scope() {
    let adapter = CSharpAdapter::with_executable("adapters/csharp/lexicon-csharp");
    let request = AdapterRequest {
        language: "csharp".into(),
        mode: AdapterMode::Full,
        repository: PathBuf::from("repo"),
        changed_files: vec!["src/Ignored.cs".into()],
        removed_files: vec!["src/IgnoredToo.cs".into()],
        ..AdapterRequest::default()
    };
    let arguments = adapter
        .command_arguments(&request)
        .iter()
        .map(|value| value.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(arguments, vec!["--repo", "repo", "--output", "-"]);
}

#[test]
fn rejects_other_languages_and_missing_executable() {
    let adapter = CSharpAdapter::with_executable("nonexistent/lexicon-csharp");
    let wrong_language = adapter.analyze(&AdapterRequest {
        language: "java".into(),
        repository: PathBuf::from("repo"),
        ..AdapterRequest::default()
    });
    assert!(
        wrong_language
            .unwrap_err()
            .to_string()
            .contains("another language")
    );

    let missing = adapter.analyze(&AdapterRequest {
        language: "csharp".into(),
        repository: PathBuf::from("repo"),
        ..AdapterRequest::default()
    });
    let error = missing.unwrap_err().to_string();
    assert!(error.contains("C# adapter executable not found"), "{error}");
    assert!(error.contains("LEXICON_CSHARP_ADAPTER"), "{error}");
}
