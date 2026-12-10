# Documentation Coverage

Parent index: [Development Documentation](INDEX.md)

## Purpose

Map active Lexicon + Arcana product ownership to canonical current documentation after Grimoire retirement.

## Overview

Current coverage contains two independently usable analysis products plus shared release, documentation, policy, and benchmark infrastructure. Historical Grimoire documentation is retained only as historical evidence and is not listed as an active owner here.

## Product and component coverage

| Boundary | Implementation | Canonical current owner |
| --- | --- | --- |
| Lexicon application and publication lifecycle | `lexicon-cli/src/`, `lexicon/src/api/`, `lexicon/src/scan/`, `lexicon/src/storage/`, `lexicon/src/repository/` | [Lexicon documentation](../../lexicon/docs/README.md), [Lexicon operator how-to](../../lexicon/docs/HOWTO.md), [Lexicon Rust migration](../../lexicon/docs/RUST_MIGRATION.md) |
| Lexicon Rust migration foundation, storage/publication, materialization, dependency/topology, scan planning, transaction, configuration/repository-state, adapter-host, scope/execution, scan-engine parity, and oracle | `lexicon/src/`, `lexicon/evaluation/rust_migration/` | [Lexicon Rust migration](../../lexicon/docs/RUST_MIGRATION.md) |
| Lexicon language semantics | `lexicon/adapters/`, `lexicon/spec/` | [Lexicon architecture](../../lexicon/docs/ARCHITECTURE.md), [Lexicon contracts](../../lexicon/spec/README.md) |
| Arcana application and graph lifecycle | `arcana/src/` | [Arcana documentation](../../arcana/docs/README.md) |
| Lexicon → Arcana ingestion | `arcana/src/lexicon/`, `arcana/src/repository/` | [Lexicon contract](../../arcana/docs/LEXICON_CONTRACT.md) |
| Shared L+A build/install/release and production agent skill | `scripts/workflow.py`, `scripts/install.py`, `.github/workflows/release.yml`, `skills/lexicon-arcana/SKILL.md` | [Release workflow](release-workflow.md), [Installation](../reference/installation.md) |
| Warlock stdio MCP lifecycle, approval, and results | `warlock-mcp/src/main.rs`, `warlock-mcp/tests/stdio.rs` | [Warlock MCP reference](../reference/warlock-mcp.md) |
| Linked Warlock operations and host tool schemas | `warlock-operations/src/`, `arcana/src/operator.rs`, `pitlord/pitlord-cli/src/lib.rs` | [Warlock manual](../../warlock-operations/MANUAL.md) |
| Hermes Warlock plugin, release pin, and catalogue entry generation | `integrations/hermes/`, `scripts/hermes_catalog_entry.py`, `.github/workflows/hermes-plugin.yml` | [Hermes plugin manual](../../integrations/hermes/README.md) |
| Architecture enforcement | `tools/pitlord/` | [Architecture verification](architecture-verification.md) |
| Repository-analysis benchmark evidence | `evaluation/` | [Testing and benchmarks](testing-and-benchmarks.md), [Agent benchmark findings](agent-benchmark-findings.md) |
| Snapshot-bound Lexicon dependency topology index, legacy bootstrap and scoped planning | `lexicon/src/storage/dependency_index_*.rs`, `lexicon/src/storage/materialize.rs`, `lexicon/src/storage/store.rs` | [Phase 2 index and acceptance](lexicon-incremental-phase2-2026-10-01.md), [Phase 3 delta and lifecycle](lexicon-incremental-phase3-2026-10-01.md), [Phase 4 isolated legacy bootstrap](lexicon-incremental-phase4-2026-10-01.md), [Lexicon architecture](../../lexicon/docs/ARCHITECTURE.md), [Snapshot contract](../../lexicon/spec/snapshots-v1.md) |
| Opt-in production Lexicon scan diagnostics, disposable benchmarks and blocked pinned-Hermes acceptance | `lexicon/src/perf.rs`, `lexicon/src/repository/`, `lexicon/src/storage/dependency.rs`, `lexicon/src/scan/`, `lexicon/evaluation/performance/incremental_phase0*.py`, `incremental_phase5_*.py` | [Phase 0 instrumentation](lexicon-incremental-phase0-2026-10-01.md), [Phase 1 Git mirror](lexicon-incremental-phase1-2026-10-01.md), [Phase 5 failed acceptance](lexicon-incremental-phase5-2026-10-01.md), [Lexicon development](../../lexicon/docs/DEVELOPMENT.md) |
| Direct Lexicon lookup (`find`/`show`/`refs`/`calls`), snapshot-bound lookup index, pre-query auto-refresh, mirror-free racy-stat `source-state-v1` direct scanning, and Interstack verified no-op proofs | `lexicon-cli/src/commands_lookup.rs`, `lexicon/src/lookup/`, `lexicon/src/api/scan.rs`, `lexicon/src/repository/source_state.rs`, `lexicon/src/scan/direct.rs`, `lexicon/src/interstack/proof.rs` | [Lexicon application](../../lexicon/docs/APPLICATION.md), [Lexicon architecture](../../lexicon/docs/ARCHITECTURE.md), [Lexicon reference](../reference/lexicon.md), [Lexicon operator how-to](../../lexicon/docs/HOWTO.md), [Interstack incremental refresh](../planning/lexicon-interstack-delta-refresh.md) |
| Documentation governance | `.standards/`, `docs-standard*.json`, `scripts/check_docs.py` | [Documentation policy](../documentation-policy.md), [Documentation procedure](../documentation-procedure.md) |

