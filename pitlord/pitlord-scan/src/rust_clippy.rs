use std::collections::BTreeMap;
use std::io::{BufRead, Cursor};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use pitlord_core::process::{ProcessOutput, run_command_with_timeout};
use pitlord_core::{
    Applicability, Disposition, Evidence, Finding, PitlordError, Scope, Severity, SourceSpan,
    SuggestedFix, TextEdit, finding_id,
};
use serde::Deserialize;

use crate::analyzer::{Analyzer, AnalyzerContext, AnalyzerMetadata};
use crate::prepared::normalized_unit_path;

pub const ANALYZER_CLIPPY: &str = "clippy";
pub const DEFAULT_CLIPPY_TIMEOUT: Duration = Duration::from_secs(4 * 60);

pub trait ClippyCommandRunner: Send + Sync {
    fn run(
        &self,
        cwd: &Path,
        program: &str,
        args: &[&str],
        timeout: Duration,
    ) -> Result<ProcessOutput, PitlordError>;
}

#[derive(Debug, Default)]
pub struct StdClippyCommandRunner;

impl ClippyCommandRunner for StdClippyCommandRunner {
    fn run(
        &self,
        cwd: &Path,
        program: &str,
        args: &[&str],
        timeout: Duration,
    ) -> Result<ProcessOutput, PitlordError> {
        run_command_with_timeout(program, args, Some(cwd), timeout)
    }
}

#[derive(Debug, Default)]
pub struct RustClippyAnalyzer;

impl Analyzer for RustClippyAnalyzer {
    fn metadata(&self) -> AnalyzerMetadata {
        AnalyzerMetadata {
            id: ANALYZER_CLIPPY.to_owned(),
            category: "lint".to_owned(),
            language: "rust".to_owned(),
            requires_graph: false,
            requires_prepared_graph: false,
            capabilities: Vec::new(),
        }
    }

    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
        analyze_clippy_with_runner(&StdClippyCommandRunner, ctx)
    }
}

pub fn analyze_clippy_with_runner(
    runner: &dyn ClippyCommandRunner,
    ctx: &AnalyzerContext<'_>,
) -> Result<Vec<Finding>, PitlordError> {
    let raw_root = ctx.repo_root.to_string_lossy();
    let repository_root = if raw_root.trim().is_empty() {
        Path::new(".")
    } else {
        ctx.repo_root
    };
    let manifest = resolve_cargo_manifest(repository_root, ctx.path_prefix)?;
    let manifest_dir = manifest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let manifest_str = manifest.to_string_lossy();
    let timeout = ctx.timeout.unwrap_or(DEFAULT_CLIPPY_TIMEOUT);
    let output = runner
        .run(
            manifest_dir,
            "cargo",
            &[
                "clippy",
                "--manifest-path",
                manifest_str.as_ref(),
                "--message-format=json",
                "--all-targets",
                "--no-deps",
            ],
            timeout,
        )
        .map_err(|err| match err {
            PitlordError::Timeout(msg) => {
                PitlordError::timeout(format!("cargo clippy failed: {msg}"))
            }
            other => PitlordError::process(format!("cargo clippy failed: {other}")),
        })?;
    if !output.success {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let message = if !stderr.is_empty() {
            stderr
        } else if let Some(code) = output.status_code {
            format!("exit status {code}")
        } else {
            "terminated by signal".to_owned()
        };
        return Err(PitlordError::process(format!(
            "cargo clippy failed: {message}"
        )));
    }
    parse_clippy_output(
        &output.stdout,
        repository_root,
        manifest_dir,
        ctx.path_prefix,
    )
}

pub fn resolve_cargo_manifest(
    repository_root: &Path,
    path_prefix: &str,
) -> Result<PathBuf, PitlordError> {
    let abs_root = std::path::absolute(repository_root)
        .map_err(|err| PitlordError::io(format!("resolve repository root: {err}")))?;
    let root = clean_os_path(&abs_root);
    let mut start = root.clone();
    let prefix = normalized_unit_path(path_prefix);
    if !prefix.is_empty() && prefix != "." {
        for segment in prefix.split('/').filter(|s| !s.is_empty()) {
            start.push(segment);
        }
        if let Ok(meta) = std::fs::metadata(&start)
            && !meta.is_dir()
            && let Some(parent) = start.parent()
        {
            start = parent.to_path_buf();
        }
    }

    let mut directory = clean_os_path(&start);
    loop {
        let manifest = directory.join("Cargo.toml");
        if let Ok(meta) = std::fs::metadata(&manifest)
            && !meta.is_dir()
        {
            return Ok(manifest);
        }
        if same_path(&directory, &root) {
            break;
        }
        let Some(parent) = directory.parent() else {
            break;
        };
        if parent == directory || !path_within_root(&root, parent) {
            break;
        }
        directory = parent.to_path_buf();
    }
    Err(PitlordError::invalid(format!(
        "Cargo.toml was not found in {}",
        repository_root.display()
    )))
}

