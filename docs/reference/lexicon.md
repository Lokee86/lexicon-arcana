# Lexicon reference

Parent index: [Reference](INDEX.md)

## Purpose

Define the current direct Lexicon command surface, generated repository state, scan lifecycle, semantic lookup workflow, Arcana handoff, and implementation ownership.

## Overview

Lexicon converts repository source into immutable normalized semantic facts. As of `0.2.0`, the native Rust `lexicon` library and `lexicon-cli` executable are the production Lexicon runtime; legacy Go engine code and Go language adapters have been retired (only `adapters/go-semantic/` remains in Go to invoke Go's type checker for Go repositories).

Grimoire is retired. Operators and consumers invoke Lexicon directly, and Arcana consumes published Lexicon snapshots through the explicit snapshot/consumer boundary.

For a task-oriented first-use guide, start with the [Lexicon operator how-to](../../lexicon/docs/HOWTO.md). For exact command semantics, use [Lexicon application](../../lexicon/docs/APPLICATION.md).

## Command access

Use the standalone executable:

```text
lexicon <command> ...
```

The active command families are:

| Command | Purpose |
| --- | --- |
| `init` | Initialize `.lexicon/`, select languages, analyze the repository, and publish the first snapshot. |
| `scan` | Reconcile source changes and publish or confirm the current immutable snapshot. |
| `rebuild` | Force complete analysis for all or selected enabled languages. |
| `demon` | Optionally watch the repository and feed changes into the same scan transaction. |
| `languages` | Inspect or change enabled languages. |
| `status` | Report repository, snapshot, enabled/detected languages, and consumers. |
| `doctor` | Validate repository state, adapters, storage, and consumer configuration. |
| `export` | Reconstruct verified JSONL from an immutable snapshot. |
| `gc` | Remove unreachable immutable state while preserving current/retained/pinned snapshots. |
| `consumer` | Manage deterministic post-publication consumers such as Arcana. |
| `version` | Report build identity. |

Lexicon also provides direct bounded semantic lookup commands (`find`, `show`, `refs`, and `calls`) with automatic pre-query freshness refresh and flat snapshot-bound lookup indexes.

Use Arcana for deeper graph traversal, reachability, impact, paths, call chains, and architecture-community analysis.

## Normal operator path

First use:

```text
lexicon init --repo /path/to/repository
lexicon status --repo /path/to/repository
lexicon doctor --repo /path/to/repository
```

After source changes:

```text
lexicon scan --repo /path/to/repository
```

For bounded semantic lookups directly against the published snapshot, use `lexicon find`, `lexicon show`, `lexicon refs`, and `lexicon calls`. For deeper graph traversal, impact analysis, and paths, synchronize Arcana from the published Lexicon snapshot and use Arcana's validated query protocol.

## State layout

```text
.lexicon/
  config.json
  CURRENT
  LOCK
  PENDING
  source-state-v1
  interstack-proofs/
  lookup-index/
  consumers/
  consumer-state/
  objects/
  snapshots/
```

`.lexicon/` is generated Lexicon state and should normally be ignored by the source repository. A repository-root `.lexiconignore` is different: it is authored repository configuration and may be committed when its exclusions are shared project policy. The native Rust adapter honors `.lexiconignore` during both `Cargo.toml` manifest discovery and `.rs` source discovery, and filters `cargo metadata` packages against accepted manifests (note that Cargo itself still reads workspace members declared in an active root `Cargo.toml`, so an invalid ignored workspace member can still fail `cargo metadata`).

`CURRENT` names the published immutable snapshot. Readers resolve it and then read the referenced manifest and objects. `source-state-v1` tracks racy-stat-guarded file stamps and SHA-256 content hashes directly against the working tree without duplicating source files into `.lexicon/repo/` (legacy `.lexicon/repo/` mirrors upgrade cleanly on the next scan).

## Scan lifecycle

A normal scan:

1. resolves the repository and configuration;
2. scans the relevant working tree against `.lexicon/source-state-v1` (skipping racy-stat-verified clean files and hashing changed candidates in parallel);
3. calculates source/configuration changes (`A`/`M`/`D`/`R100`);
4. selects complete or safely scoped analysis;
5. executes the registered native Rust and external language adapters;
6. validates and materializes immutable fact objects;
7. publishes or confirms the immutable snapshot;
8. advances `CURRENT` atomically when publication changes;
9. invokes registered consumers in deterministic order.

A consumer failure does not invalidate the already-published Lexicon snapshot.

## Arcana handoff

Register Arcana after Lexicon has a valid snapshot:

```text
arcana sync \
  --lexicon /path/to/repository/.lexicon \
  --state /path/to/repository/.arcana \
  --register
```

Later successful Lexicon scans can invoke the registered one-shot Arcana sync. Explicit `arcana sync` remains valid.

`.arcana/` is Arcana-owned generated state and should also normally be ignored.

## Runtime ownership

As of `0.2.0`, the Rust `lexicon` crate and separate `lexicon-cli` crate are the sole Lexicon implementation. The legacy Go engine (`cmd/`, `internal/`, `go.mod`) and legacy Go adapters (`c-family`, `gdscript`, `generic`, `java`, `kotlin`, `lotusscript`) are retired; only `lexicon/adapters/go-semantic/` remains in Go to invoke Go's type checker for Go repositories.

Migration history and remaining external adapter boundaries are recorded in [Rust migration](../../lexicon/docs/RUST_MIGRATION.md).

Linked hosts can bind scans to an explicit adapter root, suppress automatic subprocess dispatch, and run the exact consumer definition approved by the operator. Lookup tools use a published snapshot without an implicit refresh. [Warlock manual](../../warlock-operations/MANUAL.md)

## Code map

| Concern | Current implementation | Verification |
| --- | --- | --- |
| CLI host and command dispatch | `lexicon-cli/src/` | `lexicon-cli/tests/`, module tests |
| Public library and repository lifecycle | `lexicon/src/api/`, `lexicon/src/repository/`, `lexicon/src/scan/` | `lexicon/tests/public_api.rs`, scan/repository tests |
| Configuration and repository policy | `lexicon/src/config/`, `lexicon/src/repository/` | config/private-state/repository-policy tests |
| Immutable objects, snapshots, export, GC | `lexicon/src/storage/` | storage/publication/recovery/export/GC tests |
| Consumers | `lexicon/src/consumer/`, `lexicon-cli/src/commands_consumer.rs` | consumer execution and CLI tests |
| Semantic lookup | `lexicon/src/lookup/`, `lexicon-cli/src/commands_lookup.rs` | lookup tests |
| Language adapters & bridges | `lexicon/src/adapters/` (including Rust bridges for `go-semantic`, Roslyn `csharp`, and `typescript`) | adapter-specific Rust and integration tests |
| External runtimes & parity suites | `lexicon/adapters/` | external helper and parity suites |
| Versioned contracts | `lexicon/spec/` | contract/golden compatibility tests |

## Related docs

- [Lexicon operator how-to](../../lexicon/docs/HOWTO.md)
- [Lexicon application](../../lexicon/docs/APPLICATION.md)
- [Lexicon architecture](../../lexicon/docs/ARCHITECTURE.md)
- [Rust migration](../../lexicon/docs/RUST_MIGRATION.md)
- [Arcana operator how-to](../../arcana/docs/HOWTO.md)
- [Installation](installation.md)

## Notes

Direct source inspection remains authoritative for implementation details. Lexicon supplies deterministic semantic evidence; Arcana owns graph traversal; higher-level agent/task orchestration belongs to consumers such as Warlock.
