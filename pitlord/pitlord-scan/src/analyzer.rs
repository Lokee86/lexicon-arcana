use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use pitlord_core::path::posix_clean;
use pitlord_core::{
    Disposition, Finding, Graph, GraphSource, LoadOptions, PitlordError, SCAN_SCHEMA, ScanResult,
    Scope, Summary, finalize_scan_result,
};

use crate::dependency_depth::DependencyDepthAnalyzer;
use crate::dependency_knots::DependencyKnotsAnalyzer;
use crate::dependency_pressure::DependencyPressureAnalyzer;
use crate::prepared::PreparedScanGraph;
use crate::semantic_capability::{SemanticCapability, validate_analyzer_capabilities};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AnalyzerMetadata {
    pub id: String,
    pub category: String,
    pub language: String,
    pub requires_graph: bool,
    pub requires_prepared_graph: bool,
    pub capabilities: Vec<SemanticCapability>,
}

pub struct AnalyzerContext<'a> {
    pub graph: &'a Graph,
    pub prepared: Option<&'a PreparedScanGraph>,
    pub path_prefix: &'a str,
    pub repo_root: &'a Path,
    pub snapshot_path: &'a Path,
    pub timeout: Option<Duration>,
}

pub trait Analyzer: Send + Sync {
    fn metadata(&self) -> AnalyzerMetadata;
    fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError>;
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum AnalyzerGroup {
    Architecture,
    Semantic,
    Clippy,
}

impl std::fmt::Debug for dyn Analyzer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Analyzer")
            .field("id", &self.metadata().id)
            .finish()
    }
}

impl AnalyzerGroup {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Architecture => "architecture",
            Self::Semantic => "semantic",
            Self::Clippy => "clippy",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, PitlordError> {
        let trimmed = raw.trim();
        match trimmed {
            "architecture" => Ok(Self::Architecture),
            "semantic" => Ok(Self::Semantic),
            "clippy" => Ok(Self::Clippy),
            _ => Err(PitlordError::invalid(format!(
                "unknown built-in analyzer \"{trimmed}\""
            ))),
        }
    }
}

#[derive(Clone, Default)]
pub struct AnalyzerRegistry {
    architecture: Vec<Arc<dyn Analyzer>>,
    semantic: Vec<Arc<dyn Analyzer>>,
    clippy: Vec<Arc<dyn Analyzer>>,
    by_id: HashMap<String, Arc<dyn Analyzer>>,
}

