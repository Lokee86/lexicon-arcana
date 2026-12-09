# Warlock Toolchain (Lexicon + Arcana)

**Deterministic repository intelligence, graph analysis, architecture policy, and documentation tooling for developers and coding agents.**

This repository (`Lokee86/warlock-toolchain`) is the unified Apache 2.0 Rust Cargo workspace for the Warlock toolchain. It currently builds and ships **Lexicon** and **Arcana**, and is structured as a multi-crate workspace ready to host the upcoming Rust library + CLI ports of **Pitlord** (architecture policy and diagnosis) and **Archivist** (codemap and documentation governance, formerly Demon Docs).

Large repositories force humans and agents to repeatedly rediscover the same structure: where symbols live, what calls what, which files depend on a change, and where architectural boundaries actually sit. Lexicon + Arcana turns that work into reusable, queryable repository state.

- **Lexicon** performs polyglot semantic analysis and publishes immutable facts about files, symbols, calls, dataflow, dependencies, and unresolved relationships.
- **Arcana** provides a reusable deterministic graph engine and includes a repository-analysis layer that consumes verified Lexicon snapshots to publish queryable repository/call graphs with traversal, impact, paths, call chains, architecture summaries, and unresolved-reference queries.

The pair is designed to augment direct source inspection, not replace it: use deterministic repository facts to find the right evidence faster, then inspect the source that owns the answer.

### Measured agent impact

On a frozen Detekt repository investigation, completion-bounded Lexicon + Arcana reduced an agent from **25 to 19 started inference/tool items**, **470.2s to 300.6s wall time**, **1.906M to 1.472M total input tokens**, and **195k to 113k fresh input tokens** relative to plain repository exploration while preserving accepted answer quality and grounding. These are task-specific measurements, not universal performance guarantees. See [Agent benchmark findings](docs/development/agent-benchmark-findings.md).

## Product model

```text
repository source
    -> Lexicon
       semantic facts + immutable .lexicon snapshot
    -> Arcana
       repository/call graph + immutable .arcana snapshot
    -> humans, agents, Warlock, Pitlord, other consumers
```

Ordinary developer tools remain first-class alongside the analysis stack:

```text
source files + Git + ripgrep + IDE/file reads
```

Lexicon and Arcana are not intended to replace direct source inspection. They provide semantic and structural information that is expensive or error-prone to rediscover repeatedly.

## Why the pair

Lexicon owns language semantics. Arcana owns graph semantics. Keeping those domains separate lets each remain deterministic, independently testable, independently usable, and replaceable without forcing consumers through one monolithic analysis runtime.

## Quick start

Build both **Lexicon** and **Arcana** from the root Cargo workspace (single Rust toolchain and unified `Cargo.lock`):

```text
cargo build --release --locked --workspace
```

Initialize repository semantic state once:

```text
target/release/lexicon init --repo /path/to/repository --adapters lexicon/adapters
```

Synchronize Arcana from the published Lexicon snapshot and register it for automatic updates after Lexicon publications:

```text
target/release/arcana sync \
  --lexicon /path/to/repository/.lexicon \
  --state /path/to/repository/.arcana \
  --register
```

Query symbols and direct relationships directly with automatic pre-query refresh (pass `--no-refresh` to read the existing snapshot without checking the working tree):

```text
lexicon find ScanEngine --repo /path/to/repository --kind type
lexicon show ScanEngine --repo /path/to/repository
lexicon refs ScanEngine --repo /path/to/repository
lexicon calls ScanEngine --repo /path/to/repository
```

Explicit manual scans remain available when desired:

```text
lexicon scan --repo /path/to/repository
```

For legacy C# repositories not yet registered in the Rust host, the historical Go reference remains pinned at `758af9daf6e71fc0a7ebb837875efe366f6403fd`. See the [installation guide](docs/reference/installation.md) for full build and install details.

For the day-to-day operator workflow, generated-state guidance, and troubleshooting, see the [Lexicon how-to](lexicon/docs/HOWTO.md) and [Arcana how-to](arcana/docs/HOWTO.md).

## Lexicon

Lexicon currently provides semantic adapters for major repository languages including Go, Rust, Python, Ruby, JavaScript/TypeScript, Svelte, GDScript, C/C++, C#, Java, Kotlin, LotusScript, and conservative generic fallback surfaces.

Its stable responsibilities are:

