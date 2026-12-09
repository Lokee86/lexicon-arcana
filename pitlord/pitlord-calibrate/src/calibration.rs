use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::time::Duration;

use pitlord_core::path::posix_clean;
use pitlord_core::process::{ProcessOutput, run_command_with_timeout};
use pitlord_core::{Finding, PitlordError, ScanResult, Severity, SourceSpan, sha256_hex};
use serde::{Deserialize, Deserializer, Serialize};

pub const SCHEMA: &str = "pitlord.calibration.v1";
const DEFAULT_GIT_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FindingExpectation {
    Required,
    Absent,
    Allowed,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum Outcome {
    #[serde(rename = "true-positive")]
    TruePositive,
    #[serde(rename = "true-negative")]
    TrueNegative,
    #[serde(rename = "false-positive")]
    FalsePositive,
    #[serde(rename = "false-negative")]
    FalseNegative,
    #[serde(rename = "allowed-found")]
    AllowedFound,
    #[serde(rename = "allowed-quiet")]
    AllowedQuiet,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TruePositive => "true-positive",
            Self::TrueNegative => "true-negative",
            Self::FalsePositive => "false-positive",
            Self::FalseNegative => "false-negative",
            Self::AllowedFound => "allowed-found",
            Self::AllowedQuiet => "allowed-quiet",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocationExpectation {
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub start_line: i64,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub start_column: i64,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub end_line: i64,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub end_column: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expectation {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path_prefix: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<LocationExpectation>,
    pub class: String,
    pub finding: FindingExpectation,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_severity"
    )]
    pub min_severity: Option<Severity>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_severity"
    )]
    pub max_severity: Option<Severity>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub schema: String,
    pub corpus: String,
    pub source_revision: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub worktree_diff_sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detector: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub analyzer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rule_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub require_fully_labelled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path_prefix: String,
    pub expectations: Vec<Expectation>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub class: String,
    pub finding: FindingExpectation,
    pub outcome: Outcome,
    pub matched_findings: Vec<Finding>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub severity_mismatch: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub expectations: usize,
    pub required: usize,
    pub absent: usize,
    pub allowed: usize,
    pub true_positive: usize,
    pub true_negative: usize,
    pub false_positive: usize,
    pub false_negative: usize,
    pub severity_mismatches: usize,
    pub unlabelled_findings: usize,
    pub labeled_precision: f64,
    pub labeled_recall: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Result {
    pub schema: String,
    pub corpus: String,
    pub source_revision: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detector: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub analyzer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rule_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub require_fully_labelled: bool,
    pub items: Vec<Item>,
    pub unlabelled_findings: Vec<Finding>,
    pub summary: Summary,
}

impl Reference {
    pub fn target_analyzer_id(&self) -> &str {
        let analyzer = self.analyzer.trim();
        if !analyzer.is_empty() {
            analyzer
        } else {
            self.detector.trim()
        }
    }
}

impl Result {
    pub fn has_mismatch(&self) -> bool {
        self.summary.false_positive > 0
            || self.summary.false_negative > 0
            || self.summary.severity_mismatches > 0
            || (self.require_fully_labelled && self.summary.unlabelled_findings > 0)
    }
}

fn is_zero_i64(value: &i64) -> bool {
    *value == 0
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn deserialize_optional_severity<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<Severity>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    match raw.as_deref() {
        None | Some("") => Ok(None),
        Some("info") => Ok(Some(Severity::Info)),
        Some("warning") => Ok(Some(Severity::Warning)),
        Some("high") => Ok(Some(Severity::High)),
        Some("critical") => Ok(Some(Severity::Critical)),
        Some(_) => Err(serde::de::Error::custom("invalid severity constraint")),
    }
}

pub fn load_reference(path: &Path) -> std::result::Result<Reference, PitlordError> {
    let file = File::open(path)
        .map_err(|e| PitlordError::io(format!("open calibration reference: {e}")))?;
    decode_reference(BufReader::new(file))
}

pub fn decode_reference(reader: impl Read) -> std::result::Result<Reference, PitlordError> {
    let reference: Reference = serde_json::from_reader(reader)
        .map_err(|e| PitlordError::invalid(format!("decode calibration reference: {e}")))?;
    validate_reference(&reference)?;
    Ok(reference)
}

