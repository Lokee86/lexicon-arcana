mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lexicon::adapters::csharp::CSharpAdapter;
use lexicon::{AdapterHost, AdapterMode, AdapterRequest, FactRecord, content_id, node_id};
use support::TestDirectory;

fn write(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[cfg(windows)]
fn write_mock_csharp_executable(root: &Path, jsonl_file: &Path, args_log: &Path) -> PathBuf {
    let script = root.join("lexicon-csharp.cmd");
    let content = format!(
        "@echo off\r\necho %* > \"{}\"\r\ntype \"{}\"\r\n",
        args_log.display(),
        jsonl_file.display()
    );
    fs::write(&script, content).unwrap();
    script
}

#[cfg(unix)]
fn write_mock_csharp_executable(root: &Path, jsonl_file: &Path, args_log: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = root.join("lexicon-csharp");
    let content = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" > \"{}\"\ncat \"{}\"\n",
        args_log.display(),
        jsonl_file.display()
    );
    fs::write(&script, content).unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    script
}

#[cfg(windows)]
fn write_failing_csharp_executable(root: &Path) -> PathBuf {
    let script = root.join("lexicon-csharp-fail.cmd");
    fs::write(&script, "@echo off\r\necho boom 1>&2\r\nexit /b 1\r\n").unwrap();
    script
}

#[cfg(unix)]
fn write_failing_csharp_executable(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = root.join("lexicon-csharp-fail");
    fs::write(&script, "#!/bin/sh\necho boom >&2\nexit 1\n").unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    script
}