- normalized semantic facts;
- immutable content-addressed fact objects;
- atomic repository snapshots;
- incremental analysis with deterministic fallback;
- adapter/runtime validation;
- direct export and consumer hooks.

See [Lexicon documentation](lexicon/docs/README.md) and [Lexicon contracts](lexicon/spec/README.md).

## Arcana

Arcana is a reusable graph library plus a bundled repository-analysis application. Its domain-neutral core is usable independently of Lexicon; the repository layer in this repository maps Lexicon facts into that graph core and exposes the current repository-oriented CLI and protocol.

Its stable graph-engine responsibilities are:

- reusable `NodeId`, `EdgeKind`, `Edge`, and `GraphDataset` primitives;
- packed forward/reverse graph storage;
- immutable snapshots, overlays, and compaction;
- symbol and file resolution;
- neighbours and transitive impact;
- bounded paths and shortest call chains;
- unresolved-reference evidence;
- operational-role and architecture summaries;
- optional semantic graph entry points through an external OpenAI-compatible embedding endpoint.

The bundled repository layer additionally owns Lexicon ingestion, repository facts/catalogues, repository snapshots, and the repository-oriented `arcana.query.v1` protocol. Other domains may consume Arcana's graph library directly without using those repository semantics. Reliquary is one such consumer: it uses Arcana graph primitives and traversal beneath its own memory/entity/observation domain model.

The stable machine protocol identifier for the bundled repository layer is `arcana.query.v1`.

See [Arcana documentation](arcana/docs/README.md) and [Lexicon integration contract](arcana/docs/LEXICON_CONTRACT.md).

## Agent use

The intended agent pattern is deliberately simple:

1. use Lexicon facts to find semantic owners and language relationships;
2. use Arcana only when a graph question is useful;
3. inspect source directly for implementation authority;
4. use Git/history only when historical evidence is actually required;
5. stop once the requested conclusion is supported.

The production `skills/lexicon-arcana/SKILL.md` ships in the combined bundle and is installed to supported agent skill roots. It uses normal `.lexicon/` and `.arcana/` state and contains no benchmark environment-variable or Grimoire dependency.

## State

| Directory | Owner | Status |
| --- | --- | --- |
| `.lexicon/` | Lexicon | Active |
| `.arcana/` | Arcana | Active |
| `.grimoire/` | Retired Grimoire layer | Migration/history only |

Arcana records the exact Lexicon snapshot it consumed. Neither component mutates the other's private state.

## Repository identity

The canonical source repository is `Lokee86/warlock-toolchain` (formerly `Lokee86/lexicon-arcana`). The active release surface is Lexicon + Arcana inside the root Rust Cargo workspace, which also serves as the monorepo home for upcoming Rust workspace ports of Pitlord and Archivist. Historical Grimoire ADRs, selected docs, evaluation fixtures, and benchmark artifacts are retained deliberately rather than deleted indiscriminately.

Historical Grimoire benchmark results remain intentionally preserved.

## Development

Run the full Rust workspace test suite from the repository root:

```text
cargo test --workspace --all-targets --locked
```

Individual component manifests remain directly targetable within the workspace (`--manifest-path lexicon/Cargo.toml`, `lexicon-cli/Cargo.toml`, `arcana/Cargo.toml`).

The root workflow builds, tests, installs, and packages the active toolchain components (`python scripts/workflow.py test`). The retired Grimoire runtime is absent from the active source tree and is not a build, test, install, or release dependency.

## Architecture

- [ADR 0006 — Retire Grimoire and lead with Lexicon + Arcana](docs/decisions/0006-retire-grimoire-lead-with-lexicon-arcana.md)
- [Component architecture](docs/architecture/components.md)
- [Lexicon–Arcana analysis stack](docs/architecture/analysis-stack.md)
- [System overview](docs/architecture/system-overview.md)
- [Documentation index](docs/INDEX.md) — current L+A architecture/reference guidance and clearly marked historical Grimoire evidence
- [Lexicon reference](docs/reference/lexicon.md) — transitional shared reference; component docs are authoritative
- [Arcana reference](docs/reference/arcana.md) — transitional shared reference; component docs are authoritative
- [Architecture decisions](docs/decisions/INDEX.md)

## License

The source code and documentation are licensed under the [Apache License, Version 2.0](LICENSE.md). See [LICENSING.md](LICENSING.md) and [CONTRIBUTING.md](CONTRIBUTING.md).