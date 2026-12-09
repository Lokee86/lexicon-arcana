# Lexicon current status

Parent index: [Lexicon Documentation](README.md)

## Purpose

This document records Lexicon's current implemented capabilities, adapter coverage, incremental and parallel behavior, validation evidence, explicit limits, and documentation status.

## Overview

Status claims distinguish implemented behavior, measured evidence, and explicit non-claims. Future possibilities remain outside this document until implementation exists.

Status date: September 27, 2026.

This document describes the implementation in the current source tree. Dated validation reports record evidence from specific runs and should not be treated as permanent performance guarantees.

## Runtime recommendation

As of `0.2.0`, the native Rust `lexicon` library and `lexicon-cli` host are the sole Lexicon runtime. The legacy Go engine (`cmd/`, `internal/`, `go.mod`) and legacy Go adapters (`c-family`, `gdscript`, `generic`, `java`, `kotlin`, `lotusscript`) are retired; only the private Go semantic helper (`adapters/go-semantic/`) remains in Go for Go-language analysis. All other core languages—including C/C++, GDScript, Generic, Java (pure Rust, zero JDK), Kotlin, LotusScript, Python, Ruby, and Rust—run natively in Rust.

## Rust migration foundation

Implemented on the active Rust-migration branch:

- pinned application migration fixture registry under `evaluation/rust_migration/`, plus the frozen Go-language semantic oracle under `testdata/go_oracle/`;
- private Go semantic-observation protocol v2 with strict request/response validation, repository-relative owner paths/spans, helper-local semantic keys, and no facts-v1/persistence coupling; Rust owns canonical Lexicon identity and semantic policy;
- native Rust `GoAdapter` registered in `AdapterHost`, with helper-version-aware fingerprinting and the shared bounded, semantic-free `FrontendRunner`;
- Rust-owned Go repository discovery, permanent exclusions, deterministic `.go`/`go.mod` inventory, nearest-`go.mod` module ownership, root/multi-module repository identity, and direct repository/directory/file fact emission;
- extracted `adapters/go-semantic/` private semantic helper for package/import/type/function/method/test/interface-method/closure declarations plus typed relationships, calls, SSA/VTA reconciliation, captures, and dataflow; Rust owns repository discovery, canonical identities, fact materialization, validation, storage, and scan orchestration;
- Rust-owned Go identity authority in `src/adapters/go/identities.rs`, covering the legacy canonical identity vocabulary, semantic-prefix → Lexicon-kind mapping, `_test` namespace normalization, absolute-path rejection, and exact node-SHA parity for every permanent migration fixture;
- extracted Go typed semantic index in `adapters/go-semantic/` using `go/packages` and `go/types`, with test-enabled `LoadAllSyntax | NeedModule`, deterministic package flattening, generic origins, alias unwrapping, completed interfaces, value/pointer method sets, Rust-inventory ownership filtering, and structured package diagnostics;
- Go type relationships now cross the semantic-helper boundary as canonical identities and are materialized by Rust with exact legacy `extends`/`implements`/`overrides` semantics, endpoint validation, self-edge rejection, and seven-fixture parity;
- Go typed direct calls now cross the helper boundary as caller/target identities plus normalized callsite spans, explicit call classification, and unresolved reasons; Rust materializes exact legacy-compatible direct `calls`/`converts-to`/unresolved facts plus external, standard-library, builtin, and type contracts. The frozen `basic_calls` call slice is exact;
- Go SSA/VTA higher-order reconciliation now runs inside `adapters/go-semantic/` using the existing `ssautil.AllPackages(..., ssa.InstantiateGenerics)` + VTA algorithm, preserving function-variable/callback/returned-function/method-value flow, interface invoke resolution, closure call targets, synthetic SSA targets, and the legacy concrete-target merge rule. Active typed fixtures have exact call-target parity;
- Go closure capture semantics now use SSA free-variable evidence in the helper while Rust owns final capture/variable identities and `references` facts. Nested structural ownership, positioned variable captures, positionless synthetic capture identities, capture spans, and frozen-oracle capture relationships are covered explicitly;
- Rust `lexicon` library crate foundation;
- facts-v1 typed records, canonical JSONL parsing/emission, validation, ordering, path/span checks, incremental ownership checks, stable node IDs, and content IDs;
- byte-identical Rust round-trip of the reference facts-v1 fixture;
- binary v2 Rust writer parity against the Go golden bytes;
- binary v2, binary v1, and legacy JSON object reads;
- object and snapshot hash-domain parity, including Go `nil` versus empty snapshot slice encoding;
- node-only binary reads that skip edge/unresolved materialization while still validating object framing;
- Rust content-addressed object/snapshot placement, immutable writes, atomic `CURRENT`/`PENDING` replacement, single-writer `LOCK`, pending-publication parsing/clearing, and interrupted-publication recovery decisions;
- typed Rust full/shared/incremental language materialization from explicit source bytes, deterministic owner grouping, unchanged-object/shared-fact reuse, sorted manifest language mutation, dependency/context closure, direct-change fallback checks, and new-topology fallback checks;
- Rust language registry and scan planning for enabled-language pruning, source/snapshot drift, adapter-fingerprint drift, structural/full fallback, scoped incremental selection, deterministic result assembly, and publication transaction handoff;
- Rust configuration and repository state for analysis identity, enabled-language normalization, adapter-root discovery, permanent exclusions and `.lexiconignore`, state-directory preparation, source mirroring, normalized Git source changes, and the one-commit private-state lifecycle;
- versioned Rust `LanguageAdapter` contract with typed requests and typed `Analysis` return values, contract/schema validation and canonical record ordering at the host boundary, deterministic adapter fingerprints, partitioning parameters, and native registration; the Rust scan path has no subprocess adapter fallback or adapter JSONL handoff;
- Rust scoped-analysis construction, execution-resource planning, weighted concurrent plan execution, full-fallback behavior, deterministic materialization/merge, and base repository scan orchestration through private-state and snapshot publication.
- Rust Interstack synthesis and drift refresh, including HTTP, message, configuration, process/CLI, protocol, and filesystem-state boundary relationships.
- committed legacy JSONL library migration into immutable snapshot objects, with permissive historical parsing isolated from current fact validation.
- a public Rust `Lexicon` handle for open/initialize, explicit language selection, host injection, repository/state access, and bounded scans; initialization preserves the Go full-analysis lifecycle.
- deterministic Rust snapshot export back to facts-v1 JSONL, with full object verification and atomic destination replacement.
- retention- and consumer-pin-aware Rust garbage collection with deterministic planning, dry-run execution, validation, and `CURRENT` race protection.
- structured Rust status reporting for snapshot, language selection, and registered consumer state.
- structured Rust doctor diagnostics covering configuration, private state, snapshot/object integrity, adapter-directory availability, and consumer definition/command validation without executing consumers.
- Rust ownership of the consumer definition schema, Go-compatible timeout decoding, registry mutations, ordered execution, timeout/process environment handling, deterministic success-state pins, and post-scan notification hooks.
- a reusable Rust watch surface with native recursive notifications, repository ignore-policy filtering/reload, debounce batching, reconciliation, structured notices, and cancellation.
- a separate Rust `lexicon-cli` crate providing the replacement `lexicon` executable over the library, including the existing operational Go command surface, repository discovery, option parsing, signal handling, and formatting.
- bounded Rust snapshot lookup for deterministic node discovery, exact node resolution, direct references, and direct call evidence; `find`/`show` use node-only object decoding while `refs`/`calls` preserve resolved and unresolved relationship semantics.