pub fn validate_reference(reference: &Reference) -> std::result::Result<(), PitlordError> {
    if reference.schema != SCHEMA {
        return Err(PitlordError::invalid(format!(
            "unsupported calibration schema {:?}",
            reference.schema
        )));
    }
    if reference.corpus.trim().is_empty() {
        return Err(PitlordError::invalid("calibration corpus is required"));
    }
    if reference.source_revision.trim().is_empty() {
        return Err(PitlordError::invalid(
            "calibration source_revision is required",
        ));
    }
    if !reference.worktree_diff_sha256.is_empty() && !valid_sha256(&reference.worktree_diff_sha256)
    {
        return Err(PitlordError::invalid(
            "calibration worktree_diff_sha256 must be 64 hexadecimal characters",
        ));
    }
    let detector = reference.detector.trim();
    let analyzer = reference.analyzer.trim();
    if detector.is_empty() == analyzer.is_empty() {
        return Err(PitlordError::invalid(
            "calibration requires exactly one of detector or analyzer",
        ));
    }
    if analyzer.is_empty()
        && (!reference.rule_id.trim().is_empty() || !reference.language.trim().is_empty())
    {
        return Err(PitlordError::invalid(
            "calibration rule_id and language require analyzer targeting",
        ));
    }
    if reference.expectations.is_empty() {
        return Err(PitlordError::invalid(
            "calibration expectations are required",
        ));
    }
    let mut seen = HashSet::with_capacity(reference.expectations.len());
    for (index, expectation) in reference.expectations.iter().enumerate() {
        validate_expectation(expectation)
            .map_err(|e| PitlordError::invalid(format!("expectation {index}: {e}")))?;
        if !seen.insert(expectation.id.as_str()) {
            return Err(PitlordError::invalid(format!(
                "duplicate calibration expectation id {:?}",
                expectation.id
            )));
        }
    }
    Ok(())
}

fn validate_expectation(expectation: &Expectation) -> std::result::Result<(), PitlordError> {
    if expectation.id.trim().is_empty() {
        return Err(PitlordError::invalid("id is required"));
    }
    if expectation.path.is_empty() == expectation.path_prefix.is_empty() {
        return Err(PitlordError::invalid(
            "exactly one of path or path_prefix is required",
        ));
    }
    if !expectation.path.is_empty() {
        validate_relative_path(&expectation.path)
            .map_err(|e| PitlordError::invalid(format!("path: {e}")))?;
    }
    if !expectation.path_prefix.is_empty() && expectation.path_prefix.trim() != "." {
        validate_relative_path(&expectation.path_prefix)
            .map_err(|e| PitlordError::invalid(format!("path_prefix: {e}")))?;
    }
    if let Some(location) = &expectation.location {
        if expectation.path.is_empty() {
            return Err(PitlordError::invalid("location requires exact path"));
        }
        validate_location(location).map_err(|e| PitlordError::invalid(format!("location: {e}")))?;
    }
    if expectation.class.trim().is_empty() {
        return Err(PitlordError::invalid("class is required"));
    }
    if expectation.finding == FindingExpectation::Absent
        && (expectation.min_severity.is_some() || expectation.max_severity.is_some())
    {
        return Err(PitlordError::invalid(
            "absent finding expectation cannot constrain severity",
        ));
    }
    Ok(())
}

fn validate_location(location: &LocationExpectation) -> std::result::Result<(), PitlordError> {
    if location.start_line <= 0 {
        return Err(PitlordError::invalid("start_line must be positive"));
    }
    if location.start_column < 0 || location.end_line < 0 || location.end_column < 0 {
        return Err(PitlordError::invalid(
            "columns and end_line must not be negative",
        ));
    }
    if location.end_line > 0 && location.end_line < location.start_line {
        return Err(PitlordError::invalid(
            "end_line must not precede start_line",
        ));
    }
    Ok(())
}

fn validate_relative_path(value: &str) -> std::result::Result<(), PitlordError> {
    let normalized = value.trim().replace('\\', "/");
    let cleaned = posix_clean(&normalized);
    if cleaned == "."
        || cleaned == ".."
        || cleaned.starts_with("../")
        || cleaned.starts_with('/')
    {
        return Err(PitlordError::invalid("must be a repository-relative path"));
    }
    Ok(())
}