impl AnalyzerRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates the default built-in registry populated with all currently
    /// implemented Pitlord analyzers.
    pub fn built_in() -> Self {
        let mut registry = Self::new();
        let _ = registry.register_group(
            AnalyzerGroup::Architecture,
            [
                Arc::new(DependencyPressureAnalyzer) as Arc<dyn Analyzer>,
                Arc::new(DependencyKnotsAnalyzer),
                Arc::new(DependencyDepthAnalyzer),
                Arc::new(crate::unstable_dependency_direction::UnstableDependencyDirectionAnalyzer),
                Arc::new(crate::boundary_bypass::BoundaryBypassAnalyzer),
                Arc::new(crate::symbol_intermediary_bypass::SymbolIntermediaryBypassAnalyzer),
                Arc::new(
                    crate::cross_file_intermediary_bypass::CrossFileIntermediaryBypassAnalyzer,
                ),
                Arc::new(crate::boundary_cohesion::BoundaryCohesionAnalyzer),
                Arc::new(crate::hub_bottleneck::HubBottleneckAnalyzer),
                Arc::new(crate::impact_blast_radius::ImpactBlastRadiusAnalyzer),
            ],
        );
        let _ = registry.register_group(
            AnalyzerGroup::Semantic,
            [
                Arc::new(crate::semantic_swallowed_error::SwallowedErrorAnalyzer)
                    as Arc<dyn Analyzer>,
                Arc::new(crate::semantic_unobserved_outcome::UnobservedOutcomeAnalyzer),
            ],
        );
        let _ = registry.register_group(
            AnalyzerGroup::Clippy,
            [Arc::new(crate::rust_clippy::RustClippyAnalyzer::default()) as Arc<dyn Analyzer>],
        );
        registry
    }

    pub fn register(
        &mut self,
        group: AnalyzerGroup,
        analyzer: Arc<dyn Analyzer>,
    ) -> Result<(), PitlordError> {
        let id = analyzer.metadata().id.trim().to_owned();
        if id.is_empty() {
            return Err(PitlordError::invalid("scan analyzer ID is required"));
        }
        if self.by_id.contains_key(&id) {
            return Err(PitlordError::invalid(format!(
                "duplicate scan analyzer \"{id}\""
            )));
        }
        self.by_id.insert(id, Arc::clone(&analyzer));
        match group {
            AnalyzerGroup::Architecture => self.architecture.push(analyzer),
            AnalyzerGroup::Semantic => self.semantic.push(analyzer),
            AnalyzerGroup::Clippy => self.clippy.push(analyzer),
        }
        Ok(())
    }

    pub fn register_group(
        &mut self,
        group: AnalyzerGroup,
        analyzers: impl IntoIterator<Item = Arc<dyn Analyzer>>,
    ) -> Result<(), PitlordError> {
        for analyzer in analyzers {
            self.register(group, analyzer)?;
        }
        Ok(())
    }

    pub fn group(&self, group: AnalyzerGroup) -> &[Arc<dyn Analyzer>] {
        match group {
            AnalyzerGroup::Architecture => &self.architecture,
            AnalyzerGroup::Semantic => &self.semantic,
            AnalyzerGroup::Clippy => &self.clippy,
        }
    }

    pub fn architecture_analyzers(&self) -> Vec<Arc<dyn Analyzer>> {
        self.architecture.clone()
    }

    pub fn semantic_analyzers(&self) -> Vec<Arc<dyn Analyzer>> {
        self.semantic.clone()
    }

    pub fn clippy_analyzers(&self) -> Vec<Arc<dyn Analyzer>> {
        self.clippy.clone()
    }

    pub fn all_analyzers(&self) -> Vec<Arc<dyn Analyzer>> {
        let mut out =
            Vec::with_capacity(self.architecture.len() + self.semantic.len() + self.clippy.len());
        out.extend(self.architecture.iter().cloned());
        out.extend(self.semantic.iter().cloned());
        out.extend(self.clippy.iter().cloned());
        out
    }

    pub fn analyzer(&self, id: &str) -> Result<Arc<dyn Analyzer>, PitlordError> {
        let trimmed = id.trim();
        self.by_id.get(trimmed).cloned().ok_or_else(|| {
            PitlordError::invalid(format!("unknown built-in analyzer \"{trimmed}\""))
        })
    }

    pub fn resolve_groups(&self, spec: &str) -> Result<Vec<Arc<dyn Analyzer>>, PitlordError> {
        let effective = if spec.trim().is_empty() {
            "architecture"
        } else {
            spec
        };
        let mut selected = Vec::new();
        let mut seen = HashSet::new();
        for raw in effective.split(',') {
            let name = raw.trim();
            if name.is_empty() {
                continue;
            }
            if !seen.insert(name) {
                return Err(PitlordError::invalid(format!(
                    "duplicate built-in analyzer group \"{name}\""
                )));
            }
            let group = AnalyzerGroup::parse(name)?;
            selected.extend(self.group(group).iter().cloned());
        }
        if selected.is_empty() {
            return Err(PitlordError::invalid(
                "at least one scan analyzer is required",
            ));
        }
        Ok(selected)
    }
}

pub fn analyzers_require_graph(analyzers: &[Arc<dyn Analyzer>]) -> bool {
    analyzers.iter().any(|a| a.metadata().requires_graph)
}

pub fn analyzers_require_prepared_graph(analyzers: &[Arc<dyn Analyzer>]) -> bool {
    analyzers
        .iter()
        .any(|a| a.metadata().requires_prepared_graph)
}

#[derive(Clone, Debug, Default)]
pub struct ScanInput {
    pub repo_root: PathBuf,
    pub snapshot_path: PathBuf,
    pub path_prefix: String,
    pub guard_analyzers: Vec<String>,
    pub jobs: usize,
    pub timeout: Option<Duration>,
}

pub struct ScanEngine<'a> {
    pub loader: Option<&'a dyn GraphSource>,
    pub analyzers: Option<Vec<Arc<dyn Analyzer>>>,
}