The broader Lexicon migration still uses the pinned Go application as historical/parity reference where untranslated behavior remains, and the operator-runtime recommendation above is unchanged. The Go-language adapter migration itself is complete: native Rust `GoAdapter` owns Go analysis; the retired standalone Go facts adapter is removed; immutable compatibility fixtures/goldens live under `testdata/go_oracle/`; and the private `lexicon-go-semantic[.exe]` helper is packaged, version-verified, installed, and discovered from the normal adapter-root layout. Typed Go semantics still require an installed `go` executable because the helper uses `go/packages`; absence fails closed with an actionable runtime diagnostic. See [GO_ADAPTER.md](GO_ADAPTER.md) and [RUST_MIGRATION.md](RUST_MIGRATION.md).

## Application

Implemented:

- repository initialization and upward root discovery through `.lexicon/config.json`;
- configurable adapter discovery through `--adapters`, `LEXICON_ADAPTERS`, packaged adjacency, repository-local adapters, or the current working directory;
- detected and explicitly enabled language selection;
- complete scans and dependency-aware scoped scans;
- private source mirroring and Git-backed change detection;
- non-Git correctness through source content identities and snapshot comparison;
- immutable per-file and shared-language fact objects;
- deterministic binary v2 object encoding with binary v1 and legacy JSON-object reads;
- atomic snapshot manifests and `CURRENT` publication;
- durable `PENDING` recovery and single-writer locking;
- deterministic JSONL export;
- retention-aware object garbage collection with consumer pins;
- status and doctor diagnostics;
- deterministic post-publication consumers;
- optional debounced watch mode with periodic full reconciliation;
- concurrent language analysis under a weighted CPU budget.

The primary execution model remains one-shot CLI operations. Watch mode invokes the same bounded scan transaction and is not required by snapshot consumers.

## Adapter status