## Machine-readable contracts

| Contract | Implementation owner | Canonical current owner |
| --- | --- | --- |
| Lexicon facts, immutable objects, snapshot manifests, and consumer definitions | `lexicon/spec/`, `lexicon/src/facts/`, `lexicon/src/storage/`, `lexicon/src/consumer/` | [Lexicon architecture](../../lexicon/docs/ARCHITECTURE.md), [Lexicon application](../../lexicon/docs/APPLICATION.md), [Lexicon Rust migration](../../lexicon/docs/RUST_MIGRATION.md) |
| Lexicon fact-object binary v2 and compatibility rules | `lexicon/src/storage/`, `lexicon/spec/objects-v2.md` | [Fact-object v2](../../lexicon/spec/objects-v2.md), [Lexicon application](../../lexicon/docs/APPLICATION.md), [Lexicon Rust migration](../../lexicon/docs/RUST_MIGRATION.md) |
| Rust-language analysis, Tree-sitter file shards, deterministic merge, cross-file linking, and incomplete-source evidence | `lexicon/src/adapters/rust/`, `lexicon/src/languages/definition.rs` | [Lexicon Rust migration](../../lexicon/docs/RUST_MIGRATION.md), [Lexicon status](../../lexicon/docs/STATUS.md) |
| Private Go semantic-observation protocol v2, generic frontend transport, native Rust policy/materialization, packaged helper/version boundary, runtime discovery/diagnostics, and installed-tree execution | `lexicon/adapters/go-semantic/`, `lexicon/src/adapters/frontend/`, `lexicon/src/adapters/go/`, `scripts/workflow.py`, `scripts/install.py` | [Go adapter](../../lexicon/docs/GO_ADAPTER.md), [Adapter authoring](../../lexicon/docs/ADAPTER_AUTHORING.md), [Lexicon Rust migration](../../lexicon/docs/RUST_MIGRATION.md) |
| Lexicon v1 snapshot ingestion, including the optional dependency index field | `arcana/src/lexicon/`, `scripts/workflow.py` | [Arcana ingestion contract](../../arcana/docs/LEXICON_CONTRACT.md), [Release workflow](release-workflow.md) |
| `arcana.query.v1` | `arcana/src/protocol/` | [Arcana application](../../arcana/docs/APPLICATION.md), [Arcana architecture](../../arcana/docs/ARCHITECTURE.md) |
| Arcana repository, binary repository-store, graph, snapshot, and overlay formats | `arcana/src/repository/`, `arcana/src/repository_store/`, `arcana/src/storage/`, `arcana/src/snapshot/` | [Repository snapshots](../../arcana/docs/repository-snapshots.md), [Arcana architecture](../../arcana/docs/ARCHITECTURE.md) |
| Optional Arcana semantic graph index | `arcana/src/vector/` | [Arcana vector index](../../arcana/docs/vector-index.md) |

