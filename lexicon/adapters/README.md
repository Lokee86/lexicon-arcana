# Lexicon language adapters

Lexicon owns its native Rust language adapters under `lexicon/src/adapters/`. This `lexicon/adapters/` directory contains the remaining active external runtimes (`go-semantic` for Go, `typescript` for JavaScript/TypeScript/Svelte, `csharp` for C#) and retained non-Go parity/fixture suites (`python`, `ruby`, `rust`). Legacy Go adapters (`c-family`, `gdscript`, `generic`, `java`, `kotlin`, `lotusscript`) and the legacy Go Lexicon engine (`cmd/`, `internal/`, `go.mod`) were retired in `0.2.0`.

Both boundaries implement the same language semantics and facts-v1 meaning; they differ in execution mechanics.

## Purpose

Adapters translate language syntax and static semantic evidence into normalized repository facts:

- source structure and declarations;
- imports and dependencies;
- containment and definition ownership;
- inheritance, implementation, trait, mixin, and override relationships;
- definite calls and conservative possible calls;
- reads and writes where local dataflow is sound;
- explicit unresolved evidence for unsupported, ambiguous, dynamic, external, or built-in targets.

## Does not own

Adapters do not own:

- Lexicon repository initialization or CLI behavior;
- incremental plan selection or scoped-repository construction;
- snapshot manifests, object storage, publication, recovery, or garbage collection;
- Arcana graph storage or query policy;
- Grimoire ranking or context-package construction;
- consumer-specific interpretation of facts.

Those boundaries keep one language implementation reusable by every Warlock consumer.

## Direct folders

| Folder | Language surface | Implementation | Primary semantic frontend |
| --- | --- | --- | --- |
| [go-semantic/](go-semantic/) | Go private semantic helper | Go | Rust-supplied inventory + `go/parser`, `go/types`, packages, SSA, and VTA |
| [csharp/](csharp/README.md) | C# | C# | Roslyn compiler APIs with optional MSBuild project loading |
| [python/](python/README.md) | Python parity oracle | Python | Standard-library `ast` |
| [ruby/](ruby/README.md) | Ruby parity oracle | Ruby | Standard-library `Ripper` |
| [rust/](rust/README.md) | Rust parity fixtures | Rust | `syn` and Cargo metadata |
| [typescript/](typescript/README.md) | JavaScript, TypeScript, and Svelte script blocks | TypeScript | TypeScript compiler API and Svelte script extraction |

## Shared execution contract

Every adapter must:

- accept a repository root and output destination;
- support `-` or the documented equivalent for stdout when practical;
- emit exactly one facts-v1 header followed by canonical nodes, edges, and unresolved records;
- use normalized repository-relative forward-slash paths;
- exclude Git/worktree metadata, Warlock state directories, dependencies, build outputs, and language caches;
- use stable SHA-256 identities without absolute checkout paths;
- preserve definite versus possible relationship semantics;
- retain source ownership for records that may be incrementally replaced;
- produce byte-identical output for identical input and configuration;
- avoid executing analyzed application code or manifests;
- emit a full stream when file ownership cannot be determined safely.

Incremental-capable adapters additionally accept changed and removed file scopes defined by [facts-v1](../spec/facts-v1.md). Shared synthetic records may replace the complete shared set only when the stream declares `shared_complete: true`.

## Relationship policy

A `calls` edge means one definite statically identified callable contract. Multiple defensible concrete runtime targets use `possible-calls`. Interface, trait, protocol, and mixin declarations remain contracts unless the language provides separate runtime evidence.

Adapters must not select an arbitrary same-named declaration to avoid an unresolved record. Unsupported or ambiguous evidence remains explicit.

`imports` records source-level import evidence. `depends-on` records package, module, plugin, resource, or manifest dependency evidence. One does not replace the other.

## Parallelism

The application may execute independent adapters concurrently. An adapter must therefore keep all mutable execution state process-local and must not write shared repository files outside its requested output.

The native Go adapter also accepts worker, logical-shard, and merge-fan-in parameters. Its shard-local semantic work must merge deterministically and produce the same facts for every valid execution plan; frozen compatibility fixtures and canonical outputs live under `../testdata/go_oracle/`.

Other adapters may add safe process or project partitioning later, but partition boundaries must preserve language semantics and deterministic ownership. Arbitrary file sharding is not acceptable when it changes the available type, import, or dispatch context.

## Adding an adapter

Start with the dedicated [adapter authoring guide](../docs/ADAPTER_AUTHORING.md).

New first-party adapters target the native Rust `LanguageAdapter` contract under `../src/adapters/<language>/`. If the adapter must also run in the currently recommended optimized Go Lexicon, add the separate executable compatibility boundary described in [Go adapter compatibility](../docs/ADAPTER_GO_COMPATIBILITY.md).

Every new adapter still requires explicit identities, exclusions, semantic fixtures, unresolved-evidence behavior, deterministic output, full-analysis support before incremental narrowing, an adapter README, acceptance evidence, and status/index updates.

## Placement rules

Native Rust parser, resolver, model, emitter, fixtures, and tests belong under `src/adapters/<language>/`.

Legacy executable/parity-oracle code retained for historical Go-runtime compatibility or oracle coverage belongs under `adapters/<language>/`; retired runtime paths must not be wired back into the native Rust host.

Cross-language record meaning belongs in `spec/`. Shared scan/storage orchestration belongs outside adapters. Do not create a cross-runtime helper dependency merely to share implementation convenience; share behavior through versioned contracts and acceptance fixtures.

## Code map

| Adapter boundary | Primary implementation | Related tests |
| --- | --- | --- |
| Supported language registry | `src/languages/` | `tests/adapter_registry.rs` |
| Adapter discovery, fingerprints, and execution | `src/adapters/host.rs`, `src/adapters/mod.rs` | `tests/adapter_host.rs` |
| Shared facts contract | `spec/facts-v1.md` | `tests/facts_contract.rs`, `tests/storage_binary.rs` |
| C/C++ | `src/adapters/c_family/` | `tests/c_family_adapter.rs` |
| Go | `src/adapters/go/` + `adapters/go-semantic/` | helper Go tests plus native Rust Go-adapter tests |
| GDScript | `src/adapters/gdscript/` | `tests/gdscript_adapter.rs` |
| C# | `adapters/csharp/` | `adapters/csharp/tests/` |
| Java | `src/adapters/java/` | `tests/java_adapter.rs` (`testdata/java/`) |
| Kotlin | `src/adapters/kotlin/` | `tests/kotlin_adapter.rs` (`testdata/kotlin/`) |
| Generic fallback | `src/adapters/generic/` | `tests/generic_adapter.rs` |
| LotusScript | `src/adapters/lotusscript/` | `tests/lotusscript_adapter.rs` |
| Python | `src/adapters/python/` (oracle: `adapters/python/`) | `tests/python_adapter.rs` |
| Ruby | `src/adapters/ruby/` (oracle: `adapters/ruby/`) | `tests/ruby_adapter.rs` |
| Rust | `src/adapters/rust/` (fixtures: `adapters/rust/tests/fixtures/`) | `tests/rust_adapter.rs` |
| JavaScript/TypeScript/Svelte | `adapters/typescript/src/` | `adapters/typescript/tests/` |

Adapters own language discovery and semantics only. Snapshot publication, cross-language interstack resolution, and graph storage belong elsewhere.