| Adapter | Version | Implemented semantic scope | Principal limits |
| --- | ---: | --- | --- |
| C / C++ | 0.5.0 | Shared C-family view, includer-aware parsing, include-closure translation units, bounded nested macro expansion with argument substitution and provenance, function-pointer flow, explainable call resolution, direct argument-to-parameter flow, arity and qualification pruning, direct receiver-type evidence, definite/possible calls, reads/writes | No full compiler/preprocessor replay, token pasting, stringification, variadic macro substitution, configuration-accurate branch evaluation, template instantiation, full overload ranking, ADL, virtual dispatch proof, generated headers, Objective-C, or CUDA semantics |
| Go | 0.1.0 | Multi-module discovery, packages, types, calls, closures, interfaces, implementations, overrides, dataflow, dependencies, SSA/VTA possible dispatch | Reflection, plugins, cgo/assembly, generated runtime behavior, and exact call-site graph retention |
| C# | 0.2.0 | Roslyn declarations and semantic relationships, optional restored MSBuild project graphs, project/package references, calls and candidate calls, inheritance, implementations, overrides, reads, writes, and deterministic full or scoped output | Project mode requires compatible restore assets; source generators, runtime reflection, application behavior, and exhaustive conditional configurations are not modeled |
| Java | 0.5.0 | Pure-Rust lexer, parser, and semantic resolver (zero JDK required) with parallel lexing, packages/imports/static imports, transitive inheritance and overrides, JLS overload narrowing, `var` and field receiver inference, method references, type references, local-shadow suppression, conservative dataflow, incremental scans, and Maven/Gradle dependency evidence | External classpath/module-path symbols, annotation processing, generated-code expansion, complete build evaluation, reflection, and runtime dispatch remain unresolved |
| Kotlin | 0.4.0 | Deterministic source discovery, packages/imports, classes, interfaces, objects, companions, enums, members, properties, repository-local supertypes, extension calls, possible calls, overrides, dataflow, and literal Gradle/Maven dependency evidence | No Kotlin compiler or Gradle model, full inferred/safe/chained extension binding, source-set/plugin/generated-code semantics, delegated-property execution, reflection, or runtime dispatch |
| GDScript | 0.3.0 | Godot project scoping, classes, inheritance, autoloads, callbacks, bounded type flow, calls, possible calls, dataflow, dependencies | Scene-tree-only type evidence, engine internals, runtime script replacement, computed dispatch and resource paths |
| LotusScript | 0.3.0 | `.ls`/`.lss` discovery, Domino ODP `.lsa`/`.lsdb` extraction, script-library modules, transitive `Use` scope, visibility, classes and `Type` members, inheritance, definite typed calls, colon and `With` syntax, conservative reads/writes, and explicit unresolved targets | No generic `.txt`/`.bas`/`.vb` content detection, non-ASCII LMBCS raw-payload decoding, assignment-only type inference, implicit-variable modeling, alias/interprocedural flow, Domino design graph, complete runtime dispatch, or incremental narrowing |
| Python | 0.3.0 | Imports, lexical scopes, inheritance, protocols, callbacks, callable flow, C3 lookup, dataflow, dependencies | Monkey patching, metaclasses, dynamic imports/reflection, framework injection without ordinary value-flow evidence |
| Ruby | 0.3.0 | Reopened owners, inheritance, mixins, blocks, callbacks, bounded Rails-aware flow, dataflow, dependencies | Open runtime mutation, `send`/`eval`, refinements, dynamic constants, framework-generated behavior without declarations |
| Rust | 0.6.1 | Tree-sitter with partitioned file parsing and deterministic merge, Cargo workspace and path-dependency import resolution, modules, traits, implementations, UFCS, callbacks, dataflow, dependencies, error and outcome facts | Procedural macro expansion, build-script-generated behavior, unsafe aliasing, and unconstrained runtime registration |
| JavaScript / TypeScript / Svelte | 0.4.0 | Compiler-backed imports, inheritance, interfaces, calls, callbacks, CommonJS, JSDoc, Svelte script blocks, dataflow, dependencies | Svelte template semantics, Astro, prototype/runtime mutation, computed exports and properties, untyped external behavior |
| Generic fallback | 0.1.0 | Curated source extensions, file/module facts, high-confidence type and function declarations, static import evidence | No resolved calls, inheritance, dataflow, dispatch, or language-specific project semantics |

All adapters emit the same facts-v1 contract and preserve definite, possible, and unresolved relationships as distinct evidence.

## Incremental analysis

Implemented safe narrowing includes:

- reverse dependency closure from the previous snapshot;
- conservative inclusion of owners with unresolved relationships;
- forward dependency context in temporary scoped repositories;
- package expansion for Go and crate expansion for Rust;
- replacement of changed-file-owned objects only;
- unchanged object reuse;
- preservation of complete shared synthetic facts during partial scoped analysis;
- complete-language retry on unsafe topology, wrong stream mode, or scoped failure.

