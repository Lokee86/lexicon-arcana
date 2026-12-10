mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lexicon::adapters::python::PythonAdapter;
use lexicon::{AdapterHost, FactRecord, Lexicon, doctor};
use support::TestDirectory;

#[test]
fn direct_scan_never_creates_mirror_and_tracks_modify_add_rename_delete() {
    let root = TestDirectory::new("source-state-direct-scan");
    let repo = root.path.join("repo");
    let adapters = root.path.join("adapters");
    fs::create_dir_all(adapters.join("python")).unwrap();

    write(&repo, "pkg/__init__.py", "from .worker import run\n");
    write(&repo, "pkg/worker.py", "def run():\n    return 1\n");

    let mut host = AdapterHost::new(&adapters);
    host.register("python", Arc::new(PythonAdapter));
    let languages = vec!["python".to_owned()];

    let (lex, init_report) =
        Lexicon::initialize_with_host_and_languages(&repo, host, &languages).unwrap();
    assert_eq!(init_report.languages, vec!["python"]);
    assert!(
        lex.state_root().join("source-state-v1").is_file(),
        "mirror-free init must persist .lexicon/source-state-v1"
    );
    assert!(
        !lex.state_root().join("repo").exists(),
        "mirror-free init must not create .lexicon/repo/"
    );
    assert!(lex.state_repository().is_none());

    // No-op scan should keep identical snapshot and skip adapters.
    let noop = lex.scan().unwrap();
    assert_eq!(noop.snapshot_id, init_report.snapshot_id);
    assert!(noop.languages.is_empty());
    assert!(noop.changed.is_empty());

    // Modify existing file + add a new file.
    write(
        &repo,
        "pkg/worker.py",
        "def run():\n    return 2\n\ndef extra():\n    return 3\n",
    );
    write(&repo, "pkg/helper.py", "def help_me():\n    return 4\n");

    let modified = lex.scan().unwrap();
    assert_ne!(modified.snapshot_id, init_report.snapshot_id);
    assert_eq!(modified.languages, vec!["python"]);
    assert!(!lex.state_root().join("repo").exists());

    let records = load_python_records(&lex);
    assert!(has_node(&records, "pkg.worker.extra"));
    assert!(has_node(&records, "pkg.helper.help_me"));

    // Rename pkg/helper.py -> pkg/renamed_helper.py (identical bytes -> R100).
    fs::rename(
        repo.join("pkg/helper.py"),
        repo.join("pkg/renamed_helper.py"),
    )
    .unwrap();
    let renamed = lex.scan().unwrap();
    assert_ne!(renamed.snapshot_id, modified.snapshot_id);
    assert!(
        renamed
            .changed
            .iter()
            .any(|change| change.status == "R100" && change.new == "pkg/renamed_helper.py")
    );
    let records = load_python_records(&lex);
    assert!(!has_node(&records, "pkg.helper.help_me"));
    assert!(has_node(&records, "pkg.renamed_helper.help_me"));

    // Delete renamed file.
    fs::remove_file(repo.join("pkg/renamed_helper.py")).unwrap();
    let deleted = lex.scan().unwrap();
    assert_ne!(deleted.snapshot_id, renamed.snapshot_id);
    let records = load_python_records(&lex);
    assert!(!has_node(&records, "pkg.renamed_helper.help_me"));
    assert!(!lex.state_root().join("repo").exists());
}

#[test]
fn direct_scan_tracks_pyproject_semantic_config_and_watch_paths() {
    let root = TestDirectory::new("source-state-pyproject-watch");
    let repo = root.path.join("repo");
    let adapters = root.path.join("adapters");
    fs::create_dir_all(adapters.join("python")).unwrap();

    write(&repo, "pyproject.toml", "[project]\nname = \"demo\"\n");
    write(&repo, "app.py", "def main():\n    return 1\n");

    let mut host = AdapterHost::new(&adapters);
    host.register("python", Arc::new(PythonAdapter));
    let languages = vec!["python".to_owned()];

    let (lex, init_report) =
        Lexicon::initialize_with_host_and_languages(&repo, host, &languages).unwrap();

    // Watch-mode scan_paths updates a single modified file cleanly.
    write(
        &repo,
        "app.py",
        "def main():\n    return 1\n\ndef watch_added():\n    return 2\n",
    );
    let watch_report = lex.scan_paths(&[PathBuf::from("app.py")]).unwrap();
    assert_ne!(watch_report.snapshot_id, init_report.snapshot_id);
    assert!(has_node(&load_python_records(&lex), "app.watch_added"));

    // Editing pyproject.toml changes the semantic config fingerprint and triggers re-scan.
    write(
        &repo,
        "pyproject.toml",
        "[project]\nname = \"demo\"\ndependencies = [\"requests>=2.0\"]\n",
    );
    let config_report = lex.scan().unwrap();
    assert_ne!(config_report.snapshot_id, watch_report.snapshot_id);
    assert_eq!(config_report.languages, vec!["python"]);
}