impl<'a> ScanEngine<'a> {
    pub fn run(&self, input: &ScanInput) -> Result<ScanResult, PitlordError> {
        let path_prefix = normalize_path_prefix(&input.path_prefix)?;
        let analyzers = match &self.analyzers {
            Some(explicit) => explicit.clone(),
            None => AnalyzerRegistry::built_in().architecture_analyzers(),
        };

        validate_analyzer_list(&analyzers)?;
        let guard_set = selected_guard_analyzers(&input.guard_analyzers, &analyzers)?;

        let perf_enabled =
            std::env::var_os("PITLORD_PERF").is_some_and(|v| v != "0" && !v.is_empty());
        let load_started = perf_enabled.then(Instant::now);
        let graph = if analyzers_require_graph(&analyzers) {
            if input.snapshot_path.to_string_lossy().trim().is_empty() {
                return Err(PitlordError::invalid("Arcana snapshot is required"));
            }
            let loader = self
                .loader
                .ok_or_else(|| PitlordError::invalid("Arcana graph loader is required"))?;
            let load_options = LoadOptions {
                source_prefixes: vec![path_prefix.clone()],
                outgoing_prefixes: vec![path_prefix.clone()],
                ..Default::default()
            };
            loader.load_graph_with_options(&input.snapshot_path, &load_options)?
        } else {
            Graph::default()
        };
        if let Some(started) = load_started {
            eprintln!(
                "[pitlord-perf] stage=load_graph elapsed_ms={:.3} sources={} relationships={}",
                started.elapsed().as_secs_f64() * 1000.0,
                graph.sources.len(),
                graph.relationships,
            );
        }

        let prep_started = perf_enabled.then(Instant::now);
        let prepared = if analyzers_require_prepared_graph(&analyzers) {
            Some(PreparedScanGraph::build(&graph))
        } else {
            None
        };
        if let Some(started) = prep_started {
            eprintln!(
                "[pitlord-perf] stage=prepared_graph elapsed_ms={:.3} jobs={}",
                started.elapsed().as_secs_f64() * 1000.0,
                input.jobs,
            );
        }

        let ctx = AnalyzerContext {
            graph: &graph,
            prepared: prepared.as_ref(),
            path_prefix: &path_prefix,
            repo_root: &input.repo_root,
            snapshot_path: &input.snapshot_path,
            timeout: input.timeout,
        };

        let findings = execute_analyzers(&analyzers, &ctx, input.jobs, perf_enabled)?;
        let result = finalize_scan_result(ScanResult {
            schema: SCAN_SCHEMA.to_owned(),
            scope: Scope {
                kind: "repository".to_owned(),
                id: String::new(),
                path: path_prefix,
                name: String::new(),
            },
            findings,
            summary: Summary::default(),
        });

        Ok(apply_guard_analyzers(result, &guard_set))
    }
}

fn validate_analyzer_list(analyzers: &[Arc<dyn Analyzer>]) -> Result<(), PitlordError> {
    let mut seen = HashSet::with_capacity(analyzers.len());
    for analyzer in analyzers {
        let id = analyzer.metadata().id.trim().to_owned();
        if id.is_empty() {
            return Err(PitlordError::invalid("scan analyzer ID is required"));
        }
        if !seen.insert(id.clone()) {
            return Err(PitlordError::invalid(format!(
                "duplicate scan analyzer \"{id}\""
            )));
        }
    }
    Ok(())
}

fn execute_analyzers(
    analyzers: &[Arc<dyn Analyzer>],
    ctx: &AnalyzerContext<'_>,
    jobs: usize,
    perf_enabled: bool,
) -> Result<Vec<Finding>, PitlordError> {
    if analyzers.is_empty() {
        return Ok(Vec::new());
    }
    if jobs <= 1 || analyzers.len() <= 1 {
        let mut findings = Vec::new();
        for analyzer in analyzers {
            let (id, elapsed, items) = execute_single_analyzer(analyzer.as_ref(), ctx)?;
            if perf_enabled {
                eprintln!(
                    "[pitlord-perf] stage=analyzer.{id} elapsed_ms={:.3} findings={}",
                    elapsed.as_secs_f64() * 1000.0,
                    items.len(),
                );
            }
            findings.extend(items);
        }
        return Ok(findings);
    }

    type SlotOutcome = Result<(String, Duration, Vec<Finding>), PitlordError>;
    let worker_count = jobs.min(analyzers.len());
    let next_idx = AtomicUsize::new(0);
    let slots: Vec<OnceLock<SlotOutcome>> = (0..analyzers.len()).map(|_| OnceLock::new()).collect();

    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| {
                loop {
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    if idx >= analyzers.len() {
                        break;
                    }
                    let outcome = execute_single_analyzer(analyzers[idx].as_ref(), ctx);
                    let _ = slots[idx].set(outcome);
                }
            });
        }
    });

    let mut findings = Vec::new();
    for slot in slots {
        let res = slot
            .into_inner()
            .expect("worker thread must populate every analyzer slot");
        let (id, elapsed, items) = res?;
        if perf_enabled {
            eprintln!(
                "[pitlord-perf] stage=analyzer.{id} elapsed_ms={:.3} findings={}",
                elapsed.as_secs_f64() * 1000.0,
                items.len(),
            );
        }
        findings.extend(items);
    }
    Ok(findings)
}

