# Lexicon

> **Canonical source:** Lexicon lives under `lexicon/` in the shared `Lokee86/lexicon-arcana` repository. Lexicon remains an independently buildable application, adapter platform, snapshot producer, and reusable language-analysis engine.

Lexicon is the lead semantic-analysis product in the Lexicon + Arcana stack and a deterministic analysis provider for Warlock and other consumers. It turns source repositories into deterministic, versioned facts about files, symbols, calls, dataflow, inheritance, dependencies, and unresolved relationships.

Lexicon is primarily a one-shot CLI application. It can also run an optional filesystem watch mode through `lexicon demon`, but consumers do not depend on a resident Lexicon process.

## Current state

Lexicon currently provides:

- deterministic adapters for C, C++, Go, GDScript, LotusScript, Python, Ruby, Rust, JavaScript, TypeScript, and Svelte script blocks;
- conservative generic fallback coverage for curated source-code extensions without a dedicated adapter;
- a normalized facts-v1 JSONL adapter boundary;
- immutable content-addressed binary fact objects;
- atomic repository snapshots and crash-safe publication;
- source repositories need not use Git; Lexicon maintains its own private change-detection mirror and content identities;
- dependency-aware scoped analysis with complete-language fallback;
- concurrent language analysis under one process-wide CPU budget;
- adaptive parallel semantic resolution inside the Go adapter;
- repository-wide interstack tracing for HTTP boundaries, packet channels, and shared configuration keys;
- deterministic post-publication consumer hooks for tools such as Arcana;
- repeatable fixture and real-repository validation.

The adapters are functional semantic analyzers, not merely syntax inventories. Precision varies by language and dynamic behavior; unsupported relationships remain unresolved instead of being guessed. See [Current status and limits](docs/STATUS.md).

## Supported adapters

| Language surface | Implementation | Semantic frontend | Scope |
| --- | --- | --- | --- |
| C / C++ | Native Rust | Official Tree-sitter C and C++ grammars | Mixed repositories, headers, declarations, includes, inheritance, calls, and conservative dataflow |
| Go | Native Rust + Go helper | Rust discovery/policy + `adapters/go-semantic/` (`go/parser`, `go/types`, packages, SSA, VTA) | Multi-module repositories, typed calls, interfaces, dataflow, dependencies |
| GDScript | Native Rust | Dedicated parser and bounded type-flow model | Godot projects, inheritance, callbacks, autoloads, local dispatch |
| Java | Native Rust | Dedicated pure-Rust lexer, parser, and semantic resolver | Packages, imports, inheritance/overrides, JLS overload resolution, `var`/field/static-import calls, zero JDK required |
| Kotlin | Native Rust | Dedicated structural and bounded semantic resolver | Packages, imports, inheritance/extensions, Gradle/Maven dependencies, runtime calls |
| LotusScript | Native Rust | Dedicated parser, ODP/DXL extractor, and import-scoped script-library resolver | Classes and `Type` members, visibility, inheritance, typed calls, conservative reads/writes, ODP agents, and unresolved runtime targets |
| Python | Native Rust | RustPython AST parser and semantic resolver | Imports, inheritance, protocols, higher-order flow, dataflow |
| Ruby | Native Rust | Tree-sitter Ruby parser and semantic resolver | Reopened types, mixins, blocks, Rails-aware bounded flow |
| Rust | Native Rust | Tree-sitter Rust and Cargo metadata | Workspaces, traits, implementations, callbacks, dependencies |
| JavaScript / TypeScript / Svelte | External TypeScript | TypeScript compiler API and offset-preserving Svelte frontend | Typed and untyped JS/TS, JSX, CommonJS, Svelte script blocks |
| C# | External C# | Roslyn compiler APIs with optional MSBuild project loading | Solutions, projects, types, overrides, calls, dataflow |
| Other curated source extensions | Native Rust | Conservative generic fallback | File/module facts, high-confidence declarations, static import evidence |

Adapter-specific behavior and limits are indexed in [adapters/README.md](adapters/README.md).

## Quick start

As of `0.2.0`, the native Rust `lexicon` library and `lexicon-cli` host are the sole Lexicon implementation (the legacy Go engine and Go language adapters were retired). Build from the repository root:

```text
cargo build --release --locked --manifest-path lexicon-cli/Cargo.toml
```

Or build the full Lexicon + Arcana layout:

```text
python scripts/workflow.py build --version 0.2.0 --component lexicon
```

Initialize and verify a source repository:

```text
bin/lexicon init --repo /path/to/repository --adapters ./lexicon/adapters
bin/lexicon status --repo /path/to/repository
bin/lexicon doctor --repo /path/to/repository
```

Subsequent scans reuse unchanged immutable objects and narrow analysis when the previous snapshot makes that safe:

```text
bin/lexicon scan --repo /path/to/repository
bin/lexicon export --repo /path/to/repository --output /path/to/export
```

For the practical day-to-day workflow, generated-state guidance, Arcana registration, and troubleshooting, see the [operator how-to](docs/HOWTO.md). Rust build/test instructions remain in [Rust migration](docs/RUST_MIGRATION.md) and [Development](docs/DEVELOPMENT.md).

## Commands