Current full-analysis triggers include additions, deletions, renames, copies, language configuration changes, adapter fingerprint changes, invalid prior state, and direct edits whose previous cross-file or unresolved relationships make partial replacement unsafe.

These fallbacks protect correctness. They are optimization limits, not contract failures.

## Parallel analysis

Implemented application-level behavior:

- independent language plans start concurrently;
- each plan reserves a weighted share of the process-wide CPU budget;
- results merge into the manifest in deterministic language-plan order.

Implemented partitioned-execution behavior currently includes the Go adapter:

- repository-size-dependent logical shards;
- bounded active workers;
- weighted work partitioning by semantic file size;
- shard-local nodes, edges, callsites, semantic identities, and unresolved state;
- deterministic fan-in merge;
- final repository-wide SSA/VTA pass;
Python now consumes the generic partitioned-execution contract with bounded process workers, deterministic file-local extraction, logical shard reduction, and repository-wide semantic resolution after merge. Go retains its language-specific typed SSA/VTA reconciliation. Deterministic output is required across worker counts, logical shard counts, and merge configurations. Python's merged semantic state uses compact retained AST fragments and compact durable fact records so full source and file AST state is not kept through repository-wide resolution or emission.

## Go multi-module repositories

Implemented:

- discovery of every `go.mod` beneath the repository root;
- nearest-module ownership for each source file;
- independent package loading and semantic analysis per module;
- deterministic merge into one repository fact stream;
- module-qualified package and symbol identities;
- repository-directory identity when no root-level module exists.

This removes the previous assumption that a scanned repository contains exactly one root `go.mod`.

## Validation evidence

Current acceptance mechanisms include:

- application and adapter fixture suites;
- root and Go-adapter race suites for concurrent code;
- facts-v1 validation;
- semantic relation reports;
- byte-for-byte repeat-run comparison;
- positive and expected-negative relation gates;
- real-repository corpus cases across C, C#, GDScript, Java, Kotlin, Python, Ruby, Rust, TypeScript, JavaScript, and Svelte;
- C# smoke, incremental, determinism, and restored MSBuild project-graph checks;
- Java compiler-backed fixture coverage plus HikariCP and Apache Maven repository scans;
- Kotlin fixture, dependency, extension-call, runtime-semantics, and determinism checks;
- pinned Git, Codebase Memory, LevelDB, fmt, Catch2, and nlohmann/json judgments for the C/C++ shared adapter;
- call-site, possible-target-fanout, resolution-provenance, macro-expansion-depth, and direct argument-flow reporting for C-family corpus outputs;
- fixture and application smoke coverage for the C/C++ shared adapter;
- completed native Go Phase 16 real-repository calibration: exact legacy/native parity on pinned Demon Docs and Space Rocks plus Lexicon self-host, repeated deterministic native output on the pinned repositories, and successful Arcana ingestion/query acceptance;
- completed Go Phase 19 hard cut: live standalone adapter removed, permanent native parity against immutable frozen canonical facts, helper protocol coverage retained with the production helper, and no Go facts-runtime fallback.

See:

- [Semantic acceptance gates](SEMANTIC_ACCEPTANCE.md)
- [Cross-adapter corpus validation](SEMANTIC_CORPUS_VALIDATION.md)
- [Go adapter validation](GO_ADAPTER_VALIDATION.md)
- [Evaluation harness](../evaluation/README.md)

## Explicit non-claims

Lexicon does not currently claim:

- perfect semantic precision or recall;
- complete runtime dispatch recovery for dynamic languages;
- runtime instrumentation;
- graph-query, reachability, impact-analysis, or ranking APIs;
- a complete dependency implementation graph for external packages whose source is not scanned;
- Svelte template, Astro template, procedural-macro expansion, Godot scene-tree inference, or framework-generated code semantics;
- that dated corpus counts or elapsed times remain unchanged after implementation updates.

High unresolved counts are expected where the language or framework permits runtime behavior that static evidence cannot prove. An unresolved record is preserved information, not automatically a defect.

## Documentation status

The root README is the entry point. `docs/README.md`, `adapters/README.md`, `spec/README.md`, `evaluation/README.md`, and `tools/README.md` index their owning documentation surfaces. Current behavior, normative contracts, adapter-specific semantics, and dated validation evidence are intentionally separated.

## Related docs

- [Application and operations](APPLICATION.md)
- [Lexicon architecture](ARCHITECTURE.md)
- [Semantic acceptance gates](SEMANTIC_ACCEPTANCE.md)
- [Semantic corpus validation](SEMANTIC_CORPUS_VALIDATION.md)

## Notes

Update this document in the same change whenever a capability, adapter, limit, or validation status materially changes.
