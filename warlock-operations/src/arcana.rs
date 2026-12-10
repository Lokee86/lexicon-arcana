use std::fs::File;
use std::path::Path;

use ::arcana::benchmark::{BenchmarkCommand, BenchmarkConfig, run_mutation_benchmark};
use ::arcana::operator::{self, Command, SemanticQueryCommand, SyncCommand, VectorizeCommand};
use ::arcana::protocol::ProtocolSnapshot;
use serde_json::{Value, json};

use crate::catalog::{Arguments, Fields};
use crate::workspace::{Workspace, confined, relative};
use crate::{Error, Result};

pub(crate) fn sync(workspace: &Workspace, register: bool) -> Result<Value> {
    let prior = workspace.lexicon_snapshot(None)?;
    let executable = register.then(|| workspace.arcana_binary()).transpose()?;
    let summary = operator::run_sync_with_executable(
        &SyncCommand {
            lexicon: workspace.root.join(".lexicon"),
            state: workspace.root.join(".arcana"),
            register,
        },
        executable.as_deref(),
    )
    .map_err(failure)?;
    let state = workspace.state()?;
    Ok(
        json!({"snapshot": state["arcana"], "requested_lexicon_snapshot": prior,
        "state": state, "summary": summary.trim(), "warnings": []}),
    )
}

pub(crate) fn query(workspace: &Workspace, name: &str, options: &Fields) -> Result<Value> {
    let op = name.trim_start_matches("warlock_arcana_");
    let selection = options.word("snapshot");
    if (options.contains_key("node_id") || options.contains_key("pinned_node_ids"))
        && selection.is_none()
    {
        return Err(Error::new(
            "needs_snapshot",
            "Supply the snapshot ID that owns the selected node IDs.",
        ));
    }
    for key in ["path", "path_prefix"] {
        if let Some(value) = options.word(key) {
            confined(&workspace.root, relative(value)?)?;
        }
    }
    let (snapshot, directory) = workspace.graph_snapshot(selection)?;
    let mut request = options.clone();
    request.remove("snapshot");
    if let Some(other) = options.word("other_snapshot") {
        request.insert(
            "other_snapshot".to_owned(),
            json!(workspace.graph_snapshot(Some(other))?.1),
        );
    }
    if matches!(
        op,
        "search_nodes"
            | "resolve_symbol"
            | "resolve_file"
            | "list_nodes"
            | "export_graph"
            | "neighbors"
            | "paths"
            | "reachability"
            | "impact"
            | "dead_symbols"
            | "architecture_summary"
            | "unresolved"
            | "diff"
    ) {
        request.entry("limit").or_insert(json!(25));
    }
    request.insert("id".to_owned(), json!(1));
    request.insert("op".to_owned(), json!(op));
    let graph = ProtocolSnapshot::open(directory).map_err(failure)?;
    let result = graph.handle_line(&Value::Object(request).to_string());
    if result["ok"] != true {
        return Err(Error::new(
            result["error"]["code"].as_str().unwrap_or("command_failed"),
            result["error"]["message"]
                .as_str()
                .unwrap_or("Arcana query failed."),
        ));
    }
    Ok(json!({"snapshot": snapshot, "result": result["result"]}))
}

pub(crate) fn run(workspace: &Workspace, name: &str, arguments: &Fields) -> Result<Value> {
    match name {
        "warlock_arcana_sync" => sync(workspace, arguments.enabled("register_consumer")),
        "warlock_arcana_import_facts" | "warlock_arcana_update_facts" => {
            import(workspace, name == "warlock_arcana_update_facts", arguments)
        }
        "warlock_arcana_query_packed" => packed(workspace, arguments),
        "warlock_arcana_benchmark" => benchmark(workspace, arguments),
        "warlock_arcana_vectorize" | "warlock_arcana_semantic_query" => {
            embeddings(workspace, name == "warlock_arcana_vectorize", arguments)
        }
        _ => Err(Error::new("unknown_tool", name)),
    }
}

