use std::path::Path;
use std::time::Duration;

use pitlord_core::PitlordError;
use pitlord_core::process::{ProcessOutput, run_command_with_timeout};

use crate::model::Change;

const DEFAULT_GIT_TIMEOUT: Duration = Duration::from_secs(120);

/// Abstract Git working-tree and revision-range change collector.
pub trait ChangeDetector {
    fn load_changes(&self, repo: &Path, changed_from: &str) -> Result<Vec<Change>, PitlordError>;
}

/// Default `ChangeDetector` invoking `git` via `run_command_with_timeout`.
#[derive(Clone, Debug)]
pub struct GitCliChangeDetector {
    pub timeout: Duration,
}

impl GitCliChangeDetector {
    pub fn new(timeout: Duration) -> Self {
        Self { timeout }
    }
}

impl Default for GitCliChangeDetector {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_GIT_TIMEOUT,
        }
    }
}

impl ChangeDetector for GitCliChangeDetector {
    fn load_changes(&self, repo: &Path, changed_from: &str) -> Result<Vec<Change>, PitlordError> {
        load_changes(repo, changed_from, self.timeout)
    }
}

/// Loads tracked changes from `merge-base(changed_from, HEAD)` through working tree plus untracked non-ignored files.
pub fn load_changes(
    repo: &Path,
    changed_from: &str,
    timeout: Duration,
) -> Result<Vec<Change>, PitlordError> {
    if changed_from.trim().is_empty() {
        return Err(PitlordError::invalid("changed-from revision is required"));
    }
    let repo_arg = if repo.as_os_str().is_empty() {
        ".".to_owned()
    } else {
        repo.to_string_lossy().into_owned()
    };

    let merge_base_out = run_command_with_timeout(
        "git",
        &["-C", &repo_arg, "merge-base", changed_from, "HEAD"],
        None,
        timeout,
    )?;
    if !merge_base_out.success {
        return Err(PitlordError::process(format!(
            "resolve Git merge base from \"{changed_from}\": {}",
            failure_detail(&merge_base_out)
        )));
    }
    let merge_base = String::from_utf8_lossy(&merge_base_out.stdout)
        .trim()
        .to_owned();
    if merge_base.is_empty() {
        return Err(PitlordError::process(format!(
            "resolve Git merge base from \"{changed_from}\": empty result"
        )));
    }

    let diff_out = run_command_with_timeout(
        "git",
        &[
            "-C",
            &repo_arg,
            "diff",
            "--name-status",
            "-z",
            "--find-renames",
            &merge_base,
            "--",
        ],
        None,
        timeout,
    )?;
    if !diff_out.success {
        return Err(PitlordError::process(format!(
            "read Git changes from \"{changed_from}\": {}",
            failure_detail(&diff_out)
        )));
    }
    let mut changes = parse_changes(&diff_out.stdout);

    let untracked_out = run_command_with_timeout(
        "git",
        &[
            "-C",
            &repo_arg,
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
        ],
        None,
        timeout,
    )?;
    if !untracked_out.success {
        return Err(PitlordError::process(format!(
            "read untracked Git paths: {}",
            failure_detail(&untracked_out)
        )));
    }
    for segment in untracked_out.stdout.split(|&b| b == 0) {
        let path = String::from_utf8_lossy(segment).trim().to_owned();
        if !path.is_empty() {
            changes.push(Change {
                status: "A".to_owned(),
                path,
                old_path: String::new(),
            });
        }
    }

    Ok(changes)
}

/// Parses `git diff --name-status -z --find-renames` NUL-delimited output.
pub fn parse_changes(output: &[u8]) -> Vec<Change> {
    let parts: Vec<String> = output
        .split(|&b| b == 0)
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();
    let mut changes = Vec::new();
    let mut index = 0usize;
    while index < parts.len() {
        let status = parts[index].trim().to_owned();
        index += 1;
        if status.is_empty() || index >= parts.len() {
            continue;
        }
        if status.starts_with('R') || status.starts_with('C') {
            if index + 1 >= parts.len() {
                break;
            }
            let old_path = parts[index].clone();
            let new_path = parts[index + 1].clone();
            index += 2;
            changes.push(Change {
                status,
                path: new_path,
                old_path,
            });
            continue;
        }
        let path = parts[index].clone();
        index += 1;
        let old_path = if status.starts_with('D') {
            path.clone()
        } else {
            String::new()
        };
        changes.push(Change {
            status,
            path,
            old_path,
        });
    }
    changes
}

fn failure_detail(output: &ProcessOutput) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if !stderr.is_empty() {
        return stderr;
    }
    match output.status_code {
        Some(code) => format!("exit status {code}"),
        None => "terminated by signal".to_owned(),
    }
}
