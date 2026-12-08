use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::{EdgeRecord, SourceSpan, UnresolvedRecord};

use super::http::{HttpContract, HttpProducer};
use super::model::{Library, Node, SourceFile, SourceIndex};
use super::source::collect_source_files;

pub(crate) struct ProofInputs {
    pub(crate) signal_files: BTreeSet<String>,
    pub(crate) eligible_files: BTreeSet<String>,
    pub(crate) constants: HashMap<String, HashSet<String>>,
    pub(crate) http_providers: HashMap<String, Vec<HttpProducer>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub http_contracts: usize,
    pub http_links: usize,
    pub message_channels: usize,
    pub message_links: usize,
    pub config_keys: usize,
    pub processes: usize,
    pub process_links: usize,
    pub commands: usize,
    pub command_links: usize,
    pub protocols: usize,
    pub protocol_links: usize,
    pub state_paths: usize,
    pub state_links: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolveResult {
    pub repository: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<EdgeRecord>,
    pub unresolved: Vec<UnresolvedRecord>,
    pub summary: Summary,
}

pub(crate) struct Resolver<'a> {
    pub(crate) index: SourceIndex<'a>,
    pub(crate) result: ResolveResult,
    pub(crate) nodes: HashMap<String, Node>,
    pub(crate) edges: HashMap<String, EdgeRecord>,
    pub(crate) unresolved: HashMap<String, UnresolvedRecord>,
    pub(crate) constants: HashMap<String, HashSet<String>>,
    pub(crate) http: Vec<HttpContract>,
    pub(crate) http_sources: Vec<HttpProducer>,
    pub(crate) http_providers: HashMap<String, Vec<HttpProducer>>,
    pub(crate) file_signaled: bool,
}

pub fn resolve(
    source_root: &Path,
    libraries: &[Library],
) -> Result<ResolveResult, crate::ScanExecutionError> {
    resolve_detailed(source_root, libraries).map(|(result, _)| result)
}