#[derive(Deserialize)]
struct CargoMessage {
    #[serde(default)]
    reason: String,
    #[serde(default)]
    message: CompilerDiagnostic,
}

#[derive(Default, Deserialize)]
struct CompilerDiagnostic {
    #[serde(default)]
    code: Option<DiagnosticCode>,
    #[serde(default)]
    level: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    spans: Vec<DiagnosticSpan>,
    #[serde(default)]
    children: Vec<CompilerDiagnostic>,
}

#[derive(Deserialize)]
struct DiagnosticCode {
    #[serde(default)]
    code: String,
}

#[derive(Default, Deserialize)]
struct DiagnosticSpan {
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    line_start: u32,
    #[serde(default)]
    line_end: u32,
    #[serde(default)]
    column_start: u32,
    #[serde(default)]
    column_end: u32,
    #[serde(default)]
    is_primary: bool,
    #[serde(default)]
    suggested_replacement: Option<String>,
    #[serde(default)]
    suggestion_applicability: Option<String>,
}

pub fn parse_clippy_output(
    output: &[u8],
    repository_root: &Path,
    manifest_directory: &Path,
    path_prefix: &str,
) -> Result<Vec<Finding>, PitlordError> {
    let mut by_id: BTreeMap<String, Finding> = BTreeMap::new();
    let reader = Cursor::new(output);
    for line_res in reader.lines() {
        let line = line_res
            .map_err(|err| PitlordError::io(format!("read cargo JSON output: {err}")))?;
        let message: CargoMessage = serde_json::from_str(&line)
            .map_err(|err| PitlordError::invalid(format!("decode cargo JSON output: {err}")))?;
        let Some(finding) = clippy_finding(&message, repository_root, manifest_directory) else {
            continue;
        };
        if !matches_path_prefix(&finding.scope.path, path_prefix) {
            continue;
        }
        by_id.insert(finding.id.clone(), finding);
    }
    Ok(by_id.into_values().collect())
}

fn clippy_finding(
    message: &CargoMessage,
    repository_root: &Path,
    manifest_directory: &Path,
) -> Option<Finding> {
    if message.reason != "compiler-message" {
        return None;
    }
    let code = message.message.code.as_ref()?;
    if !code.code.starts_with("clippy::") {
        return None;
    }
    let primary = primary_diagnostic_span(&message.message.spans)?;
    let path = clippy_repository_path(repository_root, manifest_directory, &primary.file_name);
    let location = source_span(primary, &path);
    let rule_id = code.code.clone();
    let scope_key = format!(
        "{path}\x00{}\x00{}\x00{}",
        primary.line_start, primary.column_start, message.message.message
    );
    let mut finding = Finding {
        id: finding_id(ANALYZER_CLIPPY, &format!("{rule_id}\x00{scope_key}")),
        rule_id: rule_id.clone(),
        analyzer: String::new(),
        detector: ANALYZER_CLIPPY.to_owned(),
        language: String::new(),
        category: String::new(),
        disposition: Disposition::Advisory,
        severity: clippy_severity(&message.message.level),
        scope: Scope {
            kind: "file".to_owned(),
            id: String::new(),
            path,
            name: String::new(),
        },
        location: Some(location),
        summary: message.message.message.clone(),
        rationale: String::new(),
        evidence: vec![Evidence {
            kind: "clippy".to_owned(),
            message: rule_id,
        }],
        required_outcome: String::new(),
        recommended_action: String::new(),
        suggested_fix: None,
    };
    finding.suggested_fix =
        clippy_suggested_fix(&message.message, repository_root, manifest_directory);
    Some(finding)
}

fn primary_diagnostic_span(spans: &[DiagnosticSpan]) -> Option<&DiagnosticSpan> {
    spans
        .iter()
        .find(|span| span.is_primary)
        .or_else(|| spans.first())
}