| Command | Responsibility |
| --- | --- |
| `init` | Create `.lexicon/`, detect enabled languages, perform the first scan, and publish the initial snapshot |
| `scan` | Reconcile current source content and publish a new snapshot when analysis changes |
| `demon` | Watch the repository and invoke the same scan transaction after debounced changes |
| `rebuild` | Force complete analysis for all or selected enabled languages |
| `languages` | Inspect or change the enabled language set |
| `status` | Report repository, snapshot, language, and consumer state |
| `doctor` | Validate configuration, storage, adapters, runtimes, and consumers |
| `export` | Reconstruct verified deterministic JSONL libraries from an immutable snapshot |
| `gc` | Remove unreachable snapshots and fact objects while respecting retention and consumer pins |
| `consumer` | List, register, remove, or invoke deterministic post-publication consumers |
| `version` | Print the application version |

Lexicon also exposes `find`, `show`, `refs`, and `calls` for direct bounded semantic lookup against published snapshots (with automatic pre-query freshness refresh). Use Arcana for multi-hop graph traversal, reachability, impact, and architecture-community queries.

The complete flag reference and state layout are in [docs/APPLICATION.md](docs/APPLICATION.md).

## Architecture

Lexicon has five explicit ownership layers:

1. **Adapters** discover language-specific facts and emit facts-v1 JSONL.
2. **Scan orchestration** selects complete or scoped analysis, schedules adapters, and validates their output.
3. **Interstack resolution** derives conservative cross-language contract nodes and edges from the candidate language facts.
4. **Object storage** partitions facts by source owner, writes immutable binary objects, and publishes atomic manifests.
5. **Consumers** resolve `CURRENT` and read only immutable snapshot data.

JSONL is the stable adapter, export, and diagnostic boundary. Normal application scans parse each adapter stream once, then store compact binary fact objects without maintaining complete materialized JSONL libraries.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for ownership, transaction, incremental, concurrency, and recovery details.

## Contracts

The versioned public contracts are:

- [facts-v1](spec/facts-v1.md): adapter records, stable IDs, ownership, sorting, and incremental semantics;
- [objects-v1](spec/objects-v1.md): deterministic binary fact-object encoding;
- [snapshots-v1](spec/snapshots-v1.md): immutable manifests and atomic publication;
- [runtime-evidence-v1](spec/runtime-evidence-v1.md): optional run-specific observations that never rewrite static facts.

Contract governance and compatibility rules are in [spec/README.md](spec/README.md).

## Concurrency and determinism

Independent language adapters may execute concurrently under a weighted process-wide CPU budget. Adapters advertising partitioned execution may additionally inventory source, partition safe local work into logical shards, and merge shard-local facts through a deterministic reduction tree before repository-wide resolution.

Logical shard count is separate from active worker count. Large repositories may have many logical partitions without launching an equivalent number of processes or goroutines. `LEXICON_MAX_WORKERS` can lower the worker ceiling for a machine or CI environment. Output must remain byte-identical across worker counts and merge shapes.

## Boundaries

Lexicon owns language extraction, normalized fact identities, source ownership, immutable analysis objects, and snapshot publication.

Lexicon does not own:

- graph query algorithms or packed graph traversal; Arcana owns those concerns;
- repository discovery policy, source/document ranking, investigation sessions, or a replacement Grimoire wrapper; those retired concerns have no Lexicon owner;
- agent/task/context orchestration; Warlock or another consumer owns that higher-level workflow;
- documentation policy or repository documentation repair; Demon Docs owns those concerns;
- runtime instrumentation providers; the runtime-evidence contract only defines their exchange boundary;
- general repository version control; the private Git mirror is an internal change detector, not a user-facing history.

## Documentation

- [Operator how-to](docs/HOWTO.md)
- [Documentation index and rules](docs/README.md)
- [Application and operations](docs/APPLICATION.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Maintainer map](docs/MAINTAINER_MAP.md): routes common changes to canonical documents and implementation boundaries.
- [Development and verification](docs/DEVELOPMENT.md)
- [Current status and limits](docs/STATUS.md)
- [Semantic acceptance gates](docs/SEMANTIC_ACCEPTANCE.md)
- [Cross-adapter corpus validation](docs/SEMANTIC_CORPUS_VALIDATION.md)
- [Release packaging](docs/RELEASE_PACKAGING.md)
- [Evaluation harness](evaluation/README.md)

## Development

Run the complete application and adapter test matrix:

```text
python evaluation/run_tests.py
```

Run the real-repository semantic corpus:

```text
python evaluation/bootstrap_corpus.py
python evaluation/run_validation.py --jobs 3
```

Detailed prerequisites, focused commands, race checks, validation rules, and documentation requirements are in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) and [CONTRIBUTING.md](CONTRIBUTING.md).

## Lexicon + Arcana and the Warlock toolchain

Lexicon is independently usable and shares the `lexicon-arcana` repository with Arcana. Arcana consumes Lexicon snapshots to build queryable graphs; Warlock, Pitlord, and other consumers may use the same deterministic facts without owning language parsers. Grimoire is retired and is not an active runtime dependency or command-routing layer. Repository co-location does not make Lexicon depend on Arcana or any higher-level consumer.

## License

Lexicon is available under the [PolyForm Shield License 1.0.0](LICENSE). Competing products and services require a separate commercial license. See the repository root [LICENSING.md](../LICENSING.md).