fn valid_sha256(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Abstract Git revision and tracked worktree diff resolver.
pub trait RevisionResolver {
    fn resolve_head(&self, repo: &Path) -> std::result::Result<String, PitlordError>;
    fn resolve_worktree_diff_sha256(&self, repo: &Path)
    -> std::result::Result<String, PitlordError>;
}

/// Default `RevisionResolver` invoking `git` via `run_command_with_timeout`.
#[derive(Clone, Debug)]
pub struct GitRevisionResolver {
    pub command: String,
    pub timeout: Duration,
}

impl GitRevisionResolver {
    pub fn new(timeout: Duration) -> Self {
        Self {
            command: String::new(),
            timeout,
        }
    }

    pub fn with_command(mut self, command: impl Into<String>) -> Self {
        self.command = command.into();
        self
    }

    fn command_name(&self) -> &str {
        let trimmed = self.command.trim();
        if trimmed.is_empty() { "git" } else { trimmed }
    }
}

impl Default for GitRevisionResolver {
    fn default() -> Self {
        Self::new(DEFAULT_GIT_TIMEOUT)
    }
}

impl RevisionResolver for GitRevisionResolver {
    fn resolve_head(&self, repo: &Path) -> std::result::Result<String, PitlordError> {
        let repo_arg = repo_arg(repo);
        let output = run_command_with_timeout(
            self.command_name(),
            &["-C", &repo_arg, "rev-parse", "HEAD"],
            None,
            self.timeout,
        )?;
        if !output.success {
            return Err(PitlordError::process(format!(
                "resolve corpus revision: {}",
                failure_detail(&output)
            )));
        }
        let revision = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if revision.is_empty() {
            return Err(PitlordError::process(
                "resolve corpus revision: git returned an empty revision",
            ));
        }
        Ok(revision)
    }

    fn resolve_worktree_diff_sha256(
        &self,
        repo: &Path,
    ) -> std::result::Result<String, PitlordError> {
        let repo_arg = repo_arg(repo);
        let output = run_command_with_timeout(
            self.command_name(),
            &[
                "-C",
                &repo_arg,
                "diff",
                "--binary",
                "--full-index",
                "--no-ext-diff",
                "HEAD",
                "--",
            ],
            None,
            self.timeout,
        )?;
        if !output.success {
            return Err(PitlordError::process(format!(
                "resolve corpus worktree diff: {}",
                failure_detail(&output)
            )));
        }
        Ok(sha256_hex(&output.stdout))
    }
}

fn repo_arg(repo: &Path) -> String {
    if repo.as_os_str().is_empty() {
        ".".to_owned()
    } else {
        repo.to_string_lossy().into_owned()
    }
}

fn failure_detail(output: &ProcessOutput) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if !stderr.is_empty() {
        return stderr;
    }
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !stdout.is_empty() {
        return stdout;
    }
    match output.status_code {
        Some(code) => format!("exit status {code}"),
        None => "terminated by signal".to_owned(),
    }
}

pub fn verify_revision(
    resolver: &dyn RevisionResolver,
    repo: &Path,
    expected: &str,
) -> std::result::Result<(), PitlordError> {
    let actual = resolver.resolve_head(repo)?;
    if !actual.trim().eq_ignore_ascii_case(expected.trim()) {
        return Err(PitlordError::invalid(format!(
            "calibration corpus revision mismatch: expected {expected}, got {actual}"
        )));
    }
    Ok(())
}

pub fn verify_worktree_diff(
    resolver: &dyn RevisionResolver,
    repo: &Path,
    expected: &str,
) -> std::result::Result<(), PitlordError> {
    let actual = resolver.resolve_worktree_diff_sha256(repo)?;
    if !actual.trim().eq_ignore_ascii_case(expected.trim()) {
        return Err(PitlordError::invalid(format!(
            "calibration corpus worktree diff mismatch: expected {expected}, got {actual}"
        )));
    }
    Ok(())
}

pub fn evaluate(reference: &Reference, scan_result: &ScanResult) -> Result {
    let mut expectations = reference.expectations.clone();
    expectations.sort_by(|a, b| a.id.cmp(&b.id));

    let mut items = Vec::with_capacity(expectations.len());
    let mut matched = HashSet::new();
    let mut summary = Summary {
        expectations: expectations.len(),
        ..Summary::default()
    };

    for expectation in &expectations {
        let (findings, indexes) = match_findings(reference, expectation, &scan_result.findings);
        for index in indexes {
            matched.insert(index);
        }
        let outcome = classify_outcome(expectation.finding, !findings.is_empty());
        let mismatch = severity_mismatch(expectation, &findings);
        let item = Item {
            id: expectation.id.clone(),
            class: expectation.class.clone(),
            finding: expectation.finding,
            outcome,
            matched_findings: findings,
            severity_mismatch: mismatch,
        };
        accumulate(&mut summary, &item);
        items.push(item);
    }

    let mut unlabelled = Vec::new();
    for (index, finding) in scan_result.findings.iter().enumerate() {
        if !matches_reference(reference, finding) {
            continue;
        }
        if !matched.contains(&index) {
            unlabelled.push(finding.clone());
        }
    }

    summary.unlabelled_findings = unlabelled.len();
    summary.labeled_precision = ratio(
        summary.true_positive,
        summary.true_positive + summary.false_positive,
    );
    summary.labeled_recall = ratio(
        summary.true_positive,
        summary.true_positive + summary.false_negative,
    );

    Result {
        schema: SCHEMA.to_owned(),
        corpus: reference.corpus.clone(),
        source_revision: reference.source_revision.clone(),
        detector: reference.detector.clone(),
        analyzer: reference.analyzer.clone(),
        rule_id: reference.rule_id.clone(),
        language: reference.language.clone(),
        require_fully_labelled: reference.require_fully_labelled,
        items,
        unlabelled_findings: unlabelled,
        summary,
    }
}

fn match_findings(
    reference: &Reference,
    expectation: &Expectation,
    findings: &[Finding],
) -> (Vec<Finding>, Vec<usize>) {
    let mut matched = Vec::new();
    let mut indexes = Vec::new();
    for (index, finding) in findings.iter().enumerate() {
        if !matches_reference(reference, finding)
            || !matches_path(expectation, &finding.scope.path)
            || !matches_location(expectation, finding.location.as_ref())
        {
            continue;
        }
        matched.push(finding.clone());
        indexes.push(index);
    }
    (matched, indexes)
}