fn import(workspace: &Workspace, update: bool, args: &Fields) -> Result<Value> {
    let facts = workspace.file(args.word("facts").unwrap())?;
    let mut command = if update {
        let (_, base) = workspace.graph_snapshot(args.word("snapshot"))?;
        let mut command = vec![
            "update-facts".into(),
            "--base".into(),
            path_arg(&base.join("repository.manifest"))?,
        ];
        for path in args.words("changed_paths") {
            confined(&workspace.root, relative(&path)?)?;
            command.extend(["--changed".into(), path]);
        }
        command
    } else {
        let mut command = vec!["import-facts".into()];
        args.flags(
            &[
                ("adapter", "--adapter"),
                ("adapter_version", "--adapter-version"),
            ],
            &mut command,
        );
        command
    };
    let artifact = workspace.artifact_dir("graph-")?;
    let output = artifact.path().join("snapshot");
    command.extend([
        "--facts".into(),
        path_arg(&facts)?,
        "--output".into(),
        path_arg(&output)?,
    ]);
    let summary = match operator::parse(command).map_err(failure)? {
        Command::ImportFacts(command) => operator::run_import_facts(&command).map_err(failure)?,
        Command::UpdateFacts(command) => operator::run_update_facts(&command).map_err(failure)?,
        _ => unreachable!("fixed Arcana import commands"),
    };
    let retained = artifact.keep();
    Ok(
        json!({"snapshot": workspace.artifact(&retained)["id"], "artifact": workspace.artifact(&output), "summary": summary.trim()}),
    )
}

fn packed(workspace: &Workspace, args: &Fields) -> Result<Value> {
    let graph = workspace.file(args.word("graph").unwrap())?;
    let catalogue = workspace.file(args.word("catalogue").unwrap())?;
    let mut command = vec![
        "query".into(),
        "--graph".into(),
        path_arg(&graph)?,
        "--catalogue".into(),
        path_arg(&catalogue)?,
        "--name".into(),
        args.word("name").unwrap().into(),
    ];
    args.flags(
        &[("reverse", "--reverse"), ("relation", "--relation")],
        &mut command,
    );
    let Command::Query(command) = operator::parse(command).map_err(failure)? else {
        unreachable!("fixed Arcana packed query command");
    };
    let result = operator::run_query(&command).map_err(failure)?;
    Ok(json!({"result": result.trim()}))
}

fn benchmark(workspace: &Workspace, args: &Fields) -> Result<Value> {
    let artifact = workspace.artifact_dir("benchmark-")?;
    let mut flags = vec![
        "--tier".to_owned(),
        args.word("tier").unwrap_or("small").into(),
        "--samples".into(),
        args.number("samples", 3).to_string(),
        "--queries".into(),
        args.number("queries", 50).to_string(),
    ];
    args.flags(
        &[("topology", "--topology"), ("seed", "--seed")],
        &mut flags,
    );
    let command = BenchmarkCommand::parse(flags.iter().map(String::as_str)).map_err(failure)?;
    let configuration = BenchmarkConfig::new(
        command.graph,
        command.query_count,
        command.sample_count as usize,
        artifact.path(),
        false,
    );
    let report = run_mutation_benchmark(&configuration).map_err(failure)?;
    let csv = artifact.path().join("measurements.csv");
    report.write_csv(File::create(&csv)?).map_err(failure)?;
    let _ = artifact.keep();
    Ok(json!({"summary": report.human_summary().trim(), "artifact": workspace.artifact(&csv)}))
}

fn embeddings(workspace: &Workspace, vectorize: bool, args: &Fields) -> Result<Value> {
    let endpoint = workspace.endpoint()?.to_owned();
    let (snapshot, _) = workspace.graph_snapshot(None)?;
    let state = workspace.root.join(".arcana");
    if vectorize {
        let summary = operator::run_vectorize(&VectorizeCommand {
            state,
            endpoint,
            batch_size: args.number("batch_size", 32) as usize,
            batch_concurrency: args.number("batch_concurrency", 1) as usize,
        })
        .map_err(failure)?;
        return Ok(json!({"snapshot": snapshot, "summary": summary.trim()}));
    }
    if args.word("snapshot").is_some_and(|id| id != snapshot) {
        return Err(Error::new(
            "needs_current_snapshot",
            "Arcana uses vectors for the current managed snapshot.",
        ));
    }
    let output = operator::run_semantic_query(&SemanticQueryCommand {
        state,
        expected_snapshot: Some(snapshot.clone()),
        endpoint,
        query: args.word("query").unwrap().to_owned(),
        limit: args.number("limit", 10) as usize,
        json: true,
    })
    .map_err(failure)?;
    Ok(json!({"snapshot": snapshot, "result": serde_json::from_str::<Value>(&output)?}))
}

pub(crate) fn path_arg(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::new("invalid_path", "Warlock requires UTF-8 paths."))
}

fn failure(error: impl std::fmt::Display) -> Error {
    Error::new("command_failed", error)
}