fn clippy_suggested_fix(
    diagnostic: &CompilerDiagnostic,
    repository_root: &Path,
    manifest_directory: &Path,
) -> Option<SuggestedFix> {
    for child in &diagnostic.children {
        let (edits, applicability) =
            suggested_edits(&child.spans, repository_root, manifest_directory);
        if !edits.is_empty() {
            return Some(SuggestedFix {
                message: child.message.clone(),
                applicability,
                edits,
            });
        }
    }
    let (edits, applicability) =
        suggested_edits(&diagnostic.spans, repository_root, manifest_directory);
    if edits.is_empty() {
        return None;
    }
    Some(SuggestedFix {
        message: "Apply Clippy suggestion".to_owned(),
        applicability,
        edits,
    })
}

fn suggested_edits(
    spans: &[DiagnosticSpan],
    repository_root: &Path,
    manifest_directory: &Path,
) -> (Vec<TextEdit>, Applicability) {
    let mut edits = Vec::new();
    let mut applicability = Applicability::Machine;
    for span in spans {
        let Some(replacement) = &span.suggested_replacement else {
            continue;
        };
        let path = clippy_repository_path(repository_root, manifest_directory, &span.file_name);
        edits.push(TextEdit {
            span: source_span(span, &path),
            replacement: replacement.clone(),
        });
        applicability = less_safe_applicability(
            applicability,
            clippy_applicability(span.suggestion_applicability.as_deref()),
        );
    }
    (edits, applicability)
}

fn source_span(span: &DiagnosticSpan, path: &str) -> SourceSpan {
    SourceSpan {
        path: path.to_owned(),
        start_line: span.line_start,
        start_column: span.column_start,
        end_line: span.line_end,
        end_column: span.column_end,
    }
}

fn clippy_repository_path(
    repository_root: &Path,
    manifest_directory: &Path,
    file_name: &str,
) -> String {
    let file_path = Path::new(file_name);
    let candidate = if file_path.is_absolute() {
        file_path.to_path_buf()
    } else {
        manifest_directory.join(file_path)
    };
    let abs_root = std::path::absolute(repository_root).unwrap_or_else(|_| repository_root.to_path_buf());
    let abs_candidate = std::path::absolute(&candidate).unwrap_or(candidate);
    let clean_root = clean_os_path(&abs_root);
    let clean_candidate = clean_os_path(&abs_candidate);
    if let Some(rel) = relative_path(&clean_root, &clean_candidate)
        && !rel.as_os_str().is_empty()
        && !starts_with_parent_dir(&rel)
    {
        return normalized_unit_path(&rel.to_string_lossy());
    }
    normalized_unit_path(file_name)
}

fn matches_path_prefix(path: &str, prefix: &str) -> bool {
    let prefix = normalized_unit_path(prefix);
    prefix.is_empty()
        || prefix == "."
        || path == prefix
        || path.starts_with(&format!("{prefix}/"))
}

fn clippy_severity(level: &str) -> Severity {
    match level {
        "error" => Severity::High,
        "warning" => Severity::Warning,
        "note" | "help" => Severity::Info,
        _ => Severity::Warning,
    }
}

fn clippy_applicability(value: Option<&str>) -> Applicability {
    match value {
        None => Applicability::Unspecified,
        Some("MachineApplicable") => Applicability::Machine,
        Some("MaybeIncorrect") => Applicability::Maybe,
        Some("HasPlaceholders") => Applicability::HasPlaceholders,
        Some("Unspecified") => Applicability::Unspecified,
        Some(_) => Applicability::Manual,
    }
}

fn less_safe_applicability(left: Applicability, right: Applicability) -> Applicability {
    if applicability_rank(right) > applicability_rank(left) {
        right
    } else {
        left
    }
}

fn applicability_rank(value: Applicability) -> u8 {
    match value {
        Applicability::Machine => 1,
        Applicability::Maybe => 2,
        Applicability::HasPlaceholders => 3,
        Applicability::Unspecified => 4,
        Applicability::Manual => 5,
    }
}

fn clean_os_path(path: &Path) -> PathBuf {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(Component::Normal(_)) => {
                    parts.pop();
                }
                Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
                _ => parts.push(component),
            },
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return PathBuf::from(".");
    }
    parts.into_iter().collect()
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left_clean = clean_os_path(left);
    let right_clean = clean_os_path(right);
    left_clean
        .to_string_lossy()
        .eq_ignore_ascii_case(&right_clean.to_string_lossy())
}

fn path_within_root(root: &Path, candidate: &Path) -> bool {
    let Some(rel) = relative_path(root, candidate) else {
        return false;
    };
    !starts_with_parent_dir(&rel)
}