fn matches_reference(reference: &Reference, finding: &Finding) -> bool {
    let detector = reference.detector.trim();
    if !detector.is_empty() && finding.detector != detector {
        return false;
    }
    let analyzer = reference.analyzer.trim();
    if !analyzer.is_empty() && finding.analyzer != analyzer {
        return false;
    }
    let rule_id = reference.rule_id.trim();
    if !rule_id.is_empty() && finding.rule_id != rule_id {
        return false;
    }
    let language = reference.language.trim();
    if !language.is_empty() && finding.language != language {
        return false;
    }
    true
}

fn matches_location(expectation: &Expectation, actual: Option<&SourceSpan>) -> bool {
    let Some(expected) = &expectation.location else {
        return true;
    };
    let Some(actual) = actual else {
        return false;
    };
    if normalize_path(&actual.path) != normalize_path(&expectation.path)
        || i64::from(actual.start_line) != expected.start_line
    {
        return false;
    }
    if expected.start_column > 0 && i64::from(actual.start_column) != expected.start_column {
        return false;
    }
    if expected.end_line > 0 && i64::from(actual.end_line) != expected.end_line {
        return false;
    }
    if expected.end_column > 0 && i64::from(actual.end_column) != expected.end_column {
        return false;
    }
    true
}

fn matches_path(expectation: &Expectation, value: &str) -> bool {
    let normalized = normalize_path(value);
    if !expectation.path.is_empty() {
        return normalized == normalize_path(&expectation.path);
    }
    let cleaned_prefix = normalize_path(&expectation.path_prefix);
    let prefix = cleaned_prefix.trim_end_matches('/');
    if prefix == "." {
        return true;
    }
    normalized == prefix || normalized.starts_with(&format!("{prefix}/"))
}

fn normalize_path(value: &str) -> String {
    let replaced = value.trim().replace('\\', "/");
    let cleaned = posix_clean(&replaced);
    cleaned.strip_prefix("./").unwrap_or(&cleaned).to_owned()
}

fn classify_outcome(expectation: FindingExpectation, found: bool) -> Outcome {
    match expectation {
        FindingExpectation::Required => {
            if found {
                Outcome::TruePositive
            } else {
                Outcome::FalseNegative
            }
        }
        FindingExpectation::Absent => {
            if found {
                Outcome::FalsePositive
            } else {
                Outcome::TrueNegative
            }
        }
        FindingExpectation::Allowed => {
            if found {
                Outcome::AllowedFound
            } else {
                Outcome::AllowedQuiet
            }
        }
    }
}

fn severity_mismatch(expectation: &Expectation, findings: &[Finding]) -> bool {
    if findings.is_empty() || expectation.finding == FindingExpectation::Absent {
        return false;
    }
    for finding in findings {
        if let Some(min) = expectation.min_severity
            && finding.severity.rank() < min.rank()
        {
            return true;
        }
        if let Some(max) = expectation.max_severity
            && finding.severity.rank() > max.rank()
        {
            return true;
        }
    }
    false
}

fn accumulate(summary: &mut Summary, item: &Item) {
    match item.finding {
        FindingExpectation::Required => summary.required += 1,
        FindingExpectation::Absent => summary.absent += 1,
        FindingExpectation::Allowed => summary.allowed += 1,
    }
    match item.outcome {
        Outcome::TruePositive => summary.true_positive += 1,
        Outcome::TrueNegative => summary.true_negative += 1,
        Outcome::FalsePositive => summary.false_positive += 1,
        Outcome::FalseNegative => summary.false_negative += 1,
        Outcome::AllowedFound | Outcome::AllowedQuiet => {}
    }
    if item.severity_mismatch {
        summary.severity_mismatches += 1;
    }
}

fn ratio(numerator: usize, denominator: usize) -> f64 {
    if denominator == 0 {
        1.0
    } else {
        numerator as f64 / denominator as f64
    }
}

pub fn format_calibration_text(result: &Result) -> String {
    let mut out = String::new();
    for item in &result.items {
        if item.outcome != Outcome::FalsePositive
            && item.outcome != Outcome::FalseNegative
            && !item.severity_mismatch
        {
            continue;
        }
        let _ = write!(
            out,
            "{} {} [{}]",
            item.outcome.as_str().to_ascii_uppercase(),
            item.id,
            item.class
        );
        if item.severity_mismatch {
            out.push_str(" severity-mismatch");
        }
        out.push('\n');
        for finding in &item.matched_findings {
            let _ = writeln!(out, "  {} {}", finding.severity.as_str(), finding.scope.path);
        }
    }
    if !result.unlabelled_findings.is_empty() {
        let _ = writeln!(
            out,
            "Unlabelled findings: {}",
            result.unlabelled_findings.len()
        );
        for finding in &result.unlabelled_findings {
            let _ = writeln!(out, "  {} {}", finding.severity.as_str(), finding.scope.path);
        }
    }
    let _ = writeln!(
        out,
        "Calibration {}: TP={} TN={} FP={} FN={} severity={} unlabelled={} precision={:.3} recall={:.3}",
        result.corpus,
        result.summary.true_positive,
        result.summary.true_negative,
        result.summary.false_positive,
        result.summary.false_negative,
        result.summary.severity_mismatches,
        result.summary.unlabelled_findings,
        result.summary.labeled_precision,
        result.summary.labeled_recall,
    );
    out
}

