use std::fmt;
use std::path::PathBuf;

use crate::repository::RelationKind;
use crate::vector::DEFAULT_ENDPOINT;

pub const USAGE: &str = "Usage: arcana [OPTIONS] [COMMAND]\n\nOptions:\n    -h, --help       Print this help message\n    -V, --version    Print version information\n\nCommands:\n    benchmark        Compare overlays with packed snapshot rebuilds\n    import-facts     Compile facts into a verified repository snapshot\n    update-facts     Replace changed-file facts and create a graph overlay\n    sync             Synchronize from Lexicon's current immutable snapshot\n    query            Query exact node names from a packed graph\n    protocol         Serve machine-readable JSONL snapshot queries\n    vectorize        Build an optional semantic index for the current graph\n    semantic-query   Search the current semantic graph index\n\nImport facts:\n    arcana import-facts --facts <FILE> --output <NEW-DIRECTORY> [--adapter <NAME>] [--adapter-version <VERSION>]\n\nUpdate facts:\n    arcana update-facts --base <repository.manifest> --facts <FILE> --changed <PATH>... --output <NEW-DIRECTORY>\n\nSync:\n    arcana sync [--lexicon <DIRECTORY>] [--state <DIRECTORY>] [--register]\n\nQuery:\n    arcana query --graph <FILE> --catalogue <FILE> --name <EXACT-NAME> [--reverse] [--relation <RELATION>]\n\nProtocol:\n    arcana protocol --snapshot <DIRECTORY>\n\nVectorize:\n    arcana vectorize [--state <DIRECTORY>] [--endpoint <URL>] [--batch-size <N>] [--batch-concurrency <N>]\n\nSemantic query:\n    arcana semantic-query --query <TEXT> [--state <DIRECTORY>] [--expected-snapshot <ID>] [--endpoint <URL>] [--limit <N>] [--json]";

#[derive(Debug)]
pub enum Command {
    Help,
    Version,
    Benchmark(Vec<String>),
    ImportFacts(ImportFactsCommand),
    UpdateFacts(UpdateFactsCommand),
    Sync(SyncCommand),
    Query(QueryCommand),
    Protocol(ProtocolCommand),
    Vectorize(VectorizeCommand),
    SemanticQuery(SemanticQueryCommand),
}

#[derive(Debug)]
pub struct ImportFactsCommand {
    pub facts: PathBuf,
    pub output: PathBuf,
    pub adapter_name: String,
    pub adapter_version: String,
}

#[derive(Debug)]
pub struct UpdateFactsCommand {
    pub base: PathBuf,
    pub facts: PathBuf,
    pub changed: Vec<String>,
    pub output: PathBuf,
}

#[derive(Debug)]
pub struct SyncCommand {
    pub lexicon: PathBuf,
    pub state: PathBuf,
    pub register: bool,
}

#[derive(Debug)]
pub struct QueryCommand {
    pub graph: PathBuf,
    pub catalogue: PathBuf,
    pub name: String,
    pub reverse: bool,
    pub relation: Option<RelationKind>,
}

#[derive(Debug)]
pub struct ProtocolCommand {
    pub snapshot: PathBuf,
}

#[derive(Debug)]
pub struct VectorizeCommand {
    pub state: PathBuf,
    pub endpoint: String,
    pub batch_size: usize,
    pub batch_concurrency: usize,
}

#[derive(Debug)]
pub struct SemanticQueryCommand {
    pub state: PathBuf,
    pub expected_snapshot: Option<String>,
    pub endpoint: String,
    pub query: String,
    pub limit: usize,
    pub json: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CliParseError {
    MissingValue(String),
    MissingRequired(&'static str),
    UnknownFlag(String),
    UnexpectedArgument(String),
    InvalidRelation(String),
    InvalidNumber { option: String, value: String },
}

impl fmt::Display for CliParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingValue(option) => write!(formatter, "missing value for {option}"),
            Self::MissingRequired(option) => write!(formatter, "missing required option {option}"),
            Self::UnknownFlag(flag) => write!(formatter, "unknown flag '{flag}'"),
            Self::UnexpectedArgument(argument) => {
                write!(formatter, "unexpected argument '{argument}'")
            }
            Self::InvalidRelation(relation) => write!(formatter, "unknown relation '{relation}'"),
            Self::InvalidNumber { option, value } => {
                write!(formatter, "invalid value {value:?} for {option}")
            }
        }
    }
}