fn starts_with_parent_dir(path: &Path) -> bool {
    matches!(path.components().next(), Some(Component::ParentDir))
}

fn relative_path(base: &Path, target: &Path) -> Option<PathBuf> {
    let base_comps: Vec<Component<'_>> = base.components().collect();
    let target_comps: Vec<Component<'_>> = target.components().collect();

    let mut common = 0usize;
    while common < base_comps.len()
        && common < target_comps.len()
        && components_equal(base_comps[common], target_comps[common])
    {
        common += 1;
    }

    if common == 0
        && (matches!(base_comps.first(), Some(Component::Prefix(_) | Component::RootDir))
            || matches!(
                target_comps.first(),
                Some(Component::Prefix(_) | Component::RootDir)
            ))
    {
        return None;
    }

    let mut out = PathBuf::new();
    for comp in &base_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            out.push("..");
        }
    }
    for comp in &target_comps[common..] {
        out.push(comp.as_os_str());
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    Some(out)
}

fn components_equal(left: Component<'_>, right: Component<'_>) -> bool {
    match (left, right) {
        (Component::Prefix(a), Component::Prefix(b)) => a
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()),
        (Component::Normal(a), Component::Normal(b)) => {
            if cfg!(windows) {
                a.to_string_lossy()
                    .eq_ignore_ascii_case(&b.to_string_lossy())
            } else {
                a == b
            }
        }
        _ => left == right,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use pitlord_core::Graph;

    use super::*;

    struct FakeClippyRunner {
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        success: bool,
        status_code: Option<i32>,
        err: Option<PitlordError>,
        captured: Mutex<Option<(PathBuf, String, Vec<String>, Duration)>>,
    }

    impl FakeClippyRunner {
        fn ok(stdout: Vec<u8>) -> Self {
            Self {
                stdout,
                stderr: Vec::new(),
                success: true,
                status_code: Some(0),
                err: None,
                captured: Mutex::new(None),
            }
        }

        fn failing(stderr: Vec<u8>, code: i32) -> Self {
            Self {
                stdout: Vec::new(),
                stderr,
                success: false,
                status_code: Some(code),
                err: None,
                captured: Mutex::new(None),
            }
        }
    }

    impl ClippyCommandRunner for FakeClippyRunner {
        fn run(
            &self,
            cwd: &Path,
            program: &str,
            args: &[&str],
            timeout: Duration,
        ) -> Result<ProcessOutput, PitlordError> {
            *self.captured.lock().unwrap() = Some((
                cwd.to_path_buf(),
                program.to_owned(),
                args.iter().map(|s| (*s).to_owned()).collect(),
                timeout,
            ));
            if let Some(err) = &self.err {
                return Err(PitlordError::process(err.to_string()));
            }
            Ok(ProcessOutput {
                status_code: self.status_code,
                success: self.success,
                stdout: self.stdout.clone(),
                stderr: self.stderr.clone(),
            })
        }
    }

    fn temp_repo_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pitlord-clippy-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn normalizes_and_deduplicates_diagnostics() {
        let repo = temp_repo_dir("dedupe");
        std::fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname='fixture'\nversion='0.1.0'\n",
        )
        .unwrap();

        let message = r#"{"reason":"compiler-message","message":{"code":{"code":"clippy::clone_on_copy"},"level":"warning","message":"using clone on a Copy type","spans":[{"file_name":"src/main.rs","line_start":3,"line_end":3,"column_start":18,"column_end":31,"is_primary":true,"suggested_replacement":null,"suggestion_applicability":null}],"children":[{"code":null,"level":"help","message":"try removing the clone call","spans":[{"file_name":"src/main.rs","line_start":3,"line_end":3,"column_start":18,"column_end":31,"is_primary":true,"suggested_replacement":"value","suggestion_applicability":"MachineApplicable"}],"children":[]}]}}"#;
        let payload = format!("{message}\n{message}\n{{\"reason\":\"build-finished\"}}\n");
        let runner = FakeClippyRunner::ok(payload.into_bytes());
        let graph = Graph::default();
        let ctx = AnalyzerContext {
            graph: &graph,
            prepared: None,
            path_prefix: ".",
            repo_root: &repo,
            snapshot_path: Path::new(""),
            timeout: None,
        };

        let findings = analyze_clippy_with_runner(&runner, &ctx).unwrap();
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.rule_id, "clippy::clone_on_copy");
        assert_eq!(finding.scope.path, "src/main.rs");
        assert_eq!(finding.location.as_ref().unwrap().start_line, 3);
        let fix = finding.suggested_fix.as_ref().unwrap();
        assert_eq!(fix.applicability, Applicability::Machine);
        assert_eq!(fix.edits.len(), 1);
        assert_eq!(fix.edits[0].replacement, "value");

        let (cwd, program, args, timeout) = runner.captured.lock().unwrap().clone().unwrap();
        assert_eq!(program, "cargo");
        assert!(args.iter().any(|a| a == "clippy"));
        assert_eq!(clean_os_path(&cwd), clean_os_path(&repo));
        assert_eq!(timeout, DEFAULT_CLIPPY_TIMEOUT);

        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn filters_path_prefix_and_walks_nested_manifest() {
        let repo = temp_repo_dir("prefix");
        let crate_dir = repo.join("crates").join("sub");
        std::fs::create_dir_all(&crate_dir).unwrap();
        std::fs::write(repo.join("Cargo.toml"), "[workspace]\n").unwrap();
        std::fs::write(crate_dir.join("Cargo.toml"), "[package]\nname='sub'\n").unwrap();

        let line = r#"{"reason":"compiler-message","message":{"code":{"code":"clippy::needless_return"},"level":"warning","message":"unneeded return","spans":[{"file_name":"src/main.rs","line_start":1,"line_end":1,"column_start":1,"column_end":7,"is_primary":true}],"children":[]}}"#;
        let runner = FakeClippyRunner::ok(format!("{line}\n").into_bytes());
        let graph = Graph::default();
        let ctx_miss = AnalyzerContext {
            graph: &graph,
            prepared: None,
            path_prefix: "tests",
            repo_root: &repo,
            snapshot_path: Path::new(""),
            timeout: Some(Duration::from_secs(30)),
        };
        assert!(analyze_clippy_with_runner(&runner, &ctx_miss).unwrap().is_empty());

        let ctx_hit = AnalyzerContext {
            graph: &graph,
            prepared: None,
            path_prefix: "crates/sub/src/main.rs",
            repo_root: &repo,
            snapshot_path: Path::new(""),
            timeout: Some(Duration::from_secs(30)),
        };
        let findings = analyze_clippy_with_runner(&runner, &ctx_hit).unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].scope.path, "crates/sub/src/main.rs");

        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn propagates_tool_failure_and_missing_manifest() {
        let repo = temp_repo_dir("fail");
        let graph = Graph::default();
        let ctx = AnalyzerContext {
            graph: &graph,
            prepared: None,
            path_prefix: ".",
            repo_root: &repo,
            snapshot_path: Path::new(""),
            timeout: None,
        };
        let missing = analyze_clippy_with_runner(&FakeClippyRunner::ok(Vec::new()), &ctx).unwrap_err();
        assert!(missing.to_string().contains("Cargo.toml was not found"));

        std::fs::write(repo.join("Cargo.toml"), "[workspace]\n").unwrap();
        let runner = FakeClippyRunner::failing(b"component unavailable".to_vec(), 1);
        let err = analyze_clippy_with_runner(&runner, &ctx).unwrap_err();
        assert!(err.to_string().contains("component unavailable"));

        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn folds_multi_edit_applicability_and_root_span_fallback() {
        let repo = temp_repo_dir("applicability");
        let line = r#"{"reason":"compiler-message","message":{"code":{"code":"clippy::manual_map"},"level":"error","message":"manual map","spans":[{"file_name":"src/lib.rs","line_start":10,"line_end":10,"column_start":1,"column_end":5,"is_primary":true,"suggested_replacement":"x","suggestion_applicability":"MachineApplicable"},{"file_name":"src/lib.rs","line_start":11,"line_end":11,"column_start":1,"column_end":5,"is_primary":false,"suggested_replacement":"y","suggestion_applicability":"MaybeIncorrect"}],"children":[]}}"#;
        let findings = parse_clippy_output(line.as_bytes(), &repo, &repo, ".").unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, Severity::High);
        let fix = findings[0].suggested_fix.as_ref().unwrap();
        assert_eq!(fix.message, "Apply Clippy suggestion");
        assert_eq!(fix.applicability, Applicability::Maybe);
        assert_eq!(fix.edits.len(), 2);
        let _ = std::fs::remove_dir_all(&repo);

        let meta = RustClippyAnalyzer.metadata();
        assert_eq!(meta.id, ANALYZER_CLIPPY);
        assert_eq!(meta.category, "lint");
        assert_eq!(meta.language, "rust");
        assert!(!meta.requires_graph);
        assert!(!meta.requires_prepared_graph);
    }
}