pub(crate) fn resolve_detailed(
    source_root: &Path,
    libraries: &[Library],
) -> Result<(ResolveResult, ProofInputs), crate::ScanExecutionError> {
    let allowed_languages = libraries
        .iter()
        .map(|library| library.language.clone())
        .collect::<HashSet<_>>();
    let source_started = crate::perf::start();
    let files = collect_source_files(source_root, &allowed_languages)?;
    if let Some(source_started) = source_started {
        crate::perf::emit(
            "interstack.source_loading",
            source_started.elapsed(),
            &[("files", files.len() as u64)],
        );
    }
    let repository = libraries
        .iter()
        .find_map(|library| (!library.repository.is_empty()).then(|| library.repository.clone()))
        .unwrap_or_else(|| {
            source_root
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("repository")
                .to_owned()
        });
    let index_started = crate::perf::start();
    let index = SourceIndex::new(libraries);
    if let Some(index_started) = index_started {
        crate::perf::emit(
            "interstack.source_index",
            index_started.elapsed(),
            &[
                ("libraries", libraries.len() as u64),
                (
                    "nodes",
                    libraries
                        .iter()
                        .map(|library| library.nodes.len() as u64)
                        .sum(),
                ),
            ],
        );
    }
    let mut resolver = Resolver {
        index,
        result: ResolveResult {
            repository,
            nodes: Vec::new(),
            edges: Vec::new(),
            unresolved: Vec::new(),
            summary: Summary::default(),
        },
        nodes: HashMap::new(),
        edges: HashMap::new(),
        unresolved: HashMap::new(),
        constants: HashMap::new(),
        http: Vec::new(),
        http_sources: Vec::new(),
        http_providers: HashMap::new(),
        file_signaled: false,
    };

    let mut signal_files = BTreeSet::new();
    let eligible_files: BTreeSet<String> = files.iter().map(|file| file.path.clone()).collect();

    let detection_started = crate::perf::start();
    let phase = crate::perf::start();
    for file in &files {
        resolver.file_signaled = false;
        resolver.collect_constants(file);
        if resolver.file_signaled {
            signal_files.insert(file.path.clone());
        }
    }
    if let Some(phase) = phase {
        crate::perf::emit(
            "interstack.constants",
            phase.elapsed(),
            &[("files", files.len() as u64)],
        );
    }
    let phase = crate::perf::start();
    for file in &files {
        resolver.file_signaled = false;
        resolver.detect_http_consumers(file);
        resolver.detect_message_consumers(file);
        if resolver.file_signaled {
            signal_files.insert(file.path.clone());
        }
    }
    if let Some(phase) = phase {
        crate::perf::emit(
            "interstack.consumers",
            phase.elapsed(),
            &[("files", files.len() as u64)],
        );
    }
    let phase = crate::perf::start();
    for file in &files {
        resolver.file_signaled = false;
        resolver.collect_http_path_providers(file);
        if resolver.file_signaled {
            signal_files.insert(file.path.clone());
        }
    }
    if let Some(phase) = phase {
        crate::perf::emit(
            "interstack.http_providers",
            phase.elapsed(),
            &[("files", files.len() as u64)],
        );
    }
    let mut stages = [Duration::ZERO; 6];
    for file in &files {
        resolver.file_signaled = false;
        let started = crate::perf::start();
        resolver.detect_http_producers(file);
        if let Some(started) = started {
            stages[0] += started.elapsed();
        }
        let started = crate::perf::start();
        resolver.detect_message_producers(file);
        if let Some(started) = started {
            stages[1] += started.elapsed();
        }
        let started = crate::perf::start();
        resolver.detect_config_reads(file);
        if let Some(started) = started {
            stages[2] += started.elapsed();
        }
        let started = crate::perf::start();
        resolver.detect_boundary_config(file);
        if let Some(started) = started {
            stages[3] += started.elapsed();
        }
        let started = crate::perf::start();
        resolver.detect_process_contracts(file);
        if let Some(started) = started {
            stages[4] += started.elapsed();
        }
        let started = crate::perf::start();
        resolver.detect_state_contracts(file);
        if let Some(started) = started {
            stages[5] += started.elapsed();
        }
        if resolver.file_signaled {
            signal_files.insert(file.path.clone());
        }
    }
    if detection_started.is_some() {
        for (label, elapsed) in [
            ("interstack.http_producers", stages[0]),
            ("interstack.message_producers", stages[1]),
            ("interstack.config_reads", stages[2]),
            ("interstack.boundary_config", stages[3]),
            ("interstack.process_contracts", stages[4]),
            ("interstack.state_contracts", stages[5]),
        ] {
            crate::perf::emit(label, elapsed, &[("files", files.len() as u64)]);
        }
    }
    if let Some(detection_started) = detection_started {
        crate::perf::emit(
            "interstack.contract_detection",
            detection_started.elapsed(),
            &[("files", files.len() as u64)],
        );
    }

    let linking_started = crate::perf::start();
    resolver.resolve_http_producers();
    resolver.finish();
    if let Some(linking_started) = linking_started {
        crate::perf::emit(
            "interstack.linking",
            linking_started.elapsed(),
            &[
                ("nodes", resolver.result.nodes.len() as u64),
                ("edges", resolver.result.edges.len() as u64),
                ("unresolved", resolver.result.unresolved.len() as u64),
            ],
        );
    }
    let proof_inputs = ProofInputs {
        signal_files,
        eligible_files,
        constants: resolver.constants,
        http_providers: resolver.http_providers,
    };
    Ok((resolver.result, proof_inputs))
}