fn execute_single_analyzer(
    analyzer: &dyn Analyzer,
    ctx: &AnalyzerContext<'_>,
) -> Result<(String, Duration, Vec<Finding>), PitlordError> {
    let started = Instant::now();
    let mut metadata = analyzer.metadata();
    metadata.id = metadata.id.trim().to_owned();
    validate_analyzer_capabilities(&metadata, ctx.graph)?;
    let mut findings = analyzer
        .analyze(ctx)
        .map_err(|err| wrap_analyzer_error(&metadata.id, err))?;
    for finding in &mut findings {
        normalize_analyzer_finding(finding, &metadata);
    }
    Ok((metadata.id, started.elapsed(), findings))
}

fn wrap_analyzer_error(id: &str, err: PitlordError) -> PitlordError {
    let msg = format!("scan analyzer \"{id}\": {err}");
    match err {
        PitlordError::InvalidInput(_) => PitlordError::invalid(msg),
        PitlordError::Snapshot(_) => PitlordError::snapshot(msg),
        PitlordError::Arcana(_) => PitlordError::arcana(msg),
        PitlordError::Policy(_) => PitlordError::policy(msg),
        PitlordError::Io(_) => PitlordError::io(msg),
        PitlordError::Timeout(_) => PitlordError::timeout(msg),
        PitlordError::Process(_) => PitlordError::process(msg),
    }
}

pub fn normalize_analyzer_finding(finding: &mut Finding, metadata: &AnalyzerMetadata) {
    if finding.analyzer.is_empty() {
        finding.analyzer = metadata.id.clone();
    }
    if finding.category.is_empty() {
        finding.category = metadata.category.clone();
    }
    if finding.language.is_empty() {
        finding.language = metadata.language.clone();
    }
    if finding.rule_id.is_empty() {
        finding.rule_id = if finding.detector.is_empty() {
            metadata.id.clone()
        } else {
            finding.detector.clone()
        };
    }
    if finding.detector.is_empty() {
        finding.detector = metadata.id.clone();
    }
}

pub fn selected_guard_analyzers(
    requested: &[String],
    analyzers: &[Arc<dyn Analyzer>],
) -> Result<HashSet<String>, PitlordError> {
    if requested.is_empty() {
        return Ok(HashSet::new());
    }
    let available: HashSet<String> = analyzers
        .iter()
        .map(|a| a.metadata().id.trim().to_owned())
        .collect();
    let mut selected = HashSet::with_capacity(requested.len());
    for raw in requested {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        if !selected.insert(id.to_owned()) {
            return Err(PitlordError::invalid(format!(
                "duplicate guard analyzer \"{id}\""
            )));
        }
        if !available.contains(id) {
            return Err(PitlordError::invalid(format!(
                "guard analyzer \"{id}\" is not selected"
            )));
        }
    }
    Ok(selected)
}

pub fn apply_guard_analyzers(mut result: ScanResult, selected: &HashSet<String>) -> ScanResult {
    if selected.is_empty() {
        return result;
    }
    for finding in &mut result.findings {
        if selected.contains(&finding.analyzer) {
            finding.disposition = Disposition::Guard;
        }
    }
    finalize_scan_result(result)
}

pub fn normalize_path_prefix(value: &str) -> Result<String, PitlordError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "." {
        return Ok(".".to_owned());
    }
    if Path::new(trimmed).is_absolute()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || has_windows_drive_prefix(trimmed)
    {
        return Err(PitlordError::invalid(
            "scan path prefix must be repository-relative",
        ));
    }
    let slashed = trimmed.replace('\\', "/");
    let cleaned = posix_clean(&slashed);
    if cleaned == "." {
        return Ok(".".to_owned());
    }
    if cleaned == ".." || cleaned.starts_with("../") {
        return Err(PitlordError::invalid(
            "scan path prefix must not escape the repository",
        ));
    }
    Ok(cleaned.strip_prefix("./").unwrap_or(&cleaned).to_owned())
}