impl std::error::Error for CliParseError {}

pub fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Command, CliParseError> {
    let mut arguments = arguments.into_iter();
    let Some(command) = arguments.next() else {
        return Ok(Command::Help);
    };
    let rest = arguments.collect::<Vec<_>>();
    match command.as_str() {
        "-h" | "--help" if rest.is_empty() => Ok(Command::Help),
        "-V" | "--version" if rest.is_empty() => Ok(Command::Version),
        "benchmark" => Ok(Command::Benchmark(rest)),
        "import-facts" => Ok(Command::ImportFacts(parse_import_facts(rest)?)),
        "update-facts" => Ok(Command::UpdateFacts(parse_update_facts(rest)?)),
        "sync" => Ok(Command::Sync(parse_sync(rest)?)),
        "query" => Ok(Command::Query(parse_query(rest)?)),
        "protocol" => Ok(Command::Protocol(parse_protocol(rest)?)),
        "vectorize" => Ok(Command::Vectorize(parse_vectorize(rest)?)),
        "semantic-query" => Ok(Command::SemanticQuery(parse_semantic_query(rest)?)),
        argument => Err(CliParseError::UnexpectedArgument(argument.to_owned())),
    }
}

fn parse_import_facts(arguments: Vec<String>) -> Result<ImportFactsCommand, CliParseError> {
    let mut facts = None;
    let mut output = None;
    let mut adapter_name = None;
    let mut adapter_version = None;
    parse_options(arguments, |option, value| match option {
        "--facts" => set_path(&mut facts, value.as_deref(), "--facts"),
        "--output" => set_path(&mut output, value.as_deref(), "--output"),
        "--adapter" => set_string(&mut adapter_name, value.as_deref(), "--adapter"),
        "--adapter-version" => {
            set_string(&mut adapter_version, value.as_deref(), "--adapter-version")
        }
        option => Err(CliParseError::UnknownFlag(option.to_owned())),
    })?;
    Ok(ImportFactsCommand {
        facts: facts.ok_or(CliParseError::MissingRequired("--facts"))?,
        output: output.ok_or(CliParseError::MissingRequired("--output"))?,
        adapter_name: adapter_name.unwrap_or_else(|| "manual".to_owned()),
        adapter_version: adapter_version.unwrap_or_else(|| "1".to_owned()),
    })
}

fn parse_update_facts(arguments: Vec<String>) -> Result<UpdateFactsCommand, CliParseError> {
    let mut base = None;
    let mut facts = None;
    let mut changed = Vec::new();
    let mut output = None;
    parse_options(arguments, |option, value| match option {
        "--base" => set_path(&mut base, value.as_deref(), "--base"),
        "--facts" => set_path(&mut facts, value.as_deref(), "--facts"),
        "--changed" => {
            changed.push(value.ok_or_else(|| CliParseError::MissingValue("--changed".to_owned()))?);
            Ok(())
        }
        "--output" => set_path(&mut output, value.as_deref(), "--output"),
        option => Err(CliParseError::UnknownFlag(option.to_owned())),
    })?;
    if changed.is_empty() {
        return Err(CliParseError::MissingRequired("--changed"));
    }
    Ok(UpdateFactsCommand {
        base: base.ok_or(CliParseError::MissingRequired("--base"))?,
        facts: facts.ok_or(CliParseError::MissingRequired("--facts"))?,
        changed,
        output: output.ok_or(CliParseError::MissingRequired("--output"))?,
    })
}

fn parse_sync(arguments: Vec<String>) -> Result<SyncCommand, CliParseError> {
    let mut lexicon = None;
    let mut state = None;
    let mut register = false;
    parse_options(arguments, |option, value| match option {
        "--lexicon" => set_path(&mut lexicon, value.as_deref(), "--lexicon"),
        "--state" => set_path(&mut state, value.as_deref(), "--state"),
        "--register" if value.is_none() => {
            register = true;
            Ok(())
        }
        option => Err(CliParseError::UnknownFlag(option.to_owned())),
    })?;
    Ok(SyncCommand {
        lexicon: lexicon.unwrap_or_else(|| PathBuf::from(".lexicon")),
        state: state.unwrap_or_else(|| PathBuf::from(".arcana")),
        register,
    })
}