/// Runs the exact production interstack detectors on a single source file using
/// the repository's previously proved global constants and HTTP path providers.
/// Returns `true` if the file triggers any interstack detector or constant/provider.
pub(crate) fn probe_single_file(
    file: &SourceFile,
    library: &Library,
    global_constants: &HashMap<String, HashSet<String>>,
    global_http_providers: &HashMap<String, Vec<HttpProducer>>,
) -> bool {
    let libraries = std::slice::from_ref(library);
    let index = SourceIndex::new(libraries);
    let mut resolver = Resolver {
        index,
        result: ResolveResult {
            repository: library.repository.clone(),
            nodes: Vec::new(),
            edges: Vec::new(),
            unresolved: Vec::new(),
            summary: Summary::default(),
        },
        nodes: HashMap::new(),
        edges: HashMap::new(),
        unresolved: HashMap::new(),
        constants: HashMap::new(),
        http: Vec::new(),
        http_sources: Vec::new(),
        http_providers: HashMap::new(),
        file_signaled: false,
    };

    resolver.collect_constants(file);
    if resolver.file_signaled {
        return true;
    }
    resolver.constants = global_constants.clone();
    resolver.http_providers = global_http_providers.clone();

    resolver.detect_http_consumers(file);
    resolver.detect_message_consumers(file);
    resolver.collect_http_path_providers(file);
    resolver.detect_http_producers(file);
    resolver.detect_message_producers(file);
    resolver.detect_config_reads(file);
    resolver.detect_boundary_config(file);
    resolver.detect_process_contracts(file);
    resolver.detect_state_contracts(file);
    resolver.file_signaled
}

impl Resolver<'_> {
    fn finish(&mut self) {
        self.result.nodes = self.nodes.values().cloned().collect();
        self.result.edges = self.edges.values().cloned().collect();
        self.result.unresolved = self.unresolved.values().cloned().collect();
    }

    pub(crate) fn add_node(&mut self, node: Node) {
        if !node.id.is_empty() {
            self.file_signaled = true;
            self.nodes.insert(node.id.clone(), node);
        }
    }

    pub(crate) fn add_edge(&mut self, edge: EdgeRecord) {
        if edge.source.is_empty() || edge.target.is_empty() || edge.relation.is_empty() {
            return;
        }
        self.file_signaled = true;
        self.edges.insert(edge_sort_key(&edge), edge);
    }

    pub(crate) fn add_unresolved(&mut self, item: UnresolvedRecord) {
        if item.source.is_empty()
            || item.relation.is_empty()
            || item.expression.is_empty()
            || item.reason.is_empty()
        {
            return;
        }
        self.file_signaled = true;
        self.unresolved.insert(unresolved_sort_key(&item), item);
    }

    pub(crate) fn unique_string(&self, name: &str) -> Option<String> {
        let values = self.constants.get(name)?;
        (values.len() == 1).then(|| values.iter().next().expect("one value").clone())
    }
}

pub(crate) fn line_span(path: &str, line: usize, text: &str) -> SourceSpan {
    let end_column = text.chars().count().saturating_add(1).max(2) as u64;
    SourceSpan {
        path: path.to_owned(),
        start_line: line as u64,
        start_column: 1,
        end_line: line as u64,
        end_column,
    }
}

pub(crate) fn attributes(values: impl IntoIterator<Item = (&'static str, Value)>) -> Option<Value> {
    let map = values
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect::<Map<_, _>>();
    (!map.is_empty()).then_some(Value::Object(map))
}

pub(crate) fn span_sort_key(span: Option<&SourceSpan>) -> String {
    span.map(|span| {
        format!(
            "{}:{:010}:{:010}:{:010}:{:010}",
            span.path, span.start_line, span.start_column, span.end_line, span.end_column
        )
    })
    .unwrap_or_default()
}

fn edge_sort_key(edge: &EdgeRecord) -> String {
    format!(
        "{}\0{}\0{}\0{}",
        edge.source,
        edge.target,
        edge.relation,
        span_sort_key(edge.span.as_ref())
    )
}

fn unresolved_sort_key(item: &UnresolvedRecord) -> String {
    format!(
        "{}\0{}\0{}\0{}\0{}",
        item.source,
        item.relation,
        item.expression,
        item.reason,
        span_sort_key(item.span.as_ref())
    )
}