fn has_windows_drive_prefix(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use pitlord_core::{
        Applicability, ArchitectureSummary, InspectOptions, Node, Relationship, SourceSpan,
        SuggestedFix, TextEdit,
    };

    use super::*;

    struct FakeGraphLoader {
        graph: Graph,
        captured_options: Mutex<Option<LoadOptions>>,
    }

    impl FakeGraphLoader {
        fn new(graph: Graph) -> Self {
            Self {
                graph,
                captured_options: Mutex::new(None),
            }
        }
    }

    impl GraphSource for FakeGraphLoader {
        fn load_graph_with_options(
            &self,
            _snapshot: &Path,
            options: &LoadOptions,
        ) -> Result<Graph, PitlordError> {
            *self.captured_options.lock().unwrap() = Some(options.clone());
            Ok(self.graph.clone())
        }

        fn resolve_qualified(
            &self,
            _snapshot: &Path,
            _qualified: &str,
        ) -> Result<Vec<Node>, PitlordError> {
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

    struct FakeAnalyzer {
        meta: AnalyzerMetadata,
        findings: Vec<Finding>,
        error: Option<String>,
        captured: Mutex<Option<(PathBuf, String)>>,
    }

    impl FakeAnalyzer {
        fn ok(meta: AnalyzerMetadata, findings: Vec<Finding>) -> Arc<Self> {
            Arc::new(Self {
                meta,
                findings,
                error: None,
                captured: Mutex::new(None),
            })
        }

        fn failing(meta: AnalyzerMetadata, msg: &str) -> Arc<Self> {
            Arc::new(Self {
                meta,
                findings: Vec::new(),
                error: Some(msg.to_owned()),
                captured: Mutex::new(None),
            })
        }
    }

    impl Analyzer for FakeAnalyzer {
        fn metadata(&self) -> AnalyzerMetadata {
            self.meta.clone()
        }

        fn analyze(&self, ctx: &AnalyzerContext<'_>) -> Result<Vec<Finding>, PitlordError> {
            *self.captured.lock().unwrap() =
                Some((ctx.repo_root.to_path_buf(), ctx.path_prefix.to_owned()));
            if let Some(err) = &self.error {
                return Err(PitlordError::process(err.clone()));
            }
            Ok(self.findings.clone())
        }
    }

    #[test]
    fn registry_resolves_groups_and_rejects_invalid_specs() {
        let mut registry = AnalyzerRegistry::built_in();
        assert_eq!(registry.architecture_analyzers().len(), 10);
        assert!(registry.analyzer("dependency-pressure").is_ok());
        assert!(registry.analyzer("dependency-knots").is_ok());
        assert!(registry.analyzer("dependency-depth").is_ok());

        let err = registry.analyzer("missing-analyzer").unwrap_err();
        assert_eq!(
            err.to_string(),
            "unknown built-in analyzer \"missing-analyzer\""
        );

        let dup_group = registry
            .resolve_groups("architecture, architecture")
            .unwrap_err();
        assert_eq!(
            dup_group.to_string(),
            "duplicate built-in analyzer group \"architecture\""
        );

        let unknown_group = registry.resolve_groups("unknown").unwrap_err();
        assert_eq!(
            unknown_group.to_string(),
            "unknown built-in analyzer \"unknown\""
        );

        let empty_group = registry.resolve_groups(",").unwrap_err();
        assert_eq!(
            empty_group.to_string(),
            "at least one scan analyzer is required"
        );

        // Built-in clippy is already registered; duplicate registration is rejected.
        let clippy = FakeAnalyzer::ok(
            AnalyzerMetadata {
                id: "clippy".to_owned(),
                category: "lint".to_owned(),
                language: "rust".to_owned(),
                requires_graph: false,
                requires_prepared_graph: false,
                capabilities: Vec::new(),
            },
            Vec::new(),
        );
        let dup_id = registry
            .register(AnalyzerGroup::Clippy, clippy)
            .unwrap_err();
        assert_eq!(dup_id.to_string(), "duplicate scan analyzer \"clippy\"");
        assert_eq!(registry.resolve_groups("clippy").unwrap().len(), 1);
        assert_eq!(registry.resolve_groups("semantic").unwrap().len(), 2);
    }

    #[test]
    fn engine_scopes_graph_load_and_normalizes_findings() {
        let loader = FakeGraphLoader::new(Graph::default());
        let engine = ScanEngine {
            loader: Some(&loader),
            analyzers: None,
        };
        let result = engine
            .run(&ScanInput {
                snapshot_path: PathBuf::from("snapshot"),
                path_prefix: "./src/service/".to_owned(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(result.schema, SCAN_SCHEMA);
        assert_eq!(result.scope.path, "src/service");
        assert!(result.findings.is_empty());
        let opts = loader.captured_options.lock().unwrap().clone().unwrap();
        assert_eq!(opts.source_prefixes, vec!["src/service"]);
        assert_eq!(opts.outgoing_prefixes, vec!["src/service"]);

        let analyzer = FakeAnalyzer::ok(
            AnalyzerMetadata {
                id: "rust-lints".to_owned(),
                category: "lint".to_owned(),
                language: "rust".to_owned(),
                ..Default::default()
            },
            vec![Finding {
                id: "finding-1".to_owned(),
                rule_id: String::new(),
                analyzer: String::new(),
                detector: "needless-clone".to_owned(),
                language: String::new(),
                category: String::new(),
                disposition: Disposition::Advisory,
                severity: pitlord_core::Severity::Warning,
                scope: Scope {
                    kind: "file".to_owned(),
                    path: "src/lib.rs".to_owned(),
                    ..Default::default()
                },
                location: Some(SourceSpan {
                    path: "src/lib.rs".to_owned(),
                    start_line: 7,
                    start_column: 3,
                    ..Default::default()
                }),
                summary: String::new(),
                rationale: String::new(),
                evidence: Vec::new(),
                required_outcome: String::new(),
                recommended_action: String::new(),
                suggested_fix: Some(SuggestedFix {
                    message: "remove the clone".to_owned(),
                    applicability: Applicability::Machine,
                    edits: vec![TextEdit {
                        span: SourceSpan {
                            path: "src/lib.rs".to_owned(),
                            start_line: 7,
                            start_column: 3,
                            end_line: 7,
                            end_column: 11,
                        },
                        replacement: "value".to_owned(),
                    }],
                }),
            }],
        );
        let res = ScanEngine {
            loader: None,
            analyzers: Some(vec![Arc::clone(&analyzer) as Arc<dyn Analyzer>]),
        }
        .run(&ScanInput {
            repo_root: PathBuf::from("repo"),
            path_prefix: "./src/".to_owned(),
            ..Default::default()
        })
        .unwrap();
        let captured = analyzer.captured.lock().unwrap().clone().unwrap();
        assert_eq!(captured, (PathBuf::from("repo"), "src".to_owned()));
        let f = &res.findings[0];
        assert_eq!(f.analyzer, "rust-lints");
        assert_eq!(f.rule_id, "needless-clone");
        assert_eq!(f.category, "lint");
        assert_eq!(f.language, "rust");
        assert_eq!(f.location.as_ref().unwrap().start_line, 7);
        assert_eq!(
            f.suggested_fix.as_ref().unwrap().applicability,
            Applicability::Machine
        );
    }

    #[test]
    fn guard_promotion_and_fail_closed_validation() {
        let analyzer = FakeAnalyzer::ok(
            AnalyzerMetadata {
                id: "cycle-check".to_owned(),
                ..Default::default()
            },
            vec![Finding {
                id: "cycle-1".to_owned(),
                rule_id: String::new(),
                analyzer: String::new(),
                detector: "cycle-check".to_owned(),
                language: String::new(),
                category: String::new(),
                disposition: Disposition::Advisory,
                severity: pitlord_core::Severity::Warning,
                scope: Scope {
                    kind: "file".to_owned(),
                    path: "src/a.go".to_owned(),
                    ..Default::default()
                },
                location: None,
                summary: String::new(),
                rationale: String::new(),
                evidence: Vec::new(),
                required_outcome: String::new(),
                recommended_action: String::new(),
                suggested_fix: None,
            }],
        );

        let promoted = ScanEngine {
            loader: None,
            analyzers: Some(vec![Arc::clone(&analyzer) as Arc<dyn Analyzer>]),
        }
        .run(&ScanInput {
            guard_analyzers: vec!["cycle-check".to_owned()],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(promoted.findings[0].disposition, Disposition::Guard);
        assert_eq!(promoted.summary.guard, 1);
        assert_eq!(promoted.summary.advisory, 0);

        let missing_guard = ScanEngine {
            loader: None,
            analyzers: Some(vec![analyzer as Arc<dyn Analyzer>]),
        }
        .run(&ScanInput {
            guard_analyzers: vec!["missing".to_owned()],
            ..Default::default()
        })
        .unwrap_err();
        assert_eq!(
            missing_guard.to_string(),
            "guard analyzer \"missing\" is not selected"
        );

        let broken = FakeAnalyzer::failing(
            AnalyzerMetadata {
                id: "broken-linter".to_owned(),
                ..Default::default()
            },
            "tool failed",
        );
        let err = ScanEngine {
            loader: None,
            analyzers: Some(vec![broken as Arc<dyn Analyzer>]),
        }
        .run(&ScanInput::default())
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "scan analyzer \"broken-linter\": tool failed"
        );

        let loader = FakeGraphLoader::new(Graph::default());
        assert_eq!(
            ScanEngine {
                loader: Some(&loader),
                analyzers: None,
            }
            .run(&ScanInput::default())
            .unwrap_err()
            .to_string(),
            "Arcana snapshot is required"
        );
        assert_eq!(
            ScanEngine {
                loader: Some(&loader),
                analyzers: None,
            }
            .run(&ScanInput {
                snapshot_path: PathBuf::from("snapshot"),
                path_prefix: "../outside".to_owned(),
                ..Default::default()
            })
            .unwrap_err()
            .to_string(),
            "scan path prefix must not escape the repository"
        );
        assert_eq!(
            ScanEngine {
                loader: Some(&loader),
                analyzers: None,
            }
            .run(&ScanInput {
                snapshot_path: PathBuf::from("snapshot"),
                path_prefix: "/abs/path".to_owned(),
                ..Default::default()
            })
            .unwrap_err()
            .to_string(),
            "scan path prefix must be repository-relative"
        );
        assert_eq!(
            ScanEngine {
                loader: None,
                analyzers: None,
            }
            .run(&ScanInput {
                snapshot_path: PathBuf::from("snapshot"),
                ..Default::default()
            })
            .unwrap_err()
            .to_string(),
            "Arcana graph loader is required"
        );
    }

    #[test]
    fn parallel_jobs_4_matches_jobs_1_deterministically() {
        // Build a rich synthetic graph triggering all 3 dependency detectors.
        let mut sources = Vec::new();
        let mut outgoing: BTreeMap<u32, Vec<Relationship>> = BTreeMap::new();
        let files = [
            "app/entry.go",
            "api/handler.go",
            "service/service.go",
            "domain/workflow.go",
            "storage/repository.go",
            "transport/client.go",
            "metrics/collector.go",
            "auth/session.go",
            "billing/ledger.go",
            "notify/mailer.go",
            "knot_a/one.go",
            "knot_b/two.go",
            "knot_c/three.go",
        ];
        for (idx, path) in files.iter().enumerate() {
            let fid = (idx + 1) as u32;
            sources.push(Node {
                node_id: fid,
                kind: "file".to_owned(),
                path: (*path).to_owned(),
                name: (*path).to_owned(),
                ..Default::default()
            });
        }
        let mut add = |src: usize, dst: usize, rel: &str| {
            outgoing
                .entry((src + 1) as u32)
                .or_default()
                .push(Relationship {
                    relation: rel.to_owned(),
                    node: Node {
                        node_id: (dst + 1) as u32,
                        kind: "file".to_owned(),
                        path: files[dst].to_owned(),
                        ..Default::default()
                    },
                });
        };
        // Serial depth chain across 0..5.
        for i in 0..5 {
            add(i, i + 1, "calls");
        }
        // Pressure hub at index 6 pointing across many directories.
        for dst in 0..10 {
            if dst != 6 {
                add(6, dst, "imports");
            }
        }
        // 3-region knot across 10, 11, 12.
        add(10, 11, "imports");
        add(11, 12, "imports");
        add(12, 10, "imports");

        let graph = Graph {
            sources,
            outgoing,
            relationships: 17,
        };
        let loader = FakeGraphLoader::new(graph);
        let engine = ScanEngine {
            loader: Some(&loader),
            analyzers: None,
        };

        let r1 = engine
            .run(&ScanInput {
                snapshot_path: PathBuf::from("snap"),
                path_prefix: ".".to_owned(),
                guard_analyzers: vec!["dependency-knots".to_owned()],
                jobs: 1,
                ..Default::default()
            })
            .unwrap();
        let r4 = engine
            .run(&ScanInput {
                snapshot_path: PathBuf::from("snap"),
                path_prefix: ".".to_owned(),
                guard_analyzers: vec!["dependency-knots".to_owned()],
                jobs: 4,
                ..Default::default()
            })
            .unwrap();

        assert_eq!(r1.findings.len(), 3);
        assert_eq!(
            serde_json::to_string(&r1).unwrap(),
            serde_json::to_string(&r4).unwrap()
        );

        // Deterministic error precedence across jobs=1 and jobs=4.
        let a1 = FakeAnalyzer::failing(
            AnalyzerMetadata {
                id: "first".to_owned(),
                ..Default::default()
            },
            "first boom",
        );
        let a2 = FakeAnalyzer::failing(
            AnalyzerMetadata {
                id: "second".to_owned(),
                ..Default::default()
            },
            "second boom",
        );
        let err_engine = ScanEngine {
            loader: None,
            analyzers: Some(vec![a1 as Arc<dyn Analyzer>, a2 as Arc<dyn Analyzer>]),
        };
        let e1 = err_engine
            .run(&ScanInput {
                jobs: 1,
                ..Default::default()
            })
            .unwrap_err();
        let e4 = err_engine
            .run(&ScanInput {
                jobs: 4,
                ..Default::default()
            })
            .unwrap_err();
        assert_eq!(e1.to_string(), e4.to_string());
        assert_eq!(e1.to_string(), "scan analyzer \"first\": first boom");
    }

    #[test]
    fn scale_determinism_jobs_1_vs_4() {
        const REGIONS: usize = 10;
        const FILES_PER_REGION: usize = 40;
        const TOTAL_FILES: usize = REGIONS * FILES_PER_REGION; // 400 files

        let mut sources = Vec::with_capacity(TOTAL_FILES + REGIONS + 32);
        let mut outgoing: BTreeMap<u32, Vec<Relationship>> = BTreeMap::new();
        let mut file_paths = Vec::with_capacity(TOTAL_FILES);
        let mut rel_count = 0usize;

        for r in 0..REGIONS {
            for f in 0..FILES_PER_REGION {
                let idx = r * FILES_PER_REGION + f;
                let fid = (idx + 1) as u32;
                let path = format!("reg_{r:02}/file_{f:02}.go");
                sources.push(Node {
                    node_id: fid,
                    kind: "file".to_owned(),
                    path: path.clone(),
                    name: format!("file_{f:02}.go"),
                    ..Default::default()
                });
                file_paths.push(path);
            }
        }

        // Semantic namespace regions for each of the 10 regions.
        for r in 0..REGIONS {
            let ns_id = 10_000 + r as u32;
            sources.push(Node {
                node_id: ns_id,
                key: format!("reg_{r:02}"),
                kind: "namespace".to_owned(),
                path: format!("reg_{r:02}/file_00.go"),
                name: format!("reg_{r:02}"),
                ..Default::default()
            });
            let mut members = Vec::with_capacity(FILES_PER_REGION);
            for f in 0..FILES_PER_REGION {
                let idx = r * FILES_PER_REGION + f;
                members.push(Relationship {
                    relation: "contains".to_owned(),
                    node: Node {
                        node_id: (idx + 1) as u32,
                        kind: "file".to_owned(),
                        path: file_paths[idx].clone(),
                        ..Default::default()
                    },
                });
            }
            rel_count += members.len();
            outgoing.insert(ns_id, members);
        }

        let mut add_edge = |src_idx: usize, dst_idx: usize, rel: &str| {
            outgoing
                .entry((src_idx + 1) as u32)
                .or_default()
                .push(Relationship {
                    relation: rel.to_owned(),
                    node: Node {
                        node_id: (dst_idx + 1) as u32,
                        kind: "file".to_owned(),
                        path: file_paths[dst_idx].clone(),
                        ..Default::default()
                    },
                });
            rel_count += 1;
        };

        // Baseline sparse intra-region dependencies.
        for r in 0..REGIONS {
            let base = r * FILES_PER_REGION;
            for f in 0..(FILES_PER_REGION - 1) {
                if f % 2 == 0 {
                    add_edge(base + f, base + f + 1, "imports");
                }
            }
        }

        // Cross-region dependency-pressure & hub-bottleneck hub at (0, 0).
        for r in 1..REGIONS {
            for f in 0..3 {
                add_edge(r * FILES_PER_REGION + f, 0, "calls");
                add_edge(0, r * FILES_PER_REGION + 10 + f, "calls");
            }
        }

        // 3-region knot across reg_01, reg_02, reg_03.
        add_edge(
            1 * FILES_PER_REGION + 5,
            2 * FILES_PER_REGION + 5,
            "imports",
        );
        add_edge(
            2 * FILES_PER_REGION + 5,
            3 * FILES_PER_REGION + 5,
            "imports",
        );
        add_edge(
            3 * FILES_PER_REGION + 5,
            1 * FILES_PER_REGION + 5,
            "imports",
        );

        // 6-hop dominant depth chain across reg_04..reg_09.
        for r in 4..9 {
            add_edge(
                r * FILES_PER_REGION + 20,
                (r + 1) * FILES_PER_REGION + 20,
                "calls",
            );
        }

        // Boundary bypass: peers in reg_02 -> gateway (reg_01/file_01) -> target (reg_03/file_01),
        // with one direct bypasser in reg_02 -> target.
        let gateway = 1 * FILES_PER_REGION + 1;
        let target = 3 * FILES_PER_REGION + 1;
        add_edge(gateway, target, "calls");
        for peer_f in 25..30 {
            add_edge(2 * FILES_PER_REGION + peer_f, gateway, "calls");
        }
        add_edge(2 * FILES_PER_REGION + 31, target, "calls");

        let graph = Graph {
            sources,
            outgoing,
            relationships: rel_count,
        };
        let loader = FakeGraphLoader::new(graph);
        let engine = ScanEngine {
            loader: Some(&loader),
            analyzers: None,
        };
        assert_eq!(
            AnalyzerRegistry::built_in().architecture_analyzers().len(),
            10
        );

        let r1 = engine
            .run(&ScanInput {
                snapshot_path: PathBuf::from("scale-snap"),
                path_prefix: ".".to_owned(),
                jobs: 1,
                ..Default::default()
            })
            .unwrap();
        let r4 = engine
            .run(&ScanInput {
                snapshot_path: PathBuf::from("scale-snap"),
                path_prefix: ".".to_owned(),
                jobs: 4,
                ..Default::default()
            })
            .unwrap();

        assert!(!r1.findings.is_empty());
        let bytes_1 = serde_json::to_vec(&r1).unwrap();
        let bytes_4 = serde_json::to_vec(&r4).unwrap();
        assert_eq!(bytes_1, bytes_4);
    }
}