pub fn write_calibration_text(
    result: &Result,
    writer: &mut dyn Write,
) -> std::result::Result<(), PitlordError> {
    writer.write_all(format_calibration_text(result).as_bytes())?;
    Ok(())
}

pub fn write_calibration_json(
    result: &Result,
    writer: &mut dyn Write,
) -> std::result::Result<(), PitlordError> {
    serde_json::to_writer_pretty(&mut *writer, result)?;
    writer.write_all(b"\n")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use pitlord_core::{Disposition, SCAN_SCHEMA, Scope};

    use super::*;

    fn finding(detector: &str, severity: Severity, path: &str) -> Finding {
        Finding {
            id: String::new(),
            rule_id: String::new(),
            analyzer: String::new(),
            detector: detector.to_owned(),
            language: String::new(),
            category: String::new(),
            disposition: Disposition::Advisory,
            severity,
            scope: Scope {
                kind: "file".to_owned(),
                id: String::new(),
                path: path.to_owned(),
                name: String::new(),
            },
            location: None,
            summary: String::new(),
            rationale: String::new(),
            evidence: Vec::new(),
            required_outcome: String::new(),
            recommended_action: String::new(),
            suggested_fix: None,
        }
    }

    fn scan_result(findings: Vec<Finding>) -> ScanResult {
        ScanResult {
            schema: SCAN_SCHEMA.to_owned(),
            scope: Scope::default(),
            findings,
            summary: Default::default(),
        }
    }

    #[test]
    fn decode_reference_rejects_ambiguous_path_matcher() {
        let err = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "detector":"dependency-pressure",
                "expectations":[{
                    "id":"bad",
                    "path":"src/a.go",
                    "path_prefix":"src",
                    "class":"clean",
                    "finding":"absent"
                }]
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("exactly one"), "got {err}");
    }

    #[test]
    fn decode_reference_accepts_root_prefix_and_worktree_diff_hash() {
        let json = format!(
            r#"{{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "worktree_diff_sha256":"{}",
                "detector":"symbol-intermediary-bypass",
                "expectations":[{{"id":"clean","path_prefix":".","class":"clean","finding":"absent"}}]
            }}"#,
            "a".repeat(64)
        );
        let reference = decode_reference(json.as_bytes()).unwrap();
        assert_eq!(reference.worktree_diff_sha256, "a".repeat(64));
        assert_eq!(reference.expectations[0].path_prefix, ".");
    }

    #[test]
    fn decode_reference_rejects_invalid_worktree_diff_hash() {
        let err = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "worktree_diff_sha256":"not-a-sha256",
                "detector":"symbol-intermediary-bypass",
                "expectations":[{"id":"clean","path_prefix":".","class":"clean","finding":"absent"}]
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("worktree_diff_sha256"),
            "got {err}"
        );
    }

    #[test]
    fn decode_reference_accepts_analyzer_rule_language_and_location() {
        let reference = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "analyzer":"swallowed-error",
                "rule_id":"swallowed-error",
                "language":"python",
                "expectations":[{
                    "id":"semantic-hit",
                    "path":"src/app.py",
                    "location":{"start_line":12,"start_column":5,"end_line":13,"end_column":9},
                    "class":"swallowed-error",
                    "finding":"required"
                }]
            }"#
            .as_slice(),
        )
        .unwrap();
        assert_eq!(reference.analyzer, "swallowed-error");
        assert_eq!(reference.rule_id, "swallowed-error");
        assert_eq!(reference.language, "python");
        let loc = reference.expectations[0].location.as_ref().unwrap();
        assert_eq!(loc.start_line, 12);
        assert_eq!(loc.end_column, 9);
    }

    #[test]
    fn decode_reference_rejects_detector_and_analyzer_together() {
        let err = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "detector":"dependency-pressure",
                "analyzer":"swallowed-error",
                "expectations":[{"id":"x","path":"src/a.go","class":"clean","finding":"absent"}]
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("exactly one of detector or analyzer"),
            "got {err}"
        );
    }

    #[test]
    fn decode_reference_rejects_rule_id_without_analyzer() {
        let err = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "detector":"dependency-pressure",
                "rule_id":"some-rule",
                "expectations":[{"id":"x","path":"src/a.go","class":"clean","finding":"absent"}]
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("require analyzer targeting"),
            "got {err}"
        );
    }

    #[test]
    fn decode_reference_rejects_location_with_prefix_and_negative_spans() {
        let err = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "analyzer":"swallowed-error",
                "expectations":[{
                    "id":"bad-location",
                    "path_prefix":"src",
                    "location":{"start_line":12},
                    "class":"clean",
                    "finding":"absent"
                }]
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("location requires exact path"),
            "got {err}"
        );

        let err_neg = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "analyzer":"swallowed-error",
                "expectations":[{
                    "id":"neg-col",
                    "path":"src/a.py",
                    "location":{"start_line":12,"start_column":-1},
                    "class":"swallowed-error",
                    "finding":"required"
                }]
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(
            err_neg
                .to_string()
                .contains("columns and end_line must not be negative"),
            "got {err_neg}"
        );
    }

    #[test]
    fn decode_reference_rejects_unknown_field_and_absent_severity() {
        let err = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "detector":"dependency-pressure",
                "unexpected":true,
                "expectations":[{"id":"x","path":"src/a.go","class":"clean","finding":"absent"}]
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("unknown field"), "got {err}");

        let err_sev = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "detector":"dependency-pressure",
                "expectations":[{"id":"x","path":"src/a.go","class":"clean","finding":"absent","max_severity":"warning"}]
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(
            err_sev
                .to_string()
                .contains("absent finding expectation cannot constrain severity"),
            "got {err_sev}"
        );
    }

    #[test]
    fn decode_all_go_testdata_calibration_references_if_present() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../pitlord/testdata/calibration");
        if !dir.is_dir() {
            return;
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
            .collect();
        files.sort();
        assert_eq!(files.len(), 165, "expected 165 calibration fixtures");
        for path in files {
            load_reference(&path)
                .unwrap_or_else(|e| panic!("failed to load {}: {e}", path.display()));
        }
    }

    struct StubResolver {
        head: String,
        diff_hash: String,
    }

    impl RevisionResolver for StubResolver {
        fn resolve_head(&self, _repo: &Path) -> std::result::Result<String, PitlordError> {
            Ok(self.head.clone())
        }

        fn resolve_worktree_diff_sha256(
            &self,
            _repo: &Path,
        ) -> std::result::Result<String, PitlordError> {
            Ok(self.diff_hash.clone())
        }
    }

    #[test]
    fn verify_revision_and_worktree_diff_match_case_insensitively_and_reject_mismatch() {
        let hash = "a".repeat(64);
        let resolver = StubResolver {
            head: "ABC123DEF".to_owned(),
            diff_hash: hash.clone(),
        };
        verify_revision(&resolver, Path::new("."), "abc123def").unwrap();
        verify_worktree_diff(&resolver, Path::new("."), &hash.to_ascii_uppercase()).unwrap();

        let rev_err = verify_revision(&resolver, Path::new("."), "deadbeef").unwrap_err();
        assert!(rev_err.to_string().contains("revision mismatch"));

        let diff_err =
            verify_worktree_diff(&resolver, Path::new("."), &"b".repeat(64)).unwrap_err();
        assert!(diff_err.to_string().contains("worktree diff mismatch"));
    }

    #[test]
    fn evaluate_scores_required_absent_allowed_and_unlabelled() {
        let reference = Reference {
            schema: SCHEMA.to_owned(),
            corpus: "fixture".to_owned(),
            source_revision: "abc123".to_owned(),
            worktree_diff_sha256: String::new(),
            detector: "dependency-pressure".to_owned(),
            analyzer: String::new(),
            rule_id: String::new(),
            language: String::new(),
            require_fully_labelled: false,
            path_prefix: String::new(),
            expectations: vec![
                Expectation {
                    id: "required".to_owned(),
                    path: "src/pressure.go".to_owned(),
                    path_prefix: String::new(),
                    location: None,
                    class: "pressure".to_owned(),
                    finding: FindingExpectation::Required,
                    min_severity: Some(Severity::Warning),
                    max_severity: None,
                },
                Expectation {
                    id: "absent".to_owned(),
                    path: "src/clean.go".to_owned(),
                    path_prefix: String::new(),
                    location: None,
                    class: "clean".to_owned(),
                    finding: FindingExpectation::Absent,
                    min_severity: None,
                    max_severity: None,
                },
                Expectation {
                    id: "allowed".to_owned(),
                    path: String::new(),
                    path_prefix: "src/watch".to_owned(),
                    location: None,
                    class: "watch".to_owned(),
                    finding: FindingExpectation::Allowed,
                    min_severity: None,
                    max_severity: Some(Severity::Warning),
                },
            ],
        };

        let result = evaluate(
            &reference,
            &scan_result(vec![
                finding("dependency-pressure", Severity::High, "src/pressure.go"),
                finding("dependency-pressure", Severity::Warning, "src/clean.go"),
                finding("dependency-pressure", Severity::Warning, "src/watch/item.go"),
                finding(
                    "dependency-pressure",
                    Severity::Warning,
                    "src/unlabelled.go",
                ),
            ]),
        );

        assert_eq!(result.summary.true_positive, 1);
        assert_eq!(result.summary.false_positive, 1);
        assert_eq!(result.summary.false_negative, 0);
        assert_eq!(result.summary.true_negative, 0);
        assert_eq!(result.summary.unlabelled_findings, 1);
        assert_eq!(result.summary.severity_mismatches, 0);
        assert_eq!(result.summary.labeled_precision, 0.5);
        assert_eq!(result.summary.labeled_recall, 1.0);
        // Sorted by ID ascending: absent, allowed, required.
        assert_eq!(result.items[0].id, "absent");
        assert_eq!(result.items[1].id, "allowed");
        assert_eq!(result.items[1].outcome, Outcome::AllowedFound);
        assert_eq!(result.items[2].id, "required");
    }

    #[test]
    fn evaluate_root_prefix_matches_all_repository_findings() {
        let reference = Reference {
            schema: SCHEMA.to_owned(),
            corpus: "fixture".to_owned(),
            source_revision: "abc123".to_owned(),
            worktree_diff_sha256: String::new(),
            detector: "symbol-intermediary-bypass".to_owned(),
            analyzer: String::new(),
            rule_id: String::new(),
            language: String::new(),
            require_fully_labelled: false,
            path_prefix: String::new(),
            expectations: vec![Expectation {
                id: "clean".to_owned(),
                path: String::new(),
                path_prefix: ".".to_owned(),
                location: None,
                class: "clean".to_owned(),
                finding: FindingExpectation::Absent,
                min_severity: None,
                max_severity: None,
            }],
        };
        let result = evaluate(
            &reference,
            &scan_result(vec![finding(
                "symbol-intermediary-bypass",
                Severity::Warning,
                "src/nested/file.go",
            )]),
        );
        assert_eq!(result.summary.false_positive, 1);
        assert_eq!(result.summary.unlabelled_findings, 0);
    }

    #[test]
    fn evaluate_filters_analyzer_rule_language_and_exact_location() {
        let reference = Reference {
            schema: SCHEMA.to_owned(),
            corpus: "fixture".to_owned(),
            source_revision: "abc123".to_owned(),
            worktree_diff_sha256: String::new(),
            detector: String::new(),
            analyzer: "swallowed-error".to_owned(),
            rule_id: "swallowed-error".to_owned(),
            language: "python".to_owned(),
            require_fully_labelled: false,
            path_prefix: String::new(),
            expectations: vec![Expectation {
                id: "python-swallowed".to_owned(),
                path: "src/app.py".to_owned(),
                path_prefix: String::new(),
                location: Some(LocationExpectation {
                    start_line: 12,
                    start_column: 5,
                    end_line: 13,
                    end_column: 9,
                }),
                class: "swallowed-error".to_owned(),
                finding: FindingExpectation::Required,
                min_severity: None,
                max_severity: None,
            }],
        };

        let mut hit = finding("swallowed-error", Severity::Warning, "src/app.py");
        hit.analyzer = "swallowed-error".to_owned();
        hit.rule_id = "swallowed-error".to_owned();
        hit.language = "python".to_owned();
        hit.location = Some(SourceSpan {
            path: "src/app.py".to_owned(),
            start_line: 12,
            start_column: 5,
            end_line: 13,
            end_column: 9,
        });

        let mut wrong_lang = hit.clone();
        wrong_lang.language = "rust".to_owned();

        let mut wrong_line = hit.clone();
        wrong_line.location = Some(SourceSpan {
            path: "src/app.py".to_owned(),
            start_line: 20,
            start_column: 5,
            end_line: 21,
            end_column: 9,
        });

        let result = evaluate(&reference, &scan_result(vec![hit, wrong_lang, wrong_line]));
        assert_eq!(result.summary.true_positive, 1);
        assert_eq!(result.summary.unlabelled_findings, 1);
        assert_eq!(result.analyzer, "swallowed-error");
        assert_eq!(result.language, "python");
    }

    #[test]
    fn evaluate_strict_reference_and_severity_mismatch_and_reports() {
        let strict_ref = Reference {
            schema: SCHEMA.to_owned(),
            corpus: "fixture".to_owned(),
            source_revision: "abc123".to_owned(),
            worktree_diff_sha256: String::new(),
            detector: String::new(),
            analyzer: "swallowed-error".to_owned(),
            rule_id: String::new(),
            language: "python".to_owned(),
            require_fully_labelled: true,
            path_prefix: String::new(),
            expectations: vec![Expectation {
                id: "known".to_owned(),
                path: "src/app.py".to_owned(),
                path_prefix: String::new(),
                location: None,
                class: "swallowed-error".to_owned(),
                finding: FindingExpectation::Required,
                min_severity: None,
                max_severity: None,
            }],
        };
        let mut f1 = finding("swallowed-error", Severity::Warning, "src/app.py");
        f1.analyzer = "swallowed-error".to_owned();
        f1.language = "python".to_owned();
        let mut f2 = f1.clone();
        f2.scope.path = "src/other.py".to_owned();

        let strict_res = evaluate(&strict_ref, &scan_result(vec![f1, f2]));
        assert_eq!(strict_res.summary.unlabelled_findings, 1);
        assert!(strict_res.has_mismatch());

        let sev_ref = Reference {
            schema: SCHEMA.to_owned(),
            corpus: "fixture".to_owned(),
            source_revision: "abc123".to_owned(),
            worktree_diff_sha256: String::new(),
            detector: "dependency-pressure".to_owned(),
            analyzer: String::new(),
            rule_id: String::new(),
            language: String::new(),
            require_fully_labelled: false,
            path_prefix: String::new(),
            expectations: vec![
                Expectation {
                    id: "missing".to_owned(),
                    path: "src/missing.go".to_owned(),
                    path_prefix: String::new(),
                    location: None,
                    class: "pressure".to_owned(),
                    finding: FindingExpectation::Required,
                    min_severity: None,
                    max_severity: None,
                },
                Expectation {
                    id: "too-high".to_owned(),
                    path: "src/watch.go".to_owned(),
                    path_prefix: String::new(),
                    location: None,
                    class: "watch".to_owned(),
                    finding: FindingExpectation::Allowed,
                    min_severity: None,
                    max_severity: Some(Severity::Warning),
                },
            ],
        };
        let sev_res = evaluate(
            &sev_ref,
            &scan_result(vec![finding(
                "dependency-pressure",
                Severity::High,
                "src/watch.go",
            )]),
        );
        assert_eq!(sev_res.summary.false_negative, 1);
        assert_eq!(sev_res.summary.severity_mismatches, 1);
        assert!(sev_res.has_mismatch());

        let mut text_buf = Vec::new();
        write_calibration_text(&sev_res, &mut text_buf).unwrap();
        let text = String::from_utf8(text_buf).unwrap();
        assert!(text.contains("FALSE-NEGATIVE missing [pressure]"));
        assert!(text.contains("ALLOWED-FOUND too-high [watch] severity-mismatch"));
        assert!(text.contains("  high src/watch.go"));
        assert!(text.contains(
            "Calibration fixture: TP=0 TN=0 FP=0 FN=1 severity=1 unlabelled=0 precision=1.000 recall=0.000"
        ));

        let mut json_buf = Vec::new();
        write_calibration_json(&sev_res, &mut json_buf).unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&json_buf).unwrap();
        assert_eq!(parsed["schema"], SCHEMA);
        assert_eq!(parsed["summary"]["false_negative"], 1);
        assert_eq!(parsed["items"][0]["matched_findings"], serde_json::json!([]));
    }

    #[test]
    fn decode_reference_validates_paths_locations_and_duplicate_ids() {
        for bad_path in [".", "..", "../escape.rs", "/abs/path.rs"] {
            let json = format!(
                r#"{{
                    "schema":"pitlord.calibration.v1",
                    "corpus":"fixture",
                    "source_revision":"abc",
                    "detector":"dependency-pressure",
                    "expectations":[{{"id":"x","path":"{bad_path}","class":"clean","finding":"absent"}}]
                }}"#
            );
            let err = decode_reference(json.as_bytes()).unwrap_err();
            assert!(
                err.to_string().contains("must be a repository-relative path"),
                "path {bad_path}: got {err}"
            );
        }

        let bad_span = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "analyzer":"swallowed-error",
                "expectations":[{
                    "id":"bad-span",
                    "path":"src/a.py",
                    "location":{"start_line":10,"end_line":5},
                    "class":"swallowed-error",
                    "finding":"required"
                }]
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(
            bad_span
                .to_string()
                .contains("end_line must not precede start_line"),
            "got {bad_span}"
        );

        let dup_id = decode_reference(
            br#"{
                "schema":"pitlord.calibration.v1",
                "corpus":"fixture",
                "source_revision":"abc",
                "detector":"dependency-pressure",
                "expectations":[
                    {"id":"dup","path":"src/a.go","class":"clean","finding":"absent"},
                    {"id":"dup","path":"src/b.go","class":"clean","finding":"absent"}
                ]
            }"#
            .as_slice(),
        )
        .unwrap_err();
        assert!(
            dup_id
                .to_string()
                .contains("duplicate calibration expectation id"),
            "got {dup_id}"
        );
    }

    #[test]
    fn write_calibration_text_includes_unlabelled_findings() {
        let reference = Reference {
            schema: SCHEMA.to_owned(),
            corpus: "fixture".to_owned(),
            source_revision: "abc".to_owned(),
            worktree_diff_sha256: String::new(),
            detector: "dependency-pressure".to_owned(),
            analyzer: String::new(),
            rule_id: String::new(),
            language: String::new(),
            require_fully_labelled: true,
            path_prefix: String::new(),
            expectations: vec![Expectation {
                id: "clean".to_owned(),
                path: "src/clean.go".to_owned(),
                path_prefix: String::new(),
                location: None,
                class: "clean".to_owned(),
                finding: FindingExpectation::Absent,
                min_severity: None,
                max_severity: None,
            }],
        };
        let res = evaluate(
            &reference,
            &scan_result(vec![finding(
                "dependency-pressure",
                Severity::Info,
                "src/extra.go",
            )]),
        );
        assert!(res.has_mismatch());
        let text = format_calibration_text(&res);
        assert!(text.contains("Unlabelled findings: 1\n  info src/extra.go\n"));
    }
}
