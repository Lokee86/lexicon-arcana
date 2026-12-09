use std::io::Write;

use lexicon::{
    FindFilter, Lexicon, LookupDirection, LookupNode, LookupReference, SnapshotLookup, Store,
    state_root,
};

use crate::args::{Parser, parse_usize};
use crate::repository::resolve_repository;

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 200;

pub fn find(arguments: &[String], stdout: &mut dyn Write) -> Result<(), String> {
    let options = parse_options("find", arguments, true, true)?;
    let store = prepare_store(&options)?;
    let nodes = SnapshotLookup::find_fast(
        &store,
        &options.snapshot,
        &options.term,
        &options.filter,
        options.limit,
    )
    .map_err(|error| error.to_string())?;
    if options.json {
        let items: Vec<_> = nodes.iter().map(node_json).collect();
        let encoded = serde_json::to_string_pretty(&items).map_err(|error| error.to_string())?;
        writeln!(stdout, "{encoded}").map_err(io_error)?;
        return Ok(());
    }
    for node in nodes {
        write_node_line(stdout, &node)?;
    }
    Ok(())
}

pub fn show(arguments: &[String], stdout: &mut dyn Write) -> Result<(), String> {
    let options = parse_options("show", arguments, false, false)?;
    let lookup = load(&options, false)?;
    let node = lookup
        .resolve(&options.term)
        .map_err(|error| error.to_string())?;
    if options.json {
        let encoded =
            serde_json::to_string_pretty(&node_json(&node)).map_err(|error| error.to_string())?;
        writeln!(stdout, "{encoded}").map_err(io_error)?;
        return Ok(());
    }
    writeln!(stdout, "id: {}", node.node.id).map_err(io_error)?;
    writeln!(stdout, "language: {}", node.language).map_err(io_error)?;
    writeln!(stdout, "kind: {}", node.node.kind).map_err(io_error)?;
    writeln!(stdout, "name: {}", node.node.name).map_err(io_error)?;
    writeln!(stdout, "qualified_name: {}", node.node.qualified_name).map_err(io_error)?;
    writeln!(stdout, "path: {}", node.node.path).map_err(io_error)?;
    if let Some(owner) = &node.node.owner {
        writeln!(stdout, "owner: {owner}").map_err(io_error)?;
    }
    if let Some(span) = &node.node.span {
        writeln!(
            stdout,
            "span: {}:{}:{}-{}:{}",
            span.path, span.start_line, span.start_column, span.end_line, span.end_column
        )
        .map_err(io_error)?;
    }
    if let Some(attributes) = &node.node.attributes {
        writeln!(
            stdout,
            "attributes: {}",
            serde_json::to_string(attributes).map_err(|error| error.to_string())?
        )
        .map_err(io_error)?;
    }
    Ok(())
}

pub fn refs(arguments: &[String], stdout: &mut dyn Write) -> Result<(), String> {
    relationships("refs", arguments, stdout, false)
}

pub fn calls(arguments: &[String], stdout: &mut dyn Write) -> Result<(), String> {
    relationships("calls", arguments, stdout, true)
}

fn relationships(
    command: &str,
    arguments: &[String],
    stdout: &mut dyn Write,
    calls_only: bool,
) -> Result<(), String> {
    let options = parse_options(command, arguments, true, false)?;
    let lookup = load(&options, true)?;
    let references = if calls_only {
        lookup.calls(&options.term, options.limit)
    } else {
        lookup.refs(&options.term, options.limit)
    }
    .map_err(|error| error.to_string())?;
    if options.json {
        let items: Vec<_> = references.iter().map(reference_json).collect();
        let encoded = serde_json::to_string_pretty(&items).map_err(|error| error.to_string())?;
        writeln!(stdout, "{encoded}").map_err(io_error)?;
        return Ok(());
    }
    for reference in references {
        write_reference(stdout, reference)?;
    }
    Ok(())
}

fn write_reference(output: &mut dyn Write, reference: LookupReference) -> Result<(), String> {
    match reference {
        LookupReference::Edge(value) => {
            let (direction, other) = match value.direction {
                LookupDirection::Outgoing => ("out", value.target),
                LookupDirection::Incoming => ("in", value.source),
            };
            let other_id = match value.direction {
                LookupDirection::Outgoing => &value.edge.target,
                LookupDirection::Incoming => &value.edge.source,
            };
            let label = other
                .as_ref()
                .map(|node| node.node.qualified_name.as_str())
                .unwrap_or("<external>");
            writeln!(
                output,
                "{direction}\t{}\t{label}\t{other_id}\t{}",
                value.edge.relation, value.language
            )
            .map_err(io_error)
        }
        LookupReference::Unresolved(value) => writeln!(
            output,
            "out\t{}\t? {}\t{}\t{}",
            value.record.relation, value.record.expression, value.record.reason, value.language
        )
        .map_err(io_error),
    }
}