`grimoire.discovery.v1`, Grimoire MCP framing, stable discovery handles, investigation sessions, document-vector manifests, and Grimoire repository-state contracts are retired historical interfaces. They have no active implementation owner.

## Stateful flows

| Flow | Canonical current owner |
| --- | --- |
| Lexicon analysis, immutable publication, recovery, and incremental scan | [Lexicon architecture](../../lexicon/docs/ARCHITECTURE.md), [Lexicon Rust migration](../../lexicon/docs/RUST_MIGRATION.md) |
| Arcana verified ingestion, graph publication, overlays, and compaction | [Arcana architecture](../../arcana/docs/ARCHITECTURE.md), [Repository snapshots](../../arcana/docs/repository-snapshots.md) |
| Combined build, protocol verification, packaging, and installation on Windows and Linux x86-64 and macOS Apple Silicon and Intel | [Release workflow](release-workflow.md) |
| Higher-level agent/task/context orchestration | Warlock or another consumer; not owned by this repository |

## Interactive query runtime

`arcana/src/repository/repository_query_snapshot.rs`, `arcana/src/repository/architecture.rs`, `repository_store/reader_file_queries.rs`, and `repository_store/search_scratch.rs` own immutable query generations, persisted index reads, bulk section-buffered node entry loading (`load_entries` / `load_node_kinds_and_paths`), bounded scans, and temporary search scratch. Canonical contracts are [Repository snapshots](../../arcana/docs/repository-snapshots.md), [Arcana architecture](../../arcana/docs/ARCHITECTURE.md), and [Arcana development](../../arcana/docs/DEVELOPMENT.md). Workspace owns downstream child-process session reuse.

## Code map

| Concern | Primary implementation | Related verification |
| --- | --- | --- |
| Root Cargo workspace and licensing | `Cargo.toml`, `Cargo.lock`, `LICENSE.md`, `LICENSING.md`, `CONTRIBUTING.md` | `cargo test --workspace --all-targets --locked` |
| Shared documentation policy | `.standards/docs_policy/`, `docs-standard*.json` | documentation-standard CI and `scripts/check_docs.py` |
| Architecture policy | `tools/pitlord/policy.json`, `tools/pitlord/repository.json` | Pitlord validation/check in root workflow and CI |
| Pitlord Rust workspace crates | `pitlord/` (`pitlord-core`, `pitlord-arcana`, `pitlord-policy`, `pitlord-scan`, `pitlord-docguard`, `pitlord-calibrate`, `pitlord-report`, `pitlord-cli`) | `cargo test -p pitlord-* --all-targets --locked` |
| Release composition and installed L+A skill | `scripts/workflow.py`, `scripts/install.py`, `skills/lexicon-arcana/SKILL.md` | `scripts/test_workflow.py` and Pitlord policy |
| Lexicon | `lexicon/` | Lexicon package and adapter tests |
| Arcana | `arcana/` | Arcana Cargo tests and protocol capability check |
| Benchmark evidence | `evaluation/` | result-local summaries, grounding records, and benchmark reports |

## Related docs

- [Behavioral contract matrix](behavioral-contract-matrix.md)
- [Component architecture](../architecture/components.md)
- [Analysis stack](../architecture/analysis-stack.md)
- [Architecture verification](architecture-verification.md)

## Notes

Update this map when an active public command, machine-readable contract, stateful flow, release surface, or component boundary changes. Do not add retired Grimoire responsibilities back as active owners merely to preserve historical documentation shape.