#[test]
fn doctor_verifies_source_state_and_fails_closed_on_corruption() {
    let root = TestDirectory::new("source-state-doctor");
    let repo = root.path.join("repo");
    let adapters = root.path.join("adapters");
    fs::create_dir_all(adapters.join("python")).unwrap();

    write(&repo, "app.py", "def run():\n    return 1\n");

    let mut host = AdapterHost::new(&adapters);
    host.register("python", Arc::new(PythonAdapter));
    let languages = vec!["python".to_owned()];
    let (lex, _) = Lexicon::initialize_with_host_and_languages(&repo, host, &languages).unwrap();

    let healthy = doctor(&repo).unwrap();
    assert!(
        healthy.is_healthy(),
        "expected healthy doctor report: {:?}",
        healthy.failures().collect::<Vec<_>>()
    );

    // Corrupt .lexicon/source-state-v1 and verify doctor catches it.
    fs::write(lex.state_root().join("source-state-v1"), b"BADMAGIC").unwrap();
    let corrupted = doctor(&repo).unwrap();
    assert!(
        !corrupted.is_healthy(),
        "doctor must fail closed when source-state-v1 is corrupted"
    );
}

#[test]
fn direct_scan_paths_enforces_boundaries_filters_unsupported_and_prunes_deleted_dirs() {
    let root = TestDirectory::new("source-state-scan-paths-hardening");
    let repo = root.path.join("repo");
    let adapters = root.path.join("adapters");
    fs::create_dir_all(adapters.join("python")).unwrap();

    write(&root.path, "outside.py", "def leaked():\n    return 0\n");
    write(&repo, "pkg/__init__.py", "");
    write(&repo, "pkg/mod_a.py", "def mod_a():\n    return 1\n");
    write(&repo, "README.md", "# readme\n");

    let mut host = AdapterHost::new(&adapters);
    host.register("python", Arc::new(PythonAdapter));
    let languages = vec!["python".to_owned()];

    let (lex, init_report) =
        Lexicon::initialize_with_host_and_languages(&repo, host, &languages).unwrap();

    // Relative path traversal outside repository root must fail closed.
    let escape_err = lex
        .scan_paths(&[PathBuf::from("../outside.py")])
        .unwrap_err();
    assert!(
        escape_err.to_string().contains("outside repository"),
        "expected outside-repository error, got: {escape_err}"
    );

    // Unsupported files passed to scan_paths must not pollute source-state-v1 or republish.
    let readme_report = lex.scan_paths(&[PathBuf::from("README.md")]).unwrap();
    assert_eq!(readme_report.snapshot_id, init_report.snapshot_id);
    assert!(readme_report.changed.is_empty());

    // Deleting a directory and notifying scan_paths with that directory path must remove
    // all nested file entries from the snapshot.
    fs::remove_dir_all(repo.join("pkg")).unwrap();
    let deleted_dir = lex.scan_paths(&[PathBuf::from("pkg")]).unwrap();
    assert_ne!(deleted_dir.snapshot_id, init_report.snapshot_id);
    let (_, manifest) = lex.store().current().unwrap();
    assert!(
        manifest.language("python").is_none(),
        "deleted pkg/ directory should remove all python files from manifest"
    );
}

fn load_python_records(lex: &Lexicon) -> Vec<FactRecord> {
    let (_, manifest) = lex.store().current().unwrap();
    let entry = manifest.language("python").unwrap();
    let mut records = Vec::new();
    for file in entry.files.as_deref().unwrap_or_default() {
        let loaded = lex.store().load_object(&file.object_id).unwrap();
        records.extend(loaded.records);
    }
    if !entry.shared_object_id.is_empty() {
        let loaded = lex.store().load_object(&entry.shared_object_id).unwrap();
        records.extend(loaded.records);
    }
    records
}

fn has_node(records: &[FactRecord], qname: &str) -> bool {
    records.iter().any(|record| match record {
        FactRecord::Node(node) => node.qualified_name == qname,
        _ => false,
    })
}

fn write(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}