fn write_node_line(output: &mut dyn Write, node: &LookupNode) -> Result<(), String> {
    let location = node.node.span.as_ref().map_or_else(
        || node.node.path.clone(),
        |span| format!("{}:{}", span.path, span.start_line),
    );
    writeln!(
        output,
        "{}\t{}\t{}\t{}\t{}",
        node.node.id, node.language, node.node.kind, node.node.qualified_name, location
    )
    .map_err(io_error)
}

fn node_json(entry: &LookupNode) -> serde_json::Value {
    serde_json::json!({
        "id": entry.node.id,
        "language": entry.language,
        "kind": entry.node.kind,
        "name": entry.node.name,
        "qualified_name": entry.node.qualified_name,
        "path": entry.node.path,
        "owner": entry.node.owner,
        "span": entry.node.span.as_ref().map(|span| serde_json::json!({
            "path": span.path,
            "start_line": span.start_line,
            "start_column": span.start_column,
            "end_line": span.end_line,
            "end_column": span.end_column,
        })),
    })
}

fn reference_json(reference: &LookupReference) -> serde_json::Value {
    match reference {
        LookupReference::Edge(value) => {
            let (direction, other) = match value.direction {
                LookupDirection::Outgoing => ("out", value.target.as_ref()),
                LookupDirection::Incoming => ("in", value.source.as_ref()),
            };
            let other_id = match value.direction {
                LookupDirection::Outgoing => &value.edge.target,
                LookupDirection::Incoming => &value.edge.source,
            };
            serde_json::json!({
                "kind": "edge",
                "direction": direction,
                "relation": value.edge.relation,
                "language": value.language,
                "other_id": other_id,
                "other_qualified_name": other.map(|node| node.node.qualified_name.as_str()),
                "other_path": other.map(|node| node.node.path.as_str()),
            })
        }
        LookupReference::Unresolved(value) => serde_json::json!({
            "kind": "unresolved",
            "direction": "out",
            "relation": value.record.relation,
            "language": value.language,
            "expression": value.record.expression,
            "reason": value.record.reason,
        }),
    }
}

struct LookupOptions {
    repository: Option<String>,
    snapshot: String,
    limit: usize,
    term: String,
    filter: FindFilter,
    no_refresh: bool,
    json: bool,
}

fn parse_options(
    command: &str,
    arguments: &[String],
    allow_limit: bool,
    allow_filters: bool,
) -> Result<LookupOptions, String> {
    let mut parser = Parser::new(arguments);
    let mut repository = None;
    let mut snapshot = "CURRENT".to_owned();
    let mut limit = DEFAULT_LIMIT;
    let mut term = None;
    let mut filter = FindFilter::default();
    let mut no_refresh = false;
    let mut json = false;
    while let Some(argument) = parser.next() {
        if parser.is_option() {
            match argument {
                "repo" => repository = Some(parser.value("--repo")?.to_owned()),
                "snapshot" => snapshot = parser.value("--snapshot")?.to_owned(),
                "limit" if allow_limit => limit = parse_usize("--limit", parser.value("--limit")?)?,
                "kind" if allow_filters => {
                    filter.kind = Some(parser.value("--kind")?.to_owned());
                }
                "lang" | "language" if allow_filters => {
                    filter.language = Some(parser.value("--lang")?.to_owned());
                }
                "path" if allow_filters => {
                    filter.path = Some(parser.value("--path")?.to_owned());
                }
                "all" if allow_filters => {
                    filter.include_locals = parser.boolean("--all")?;
                }
                "no-refresh" => {
                    no_refresh = parser.boolean("--no-refresh")?;
                }
                "json" => {
                    json = parser.boolean("--json")?;
                }
                _ => return Err(format!("unknown {command} option {argument:?}")),
            }
        } else if term.is_none() {
            term = Some(argument.to_owned());
        } else {
            return Err(format!("unexpected {command} argument {argument:?}"));
        }
    }
    parser.finish()?;
    if limit > MAX_LIMIT {
        return Err(format!("--limit must not exceed {MAX_LIMIT}"));
    }
    Ok(LookupOptions {
        repository,
        snapshot,
        limit,
        term: term.ok_or_else(|| format!("{command} requires a query or node selector"))?,
        filter,
        no_refresh,
        json,
    })
}

fn prepare_store(options: &LookupOptions) -> Result<Store, String> {
    let root = resolve_repository(options.repository.as_deref())?;
    let state = state_root(&root);
    if !options.no_refresh
        && options.snapshot.eq_ignore_ascii_case("CURRENT")
        && (state.join("source-state-v1").is_file() || state.join("repo").join(".git").exists())
    {
        let lexicon = Lexicon::open(&root).map_err(|error| error.to_string())?;
        lexicon
            .refresh_for_query()
            .map_err(|error| error.to_string())?;
    }
    Ok(Store::new(state))
}

fn load(options: &LookupOptions, relationships: bool) -> Result<SnapshotLookup, String> {
    let store = prepare_store(options)?;
    if relationships {
        SnapshotLookup::load(&store, &options.snapshot)
    } else {
        SnapshotLookup::load_nodes(&store, &options.snapshot)
    }
    .map_err(|error| error.to_string())
}

fn io_error(error: std::io::Error) -> String {
    error.to_string()
}
