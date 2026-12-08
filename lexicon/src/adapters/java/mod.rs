mod dependencies;
mod discovery;
mod facts;
mod lexer;
mod parser;
mod parser_helpers;
mod relationships;
mod runtime;
mod runtime_arguments;
mod runtime_calls;
mod runtime_dataflow;

use std::collections::BTreeMap;

use crate::{
    AdapterError, AdapterMode, AdapterRequest, Analysis, FACT_SCHEMA_VERSION, FactHeader,
    LanguageAdapter,
};

use dependencies::{analyze_dependency_manifest, parent_container};
use discovery::{RepositorySource, base_name, discover_repository};
use facts::FactSet;
use lexer::{LexError, Token, lex_java};
use parser::parse_java_source_tokens;
use relationships::AnalysisState;

const MAX_LEX_WORKERS: usize = 8;
const PARALLEL_LEX_THRESHOLD: usize = 64;

pub const ADAPTER_VERSION: &str = "0.2.0";

#[derive(Debug, Default)]
pub struct JavaAdapter;

impl LanguageAdapter for JavaAdapter {
    fn implementation_version(&self) -> &'static str {
        ADAPTER_VERSION
    }

    fn implementation_fingerprint(&self) -> String {
        super::fingerprint::source_fingerprint(
            ADAPTER_VERSION,
            &[
                ("mod.rs", include_bytes!("mod.rs")),
                ("dependencies.rs", include_bytes!("dependencies.rs")),
                ("discovery.rs", include_bytes!("discovery.rs")),
                ("facts.rs", include_bytes!("facts.rs")),
                ("lexer.rs", include_bytes!("lexer.rs")),
                ("parser.rs", include_bytes!("parser.rs")),
                ("parser_helpers.rs", include_bytes!("parser_helpers.rs")),
                ("relationships.rs", include_bytes!("relationships.rs")),
                ("runtime.rs", include_bytes!("runtime.rs")),
                (
                    "runtime_arguments.rs",
                    include_bytes!("runtime_arguments.rs"),
                ),
                ("runtime_calls.rs", include_bytes!("runtime_calls.rs")),
                ("runtime_dataflow.rs", include_bytes!("runtime_dataflow.rs")),
            ],
        )
    }

    fn analyze(&self, request: &AdapterRequest) -> Result<Analysis, AdapterError> {
        if request.language != "java" {
            return Err(AdapterError::new(format!(
                "Java adapter received language {:?}",
                request.language
            )));
        }

        let snapshot = discover_repository(&request.repository)?;
        let mut facts = FactSet::default();
        let repository_id = facts.add_node(
            "repository",
            &snapshot.name,
            ".",
            &snapshot.name,
            &snapshot.name,
            None,
            None,
            None,
            None,
        );

        let mut directory_ids = BTreeMap::new();
        for dir in &snapshot.directories {
            let id = facts.add_node(
                "directory",
                base_name(dir),
                dir,
                dir,
                dir,
                None,
                None,
                None,
                None,
            );
            let parent = parent_container(&repository_id, &directory_ids, dir).to_owned();
            facts.add_edge(&parent, &id, "contains", None, None, None);
            directory_ids.insert(dir.clone(), id);
        }

        for manifest in &snapshot.manifests {
            analyze_dependency_manifest(&mut facts, &repository_id, &directory_ids, manifest);
        }

        let mut state = AnalysisState::new(repository_id, facts);
        let lexed = lex_sources(snapshot.sources);
        for item in lexed {
            let file_id = state.facts.add_node(
                "file",
                base_name(&item.path),
                &item.path,
                &item.path,
                &item.path,
                Some(&item.path),
                None,
                None,
                Some(&item.content),
            );
            let parent =
                parent_container(&state.repository_id, &directory_ids, &item.path).to_owned();
            state
                .facts
                .add_edge(&parent, &file_id, "contains", Some(&item.path), None, None);
            let Some((text, tokens, lex_errors)) = item.parsed else {
                let module_id = state.add_module(&file_id, &item.path, "");
                state.facts.add_unresolved(
                    &module_id,
                    "defines",
                    "invalid UTF-8 or NUL-containing source",
                    "unsupported-form",
                    Some(&item.path),
                    None,
                    None,
                );
                continue;
            };
            parse_java_source_tokens(&mut state, &file_id, &item.path, text, tokens, lex_errors);
        }

        state.resolve_imports();
        state.resolve_relationships();
        state.resolve_type_references();
        state.resolve_runtime_semantics();

        let incremental = request.mode == AdapterMode::Incremental;
        Ok(Analysis::new(
            FactHeader {
                adapter_version: ADAPTER_VERSION.into(),
                changed_files: incremental.then(|| normalized(&request.changed_files)),
                language: "java".into(),
                mode: incremental.then(|| "incremental".into()),
                record: "lexicon".into(),
                removed_files: incremental.then(|| normalized(&request.removed_files)),
                repository: snapshot.name,
                schema_version: FACT_SCHEMA_VERSION,
                shared_complete: incremental.then_some(true),
            },
            state.facts.into_records(),
        ))
    }
}

struct LexedSource {
    content: Vec<u8>,
    path: String,
    parsed: Option<(String, Vec<Token>, Vec<LexError>)>,
}

fn lex_one(source: RepositorySource) -> LexedSource {
    if !source.valid {
        return LexedSource {
            content: source.content,
            path: source.path,
            parsed: None,
        };
    }
    let text = String::from_utf8(source.content.clone())
        .expect("validated UTF-8 source must convert cleanly");
    let (tokens, errors) = lex_java(&text);
    LexedSource {
        content: source.content,
        path: source.path,
        parsed: Some((text, tokens, errors)),
    }
}

fn lex_sources(sources: Vec<RepositorySource>) -> Vec<LexedSource> {
    if sources.len() < PARALLEL_LEX_THRESHOLD {
        return sources.into_iter().map(lex_one).collect();
    }
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, MAX_LEX_WORKERS.min(sources.len()));
    if workers <= 1 {
        return sources.into_iter().map(lex_one).collect();
    }
    let mut buckets: Vec<Vec<(usize, RepositorySource)>> =
        (0..workers).map(|_| Vec::new()).collect();
    let total = sources.len();
    for (idx, source) in sources.into_iter().enumerate() {
        buckets[idx % workers].push((idx, source));
    }
    let mut ordered: Vec<Option<LexedSource>> = (0..total).map(|_| None).collect();
    std::thread::scope(|scope| {
        let handles = buckets
            .into_iter()
            .map(|bucket| {
                scope.spawn(move || {
                    bucket
                        .into_iter()
                        .map(|(idx, src)| (idx, lex_one(src)))
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>();
        for handle in handles {
            for (idx, item) in handle.join().expect("Java lexer worker panicked") {
                ordered[idx] = Some(item);
            }
        }
    });
    ordered
        .into_iter()
        .map(|item| item.expect("missing lexed Java source"))
        .collect()
}

fn normalized(paths: &[String]) -> Vec<String> {
    let mut values: Vec<String> = paths.iter().map(|path| path.replace('\\', "/")).collect();
    values.sort();
    values.dedup();
    values
}