#[test]
fn csharp_adapter_runs_subprocess_canonicalizes_and_filters_incremental_facts() {
    let dir = TestDirectory::new("csharp-subprocess-bridge");
    let repo = dir.path.join("repo");
    fs::create_dir_all(&repo).unwrap();
    write(&repo, "src/App.cs", "class App { void Run() {} }\n");
    write(&repo, "src/Other.cs", "class Other {}\n");

    let repo_node = node_id("csharp", "repository", "repo");
    let app_file = node_id("csharp", "file", "src/App.cs");
    let other_file = node_id("csharp", "file", "src/Other.cs");
    let run_method = node_id("csharp", "method", "App::App.Run()");

    let full_stream = [
        serde_json::json!({
            "adapter_version": "0.2.0",
            "language": "csharp",
            "mode": "full",
            "record": "lexicon",
            "repository": "repo",
            "schema_version": 1
        }),
        serde_json::json!({
            "id": repo_node,
            "kind": "repository",
            "name": "repo",
            "path": ".lexicon-repository",
            "qualified_name": "repo",
            "record": "node"
        }),
        serde_json::json!({
            "content_id": content_id(b"class App { void Run() {} }\n"),
            "id": app_file,
            "kind": "file",
            "name": "App.cs",
            "owner": "src/App.cs",
            "path": "src/App.cs",
            "qualified_name": "src/App.cs",
            "record": "node"
        }),
        serde_json::json!({
            "id": run_method,
            "kind": "method",
            "name": "Run",
            "owner": "src/App.cs",
            "path": "src/App.cs",
            "qualified_name": "App.Run",
            "record": "node"
        }),
        serde_json::json!({
            "owner": "src/App.cs",
            "record": "edge",
            "relation": "defines",
            "source": app_file,
            "target": run_method
        }),
    ]
    .iter()
    .map(serde_json::Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\n";

    let full_payload = dir.path.join("full.jsonl");
    let args_log = dir.path.join("args.txt");
    fs::write(&full_payload, full_stream).unwrap();
    let executable = write_mock_csharp_executable(&dir.path, &full_payload, &args_log);

    let mut host = AdapterHost::new(dir.path.join("adapters"));
    host.register(
        "csharp",
        Arc::new(CSharpAdapter::with_executable(&executable)),
    );

    let full = host
        .analyze(&AdapterRequest {
            language: "csharp".into(),
            mode: AdapterMode::Full,
            repository: repo.clone(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(full.header.language, "csharp");
    assert_eq!(full.header.mode.as_deref(), Some("full"));
    assert_eq!(full.records.len(), 4);
    let logged = fs::read_to_string(&args_log).unwrap();
    assert!(logged.contains("--repo"), "{logged}");
    assert!(logged.contains("--output -"), "{logged}");
    assert!(!logged.contains("--changed-file"), "{logged}");

    let incremental_stream = [
        serde_json::json!({
            "adapter_version": "0.2.0",
            "changed_files": ["src/App.cs"],
            "language": "csharp",
            "mode": "incremental",
            "record": "lexicon",
            "removed_files": ["src/Removed.cs"],
            "repository": "repo",
            "schema_version": 1,
            "shared_complete": true
        }),
        serde_json::json!({
            "id": repo_node,
            "kind": "repository",
            "name": "repo",
            "path": ".lexicon-repository",
            "qualified_name": "repo",
            "record": "node"
        }),
        serde_json::json!({
            "content_id": content_id(b"class App { void Run() {} }\n"),
            "id": app_file,
            "kind": "file",
            "name": "App.cs",
            "owner": "src/App.cs",
            "path": "src/App.cs",
            "qualified_name": "src/App.cs",
            "record": "node"
        }),
        serde_json::json!({
            "content_id": content_id(b"class Other {}\n"),
            "id": other_file,
            "kind": "file",
            "name": "Other.cs",
            "owner": "src/Other.cs",
            "path": "src/Other.cs",
            "qualified_name": "src/Other.cs",
            "record": "node"
        }),
    ]
    .iter()
    .map(serde_json::Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\n";

    let inc_payload = dir.path.join("inc.jsonl");
    fs::write(&inc_payload, incremental_stream).unwrap();
    let inc_executable = write_mock_csharp_executable(&dir.path, &inc_payload, &args_log);
    host.register(
        "csharp",
        Arc::new(CSharpAdapter::with_executable(&inc_executable)),
    );

    let incremental = host
        .analyze(&AdapterRequest {
            language: "csharp".into(),
            mode: AdapterMode::Incremental,
            repository: repo.clone(),
            changed_files: vec!["src/App.cs".into()],
            removed_files: vec!["src/Removed.cs".into()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(incremental.header.mode.as_deref(), Some("incremental"));
    let owners: Vec<Option<&str>> = incremental
        .records
        .iter()
        .map(|record| match record {
            FactRecord::Node(node) => node.owner.as_deref(),
            FactRecord::Edge(edge) => edge.owner.as_deref(),
            FactRecord::Unresolved(unresolved) => unresolved.owner.as_deref(),
        })
        .collect();
    assert!(owners.contains(&None));
    assert!(owners.contains(&Some("src/App.cs")));
    assert!(!owners.contains(&Some("src/Other.cs")));

    let inc_logged = fs::read_to_string(&args_log).unwrap();
    assert!(
        inc_logged.contains("--changed-file src/App.cs"),
        "{inc_logged}"
    );
    assert!(
        inc_logged.contains("--removed-file src/Removed.cs"),
        "{inc_logged}"
    );
}

#[test]
fn csharp_adapter_propagates_subprocess_failure_stderr() {
    let dir = TestDirectory::new("csharp-subprocess-failure");
    let repo = dir.path.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let failing = write_failing_csharp_executable(&dir.path);

    let mut host = AdapterHost::new(dir.path.join("adapters"));
    host.register("csharp", Arc::new(CSharpAdapter::with_executable(&failing)));

    let error = host
        .analyze(&AdapterRequest {
            language: "csharp".into(),
            repository: repo,
            ..Default::default()
        })
        .unwrap_err()
        .to_string();
    assert!(error.contains("C# adapter exited with"), "{error}");
    assert!(error.contains("boom"), "{error}");
}

#[test]
fn packaged_roslyn_csharp_adapter_analyzes_smoke_fixture_when_available() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let exe_name = if cfg!(windows) {
        "lexicon-csharp.exe"
    } else {
        "lexicon-csharp"
    };
    let executable = std::env::var_os("LEXICON_CSHARP_ADAPTER")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| {
            let candidate = manifest_dir
                .parent()
                .unwrap()
                .join("bin")
                .join("adapters")
                .join("csharp")
                .join(exe_name);
            candidate.is_file().then_some(candidate)
        });
    let Some(executable) = executable else {
        return;
    };

    let smoke_repo = manifest_dir
        .join("adapters")
        .join("csharp")
        .join("testdata")
        .join("smoke");
    let mut host = AdapterHost::new(manifest_dir.join("adapters"));
    host.register(
        "csharp",
        Arc::new(CSharpAdapter::with_executable(executable)),
    );

    let analysis = host
        .analyze(&AdapterRequest {
            language: "csharp".into(),
            repository: smoke_repo,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(analysis.header.language, "csharp");
    let relations: std::collections::BTreeSet<&str> = analysis
        .records
        .iter()
        .filter_map(|record| match record {
            FactRecord::Edge(edge) => Some(edge.relation.as_str()),
            _ => None,
        })
        .collect();
    for expected in [
        "calls",
        "extends",
        "implements",
        "overrides",
        "reads",
        "writes",
    ] {
        assert!(
            relations.contains(expected),
            "missing expected relation {expected} in {relations:?}"
        );
    }
}