fn parse_query(arguments: Vec<String>) -> Result<QueryCommand, CliParseError> {
    let mut graph = None;
    let mut catalogue = None;
    let mut name = None;
    let mut reverse = false;
    let mut relation = None;
    parse_options(arguments, |option, value| match option {
        "--graph" => set_path(&mut graph, value.as_deref(), "--graph"),
        "--catalogue" => set_path(&mut catalogue, value.as_deref(), "--catalogue"),
        "--name" => set_string(&mut name, value.as_deref(), "--name"),
        "--relation" => {
            let value = value
                .as_deref()
                .ok_or(CliParseError::MissingValue("--relation".to_owned()))?;
            relation = Some(parse_relation(value)?);
            Ok(())
        }
        "--reverse" if value.is_none() => {
            reverse = true;
            Ok(())
        }
        option => Err(CliParseError::UnknownFlag(option.to_owned())),
    })?;
    Ok(QueryCommand {
        graph: graph.ok_or(CliParseError::MissingRequired("--graph"))?,
        catalogue: catalogue.ok_or(CliParseError::MissingRequired("--catalogue"))?,
        name: name.ok_or(CliParseError::MissingRequired("--name"))?,
        reverse,
        relation,
    })
}

fn parse_protocol(arguments: Vec<String>) -> Result<ProtocolCommand, CliParseError> {
    let mut snapshot = None;
    parse_options(arguments, |option, value| match option {
        "--snapshot" => set_path(&mut snapshot, value.as_deref(), "--snapshot"),
        option => Err(CliParseError::UnknownFlag(option.to_owned())),
    })?;
    Ok(ProtocolCommand {
        snapshot: snapshot.ok_or(CliParseError::MissingRequired("--snapshot"))?,
    })
}

fn parse_vectorize(arguments: Vec<String>) -> Result<VectorizeCommand, CliParseError> {
    let mut state = None;
    let mut endpoint = None;
    let mut batch_size = None;
    let mut batch_concurrency = None;
    parse_options(arguments, |option, value| match option {
        "--state" => set_path(&mut state, value.as_deref(), "--state"),
        "--endpoint" => set_string(&mut endpoint, value.as_deref(), "--endpoint"),
        "--batch-size" => set_usize(&mut batch_size, value.as_deref(), "--batch-size"),
        "--batch-concurrency" => set_usize(
            &mut batch_concurrency,
            value.as_deref(),
            "--batch-concurrency",
        ),
        option => Err(CliParseError::UnknownFlag(option.to_owned())),
    })?;
    Ok(VectorizeCommand {
        state: state.unwrap_or_else(|| PathBuf::from(".arcana")),
        endpoint: endpoint.unwrap_or_else(|| DEFAULT_ENDPOINT.to_owned()),
        batch_size: batch_size.unwrap_or(32),
        batch_concurrency: batch_concurrency.unwrap_or(1),
    })
}

fn parse_semantic_query(arguments: Vec<String>) -> Result<SemanticQueryCommand, CliParseError> {
    let mut state = None;
    let mut expected_snapshot = None;
    let mut endpoint = None;
    let mut query = None;
    let mut limit = None;
    let mut json = false;
    parse_options(arguments, |option, value| match option {
        "--state" => set_path(&mut state, value.as_deref(), "--state"),
        "--expected-snapshot" => set_string(
            &mut expected_snapshot,
            value.as_deref(),
            "--expected-snapshot",
        ),
        "--endpoint" => set_string(&mut endpoint, value.as_deref(), "--endpoint"),
        "--query" => set_string(&mut query, value.as_deref(), "--query"),
        "--limit" => set_usize(&mut limit, value.as_deref(), "--limit"),
        "--json" if value.is_none() => {
            json = true;
            Ok(())
        }
        option => Err(CliParseError::UnknownFlag(option.to_owned())),
    })?;
    Ok(SemanticQueryCommand {
        state: state.unwrap_or_else(|| PathBuf::from(".arcana")),
        expected_snapshot,
        endpoint: endpoint.unwrap_or_else(|| DEFAULT_ENDPOINT.to_owned()),
        query: query.ok_or(CliParseError::MissingRequired("--query"))?,
        limit: limit.unwrap_or(10),
        json,
    })
}

