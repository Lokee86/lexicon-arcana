# Warlock for Hermes

Warlock gives Hermes local repository indexing, semantic lookup, graph analysis, and architecture policy through Lexicon, Arcana, and Pitlord. It works with one operator-selected checkout per Hermes profile. Hermes loads five workflow skills and one local stdio MCP server.

## Setup

Use Hermes 1.0.0 or newer with MCP enabled and make uv and Python available on the Hermes backend. Install the official [Warlock v0.4.0 bundle](https://github.com/Lokee86/warlock-toolchain/releases/tag/v0.4.0) for your OS and CPU. Verify the ZIP against the published SHA-256 manifest and extract it. Keep `bin/` and `adapters/` together.

After catalogue admission, install with `hermes plugins install warlock --no-enable`. To install a published pin before admission, use `hermes plugins install Lokee86/warlock-toolchain/integrations/hermes --ref <full-commit-sha> --no-enable`. For a local development copy, place the package directory at `<active Hermes profile>/plugins/warlock/`.

Set these nonsecret values in the active Hermes profile's .env file or the backend environment.

| Setting | Value |
| --- | --- |
| `WARLOCK_REPO` | Absolute path to the trusted checkout to analyze. |
| `WARLOCK_HOME` | Absolute path to the extracted Warlock bundle containing `bin/` and `adapters/`. |
| `WARLOCK_EMBEDDING_ENDPOINT` | Optional approved Arcana plain HTTP embedding URL, for example `http://127.0.0.1:9876/v1`. |
| `WARLOCK_CONSUMER_PRESETS` | Optional absolute path to an operator-owned JSON file of allowed Lexicon consumer definitions. |

Enable the package and start a new Hermes session.

```sh
hermes plugins enable warlock
hermes plugins list
```

Ask Hermes to call `warlock_status`. Hermes discovers the connection at session startup. The launcher uses uv offline and checks the bundle's `VERSION` and `warlock-mcp --version` before opening stdio. Restart the backend after changing the authorized checkout or bundle. A gateway or container needs the checkout, bundle, uv, and Python on its own machine.

Windows and Linux use x86-64 Warlock binaries. macOS supports Apple Silicon and Intel. Additional language runtimes follow the [Warlock installation reference](https://github.com/Lokee86/warlock-toolchain/blob/main/docs/reference/installation.md).

## Workflows

Start with `warlock_status`. For first use, ask Hermes to invoke `warlock_lexicon_init` and approve indexing. Lexicon publishes a snapshot and Warlock synchronizes Arcana.

- Find code with `warlock_lexicon_find` using a query and optional language, kind, or path. Inspect the match with `warlock_lexicon_show` and trace direct references or calls. Verify material conclusions against the source span.
- Trace a cross-service call by resolving endpoints with `warlock_arcana_resolve_symbol` or `warlock_arcana_search_nodes`. Carry the returned snapshot ID with both node IDs into `warlock_arcana_paths` or `warlock_arcana_shortest_call_chain`.
- Review a refactor by recording the before snapshot and querying `warlock_arcana_impact`. After editing, approve `warlock_lexicon_scan`. Compare the graphs with `warlock_arcana_diff` and compare policy results with `warlock_pitlord_diff`. The policy result includes introduced, resolved, and persistent findings.
- Run architecture diagnostics with `warlock_pitlord_inspect` or `warlock_pitlord_scan`. The default scan runs architecture and semantic analyzers. Choose `clippy` or `all` explicitly to include Cargo Clippy.
- Manage policy using `warlock_pitlord_schema`, `warlock_pitlord_validate`, and `warlock_pitlord_check` against a selected snapshot. Use `warlock_pitlord_baseline` to preview a baseline. A separate approved `warlock_pitlord_save` writes a candidate policy or baseline. To update a file, supply its current SHA-256 so changed bytes trigger a new review.
- Request `save_report: true` on a supported Pitlord report tool for a complete approved export into profile artifacts. Use graph pagination and narrower scopes for inline evidence.

Hermes prefixes tool names with `mcp__warlock__`. Ask for `warlock_help` with topic `tools` for the command list, an exact tool name for its input schema, or a skill name for guidance. The command reference comes from the tool definitions.

## State and approval

The plugin reads the configured trusted checkout and Warlock state and runs separately installed executables as the local user. Snapshot queries keep their published snapshot identity. Initialization, scans, rebuilds, and watches can write `.lexicon/` and `.arcana/`. Exports write to the package's profile data directory. Indexing, cleanup, watch control, consumer changes, saves, report exports, Clippy, and embeddings require interactive MCP consent. A client without interactive consent receives an approval error.

Lexicon reads trusted project inputs and can launch language adapters. Optional Cargo Clippy can run build scripts and resolve dependencies. A watcher may run approved local consumers until stopped or until its MCP connection ends. Arcana registration uses the bundle executable. For another consumer, the operator supplies its exact definition in the preset file and uses its name with `warlock_lexicon_consumer_add`.

```json
{
  "my-consumer": {
    "command": "/absolute/path/to/approved-consumer",
    "args": ["--local-mode"],
    "timeout_seconds": 60
  }
}
```

Embeddings send graph-derived text or query text to the configured HTTP endpoint and cache vectors in the checkout. Use an endpoint you trust. Backend children receive a limited OS and toolchain environment. The plugin uses zero provider credentials and telemetry. The launcher uses the Python standard library and starts the locally installed Warlock executable.

## Troubleshooting

- For `setup_required`, confirm the active backend sees both paths and the extracted release includes its adapters. `warlock_status` reports component versions.
- For `needs_sync`, run `warlock_arcana_sync` or retry the refresh. Verify the reported Lexicon and Arcana snapshot IDs.
- For `unapproved_consumer`, review local definitions and configure a matching preset or remove the stale registration. Reinitialize against the selected bundle if the stored adapter root points elsewhere.
- For `approval_required`, rerun in an interactive Hermes session that supports MCP form consent.
- If Warlock fails to start, check the backend log. Confirm uv can find Python with `uv python find`, and run `bin/warlock-mcp --version` from the extracted bundle. The launcher expects `warlock-mcp 0.4.0`. Use `bin\warlock-mcp.exe` on Windows.
- For a result limit, narrow the path, depth, or page. Use an approved report export for a complete large Pitlord report.

## Catalogue review

The package ships portable manifests, a launcher, and five skills. Validate the source pin with `hermes plugins validate /path/to/integrations/hermes --install-deps`. Tools register through MCP. Verify the official Warlock ZIP before setup and review the checkout and requested effects at each approval.

See the [submission instructions](../../docs/development/hermes-plugin.md) and the [Hermes catalogue admission rules](https://hermesagent.com/docs/developer-guide/plugins/catalog-submission).
