use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use crate::arcana::path_arg;
use crate::catalog::{Arguments, Fields};
use crate::lexicon::Capture;
use crate::workspace::{Workspace, check_document, confined, digest, relative, small_file};
use crate::{Error, Result};

pub(crate) fn uses_clippy(args: &Fields) -> bool {
    args.words("analyzers")
        .iter()
        .any(|name| matches!(name.as_str(), "clippy" | "all"))
}

pub(crate) fn run(workspace: &Workspace, name: &str, options: &Fields) -> Result<Value> {
    let command = name
        .trim_start_matches("warlock_pitlord_")
        .replace('_', "-");
    let mut args = vec![command.clone()];
    let mut output = json!({});
    let format = options.word("format").unwrap_or("json");
    let allow_gate = matches!(
        command.as_str(),
        "scan" | "check" | "diff" | "calibrate" | "verify-mutation"
    );

    match command.as_str() {
        "schema" => args.extend(["--kind".into(), options.word("kind").unwrap().into()]),
        "validate" => {
            let file = workspace.file(options.word("path").unwrap())?;
            let kind = options.word("kind").unwrap();
            if kind == "policy" {
                policy_inputs(workspace, &file, None)?;
            }
            args.extend([format!("--{kind}"), path_arg(&file)?]);
        }
        "generate" => args.extend([
            "--homunculus-manifest".into(),
            path_arg(&workspace.file(options.word("manifest").unwrap())?)?,
        ]),
        _ => {
            args.extend(["--repo".into(), path_arg(&workspace.root)?]);
            if matches!(command.as_str(), "diff" | "verify-mutation") {
                let (before, before_path) = workspace.graph_snapshot(options.word("before"))?;
                let (after, after_path) = workspace.graph_snapshot(options.word("after"))?;
                output["before"] = json!(before);
                output["after"] = json!(after);
                let flags = if command == "diff" {
                    ["--before-snapshot", "--after-snapshot"]
                } else {
                    ["--baseline-snapshot", "--mutated-snapshot"]
                };
                args.extend([
                    flags[0].into(),
                    path_arg(&before_path)?,
                    flags[1].into(),
                    path_arg(&after_path)?,
                ]);
            } else if command != "scan" || options.words("analyzers") != ["clippy"] {
                let (id, path) = workspace.graph_snapshot(options.word("snapshot"))?;
                output["snapshot"] = json!(id);
                args.extend(["--snapshot".into(), path_arg(&path)?]);
            }
            if command == "scan" {
                let analyzers = options.words("analyzers");
                args.extend([
                    "--analyzers".into(),
                    if analyzers.is_empty() {
                        "architecture,semantic".to_owned()
                    } else {
                        analyzers.join(",")
                    },
                ]);
                if uses_clippy(options) {
                    let manifest = pitlord_scan::rust_clippy::resolve_cargo_manifest(
                        &workspace.root,
                        options.word("path_prefix").unwrap_or("."),
                    )
                    .map_err(failure)?;
                    inside(&workspace.root, &manifest)?;
                }
            }
            for (key, flag) in [
                ("policy", "--policy"),
                ("baseline", "--baseline"),
                ("reference", "--reference"),
                (
                    "manifest",
                    if command == "verify-mutation" {
                        "--manifest"
                    } else {
                        "--homunculus-manifest"
                    },
                ),
            ] {
                if let Some(value) = options.word(key) {
                    let file = workspace.file(value)?;
                    if key == "policy" {
                        policy_inputs(workspace, &file, None)?;
                    }
                    args.extend([flag.into(), path_arg(&file)?]);
                }
            }
            for path in options
                .words("scope")
                .into_iter()
                .chain(options.words("scope_exclude"))
                .chain(options.word("path_prefix").map(str::to_owned))
            {
                if path.contains(',') {
                    return Err(Error::new(
                        "invalid_path",
                        "Supply each scope path separately.",
                    ));
                }
                confined(&workspace.root, relative(&path)?)?;
            }
            if command != "baseline" {
                args.extend(["--format".into(), format.into()]);
            }
            options.flags(
                &[
                    ("path_prefix", "--path-prefix"),
                    ("relations", "--relations"),
                    ("min_community_size", "--min-community-size"),
                    ("limit", "--limit"),
                    ("jobs", "--jobs"),
                    ("guard_analyzers", "--guard-analyzers"),
                    ("full", "--full"),
                    ("scope", "--scope"),
                    ("scope_exclude", "--scope-exclude"),
                    ("ownership_kinds", "--ownership-kinds"),
                    ("example_limit", "--example-limit"),
                    ("fail_on_mismatch", "--fail-on-mismatch"),
                    ("skip_revision_check", "--skip-revision-check"),
                ],
                &mut args,
            );
        }
    }
    let mut stdout = Capture::default();
    let mut stderr = Capture::default();
    let code = pitlord_cli::run_with_writers(&args, &mut stdout, &mut stderr).map_err(failure)?;
    let text = stdout.text();
    let warnings = stderr.text();
    if code != 0 && !(code == 1 && allow_gate) {
        return Err(Error::new("command_failed", warnings.trim()));
    }
    output["passed"] = json!(code == 0);
    output["exit_code"] = json!(code);
    output["warnings"] = json!(warnings.lines().collect::<Vec<_>>());
    if options.enabled("save_report") {
        let artifact = workspace.artifact_dir("report-")?;
        let report = artifact.path().join(format!("{command}.{format}"));
        fs::write(&report, &text)?;
        let _ = artifact.keep();
        output["artifact"] = workspace.artifact(&report);
    }
    output["result"] = if command == "validate" || format == "dot" {
        json!(text.trim())
    } else {
        serde_json::from_str(&text)?
    };
    Ok(output)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PolicySave {
    pub target: PathBuf,
    pub candidate: Vec<u8>,
    expected: Option<String>,
    includes: BTreeMap<PathBuf, String>,
}

pub(crate) fn prepare_save(workspace: &Workspace, args: &Fields) -> Result<PolicySave> {
    let path = relative(args.word("path").unwrap())?;
    let target = confined(&workspace.root, path)?;
    if path
        .components()
        .find_map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .is_none_or(|name| {
            [".lexicon", ".arcana", ".git"]
                .iter()
                .any(|reserved| name.eq_ignore_ascii_case(reserved))
        })
        || !target.parent().is_some_and(Path::is_dir)
    {
        return Err(Error::new(
            "invalid_path",
            "Choose a file in an existing repository directory outside managed state.",
        ));
    }
    let expected = args.word("expected_sha256").map(str::to_owned);
    let actual = match small_file(&target) {
        Ok(bytes) => Some(digest(&bytes)),
        Err(error) if error.code == "missing_file" => None,
        Err(error) => return Err(error),
    };
    if actual != expected {
        return Err(Error::new(
            "changed_destination",
            "Review the existing file and supply its current SHA-256.",
        ));
    }
    let mut document = args["document"].clone();
    document.sort_all_objects();
    let mut candidate = serde_json::to_vec_pretty(&document)?;
    candidate.push(b'\n');
    let candidate = check_document(candidate)?;
    let includes = if args.word("kind") == Some("policy") {
        let includes = policy_inputs(workspace, &target, Some(&candidate))?;
        pitlord_policy::load::load_candidate(&target, Some(serde_json::from_slice(&candidate)?))
            .map_err(failure)?;
        includes
    } else {
        pitlord_policy::baseline::validate(&serde_json::from_slice(&candidate)?)
            .map_err(failure)?;
        BTreeMap::new()
    };
    Ok(PolicySave {
        target,
        candidate,
        expected,
        includes,
    })
}

pub(crate) fn save(workspace: &Workspace, args: &Fields, approved: PolicySave) -> Result<Value> {
    if prepare_save(workspace, args)? != approved {
        return Err(Error::new(
            "changed_destination",
            "The policy inputs changed. Review the candidate again.",
        ));
    }
    let mut file = tempfile::Builder::new()
        .prefix(".warlock-policy-")
        .tempfile_in(approved.target.parent().unwrap())?;
    file.write_all(&approved.candidate)?;
    file.as_file().sync_all()?;
    if prepare_save(workspace, args)? != approved {
        return Err(Error::new(
            "changed_destination",
            "The policy inputs changed. Review the candidate again.",
        ));
    }
    if approved.expected.is_some() {
        file.persist(&approved.target)
            .map_err(|error| error.error)?;
    } else {
        file.persist_noclobber(&approved.target)
            .map_err(|error| Error::new("changed_destination", error.error))?;
    }
    Ok(json!({"path": args.word("path").unwrap(), "sha256": digest(&approved.candidate)}))
}

fn policy_inputs(
    workspace: &Workspace,
    path: &Path,
    candidate: Option<&[u8]>,
) -> Result<BTreeMap<PathBuf, String>> {
    let mut pending = vec![(path.to_owned(), candidate)];
    let mut visited = BTreeMap::new();
    while let Some((path, candidate)) = pending.pop() {
        if visited.contains_key(&path) {
            continue;
        }
        if visited.len() >= 64 || pending.len() > 64 {
            return Err(Error::new(
                "limit_exceeded",
                "A policy evaluation can read at most 64 policy files.",
            ));
        }
        let root = if path.starts_with(&workspace.root) {
            &workspace.root
        } else {
            &workspace.data
        };
        let path = inside(root, &path)?;
        let bytes = candidate
            .map(ToOwned::to_owned)
            .map_or_else(|| small_file(&path), Ok)?;
        let document: pitlord_policy::Document = serde_json::from_slice(&bytes)?;
        visited.insert(path.clone(), digest(&bytes));
        for include in &document.includes {
            let include = include.trim();
            if include.is_empty() {
                continue;
            }
            let target = absolute_child(path.parent().unwrap(), Path::new(include));
            pending.push((inside(root, &target)?, None));
        }
    }
    Ok(visited)
}

fn absolute_child(parent: &Path, path: &Path) -> PathBuf {
    let mut path_buf = PathBuf::new();
    for part in parent.join(path).components() {
        match part {
            Component::ParentDir => {
                path_buf.pop();
            }
            Component::CurDir => {}
            _ => path_buf.push(part.as_os_str()),
        }
    }
    path_buf
}

fn inside(root: &Path, path: &Path) -> Result<PathBuf> {
    let relative = path.strip_prefix(root).map_err(|_| {
        Error::new(
            "invalid_path",
            "Policy inputs and Cargo manifests must remain inside their approved root.",
        )
    })?;
    confined(root, relative)
}

fn failure(error: impl std::fmt::Display) -> Error {
    Error::new("command_failed", error)
}