fn parse_options<F>(arguments: Vec<String>, mut parse: F) -> Result<(), CliParseError>
where
    F: FnMut(&str, Option<String>) -> Result<(), CliParseError>,
{
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        if !argument.starts_with('-') {
            return Err(CliParseError::UnexpectedArgument(argument));
        }
        let (option, inline) = argument
            .split_once('=')
            .map_or((argument.as_str(), None), |(option, value)| {
                (option, Some(value))
            });
        if matches!(option, "--reverse" | "--register" | "--json") {
            parse(option, inline.map(str::to_owned))?;
            continue;
        }
        let value = match inline {
            Some(value) if !value.is_empty() => Some(value.to_owned()),
            Some(_) => return Err(CliParseError::MissingValue(option.to_owned())),
            None => match arguments.next() {
                Some(value) if !value.starts_with('-') => Some(value),
                Some(value) => return Err(CliParseError::UnexpectedArgument(value)),
                None => None,
            },
        };
        parse(option, value)?;
    }
    Ok(())
}

fn set_path(
    destination: &mut Option<PathBuf>,
    value: Option<&str>,
    option: &'static str,
) -> Result<(), CliParseError> {
    let value = value.ok_or(CliParseError::MissingValue(option.to_owned()))?;
    if destination.replace(PathBuf::from(value)).is_some() {
        return Err(CliParseError::UnexpectedArgument(format!(
            "duplicate {option}"
        )));
    }
    Ok(())
}

fn set_string(
    destination: &mut Option<String>,
    value: Option<&str>,
    option: &'static str,
) -> Result<(), CliParseError> {
    let value = value.ok_or(CliParseError::MissingValue(option.to_owned()))?;
    if destination.replace(value.to_owned()).is_some() {
        return Err(CliParseError::UnexpectedArgument(format!(
            "duplicate {option}"
        )));
    }
    Ok(())
}

fn set_usize(
    destination: &mut Option<usize>,
    value: Option<&str>,
    option: &'static str,
) -> Result<(), CliParseError> {
    let value = value.ok_or(CliParseError::MissingValue(option.to_owned()))?;
    let parsed = value.parse().map_err(|_| CliParseError::InvalidNumber {
        option: option.to_owned(),
        value: value.to_owned(),
    })?;
    if parsed == 0 {
        return Err(CliParseError::InvalidNumber {
            option: option.to_owned(),
            value: value.to_owned(),
        });
    }
    if destination.replace(parsed).is_some() {
        return Err(CliParseError::UnexpectedArgument(format!(
            "duplicate {option}"
        )));
    }
    Ok(())
}

fn parse_relation(value: &str) -> Result<RelationKind, CliParseError> {
    match value {
        "contains" => Ok(RelationKind::Contains),
        "defines" => Ok(RelationKind::Defines),
        "references" => Ok(RelationKind::References),
        "imports" => Ok(RelationKind::Imports),
        "calls" => Ok(RelationKind::Calls),
        "possible-calls" => Ok(RelationKind::PossibleCalls),
        "passes-to" => Ok(RelationKind::PassesTo),
        "converts-to" => Ok(RelationKind::ConvertsTo),
        "implements" => Ok(RelationKind::Implements),
        "uses-trait" => Ok(RelationKind::UsesTrait),
        "overrides" => Ok(RelationKind::Overrides),
        "reads" => Ok(RelationKind::Reads),
        "writes" => Ok(RelationKind::Writes),
        "annotates" => Ok(RelationKind::Annotates),
        "extends" => Ok(RelationKind::Extends),
        "includes" => Ok(RelationKind::Includes),
        "depends-on" => Ok(RelationKind::DependsOn),
        "tests" => Ok(RelationKind::Tests),
        "documents" => Ok(RelationKind::Documents),
        "generates" => Ok(RelationKind::Generates),
        value => Err(CliParseError::InvalidRelation(value.to_owned())),
    }
}
