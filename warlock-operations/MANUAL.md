# Warlock 0.3.2

Use Lexicon to locate declarations and direct relationships, Arcana to traverse the verified repository graph, and Pitlord to diagnose architecture and evaluate policies.

## Setup

Open the repository root or an authorized linked worktree. The operator selects a matching Warlock release bundle for language adapters and, when registering it as a Lexicon consumer, the Arcana executable. Use `warlock_status` for the current component versions, adapter location, published snapshots, and next setup action. Use `warlock_lexicon_doctor` for adapter and consumer diagnostics.

Request `warlock_lexicon_init` to publish the initial Lexicon snapshot and Arcana graph. Review the checkout and effects before approving. Index writes create or update the ignored `.lexicon` and `.arcana` directories. Use `warlock_lexicon_languages` to inspect language selection and `warlock_lexicon_set_languages` to change it.

## Tool and skill reference

Call `warlock_help` with `{"topic":"tools"}` for the tool catalog. Pass an exact tool name for its description, input schema, and declared effects. Call it with a skill name for workflow guidance. The five skill topics are `warlock`, `lexicon`, `arcana`, `pitlord-diagnostics`, and `pitlord-policy`.

## Refactor review

1. Record the Lexicon and Arcana IDs from `warlock_status`. Find affected declarations with `warlock_lexicon_find` using `{"query":"dispatch","limit":10}`. Inspect the exact selector with `warlock_lexicon_show` or `warlock_lexicon_calls`.
2. Resolve the symbol with `warlock_arcana_resolve_symbol` and pass the returned snapshot ID and node ID to `warlock_arcana_impact`. Use paths, unresolved edges, and source spans to verify evidence in the checkout.
3. After editing, approve `warlock_lexicon_scan` and record the new IDs. If Lexicon published and Arcana failed, run `warlock_arcana_sync` before asking about the current graph.
4. Pass the earlier graph ID as `other_snapshot` to `warlock_arcana_diff`. When a policy exists, pass both snapshot IDs and its relative path to `warlock_pitlord_diff`. Review introduced, resolved, and persistent findings against source.

An omitted snapshot selects the current publication. Select a retained ID to reproduce evidence without refreshing. Arcana node IDs are local to their graph. Use the graph snapshot ID that owns any node ID supplied to a query. A current graph lookup requires the two published generations to match.

## Policy and operator workflows

Use `warlock_pitlord_schema` and `warlock_pitlord_validate` to inspect or validate inputs. Use `warlock_pitlord_check` to evaluate a policy, `warlock_pitlord_analyze` to inspect areas, and `warlock_pitlord_baseline` to preview baseline JSON. Review the candidate and destination before `warlock_pitlord_save`. Supply the current file's SHA-256 to update it. A completed gate can return `passed: false` with a full report.

Generated exports live in the host profile's Warlock artifacts directory. Pass an `artifact:<id>/<file>` input to reuse an exported fact file, or a standalone graph artifact ID to query that graph. Narrow large queries with filters and pagination. Use `save_report: true` for full Pitlord output and approve the file write.

Preview garbage collection before applying it. Apply with the same retention count and the preview token. Start a watcher only for a session that should scan and sync on changes. Prefer an explicit scan when gathering evidence for a specific edit. Use the operator's configured consumer presets and embedding endpoint. Archive and Demon Docs integrations are deferred.
