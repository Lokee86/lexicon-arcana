# Authoritative Frontend Re-port

Parent index: [Planning](INDEX.md)

## Purpose

Replace Lexicon-owned or non-authoritative programming-language parsing and compiler-semantic reconstruction with each language's authoritative frontend, while preserving Lexicon's normalized fact model, canonical identities, deterministic publication, and graph-oriented semantic analysis.

The primary objective is **semantic authority**: Lexicon should not maintain another implementation of a language grammar or compiler semantics when the language implementation already provides them.

The secondary objective is **performance**: leverage the mature frontend's optimized parser, binder, type system, project model, caches, incremental machinery, and concurrency instead of reproducing those costs in Lexicon.

## Overview

This plan separates current frontend inventory, cancelled C/C++ work, and independently gated future migrations.

## Status

The mandatory Clang cutover is cancelled as of 2026-10-03. Other frontend proposals remain separately gated; the C/C++ exception takes precedence over universal frontend-removal language in this plan.

## Frontend inventory at cancellation

Compared with optimized Go reference `758af9daf6e71fc0a7ebb837875efe366f6403fd`:

| Language | Go-era frontend | Current Rust-host path |
| --- | --- | --- |
| C/C++ | Tree-sitter | Tree-sitter; Clang cutover cancelled |
| Python | CPython standard-library `ast` | RustPython parser |
| Ruby | Ruby standard-library `Ripper` | Tree-sitter Ruby |
| Rust | `syn` and Cargo metadata | Tree-sitter and Cargo metadata |
| Go | Go parser/types/packages/SSA/VTA | Go semantic helper with Rust normalization |
| TypeScript/JavaScript/Svelte | TypeScript Compiler API | Same compiler frontend through Node bridge |
| C# | Roslyn/MSBuild | Adapter retained in repository, not registered in Rust host |
| Java | Custom source model plus javac attribution | Adapter retained in repository, not registered in Rust host |
| Kotlin | Bespoke lexer/parser | Bespoke Rust lexer/parser |
| GDScript | Bespoke lexer/parser | Bespoke Rust lexer/parser |

Tree-sitter covers C/C++, Ruby, and Rust. Python and Ruby native syntax frontends were replaced during the Rust port. C# and Java require Rust-host integration. The Kotlin and GDScript proposals would add compiler authority absent from their Go-era paths. Frontend choices and Rust implementation ownership are separate decisions.

## Target architecture

```text
repository
    |
    v
language-native frontend
(parser / compiler / project model)
    |
    v
compact semantic observations
    |
    v
Rust LanguageAdapter
(normalization + Lexicon-specific analysis)
    |
    v
Analysis / facts-v1
    |
    v
Lexicon storage / Arcana
```

The language frontend owns authoritative syntax and compiler semantics.

Lexicon owns:

- canonical identities;
- facts-v1 materialization;
- source ownership;
- definite / possible / unresolved relationship policy;
- deterministic ordering;
- incremental replacement semantics;
- repository/dependency evidence outside compiler ownership;
- Lexicon-specific graph analysis not supplied directly by the frontend.

A helper protocol must carry semantic observations, not facts-v1 and not a universal AST.

## Performance principles

Performance is a first-class acceptance concern, not an after-the-fact optimization.

- Invoke language-native tooling at its natural semantic unit: project, package, crate, workspace, translation unit, or repository batch.
- Do not spawn one compiler/frontend process per source file.
- Measure end-to-end semantic analysis rather than raw parser throughput.
- Prefer compiler-native caches, project loading, parallelism, and incremental mechanisms before building Lexicon-specific substitutes.
- Optimize process startup and serialization only after profiling shows they materially obscure frontend gains.
- Do not introduce persistent helper daemons until ordinary bulk invocation has been measured and shown insufficient.

A richer authoritative frontend may perform more work than the old parser. Performance comparisons therefore require equivalent or improved semantic depth, not parser-only timings.

## Phase 0 — Freeze semantic and performance baselines

Before replacing another parser:

- retain current adapter fixtures as semantic oracles;
- record representative real-repository baselines for each affected language;
- measure cold wall time, warm wall time where meaningful, peak RSS, source volume, fact counts, unresolved counts, and output size;
- extend performance instrumentation beyond the current Go-heavy stage metrics.

Standardize observable stages such as:

```text
frontend.startup
frontend.project_load
frontend.parse
frontend.semantic_analysis
frontend.observation_emit
helper.ipc
lexicon.materialization
lexicon.semantic_extensions
lexicon.canonicalization
```

**Gate:** each language being migrated has a frozen semantic oracle and a meaningful performance baseline.

## Phase 1 — Establish the canonical frontend seam

Use the production Go adapter as the reference pattern:

```text
authoritative frontend -> semantic observations -> Rust adapter -> Analysis
```

Do not create a general plugin framework or universal compiler abstraction.

The observation seam should expose only reusable compiler evidence, for example:

- declarations and compiler identities;
- source spans;
- resolved symbol references;
- call targets or candidate sets;
- types and receiver types where useful;
- inheritance, implementation, and override evidence;
- modules/packages/imports;
- reads/writes where exposed;
- diagnostics and unresolved compiler evidence.

The Rust adapter remains responsible for translating observations into Lexicon semantics.

The Phase 1 ownership boundary is frozen in [ADR 0007](../decisions/0007-authoritative-frontends-emit-observations.md). It defines the Go reference observation vocabulary and explicitly keeps canonical identities, target ownership classification, call certainty, unresolved reasons, and facts-v1 materialization in Rust.

**Gate:** the seam is sufficient for multiple languages without adding a second facts contract or a universal AST schema.

## Phase 2 — C/C++: Clang cutover cancelled

Decision recorded 2026-10-03: retain the current Tree-sitter-backed C/C++ adapter. The discarded Clang experiment is not an active implementation phase or prerequisite for other language work.

Retained historical reports measured CBM at 21.05 seconds with Tree-sitter, 112.16 seconds with an earlier Clang implementation, and a 241.4-second failed final experiment. Reducing synthetic translation units from 331 to 38 did not materially reduce reported frontend time. One final-run aggregate-source result required 40.5 seconds to encode 116.8 MB. These are historical reports from differing experimental workloads, not a controlled current comparison or proof of inherent Clang cost.

Repeated translation-unit/header analysis, visitor work, oversized observation export, and scheduling/serialization overhead were implicated. No accepted quantitative semantic-benefit comparison justifies the regression. Compiler-native performance advantages are not established by this experiment.

Future reconsideration requires a separately authorized, bounded experiment comparing identical selected translation units in frontend-only, visitor-without-export, and full-export modes, plus a measured useful semantic delta. Do not resume full CBM scans or revive the discarded branch by default.

Lexicon retains conservative C/C++ normalization, repository ownership, resolution, uncertainty, and graph-specific analysis. C/C++ is an explicit exception to this plan's proposed sole-authoritative-frontend rule.

## Phase 3 — Kotlin: bespoke lexer/parser to K2

Replace the Lexicon-owned Kotlin lexer, parser, navigation, declaration grammar, and compiler-like resolution with K2/compiler frontend evidence.

Preserve Lexicon-specific normalization and graph semantics.

Measure JVM/compiler startup separately from project-sized analysis so small-fixture overhead does not determine architecture.

**Gate:** K2 is the sole syntax/compiler authority for Kotlin.

## Phase 4 — GDScript: bespoke frontend to Godot

Replace Lexicon's GDScript lexer/parser and duplicated static-analysis semantics with Godot's GDScript parser/analyzer.

Keep Godot repository semantics that belong to Lexicon, such as resource-path, autoload, callback, and graph-oriented relationships where the compiler frontend does not already own them.

Isolate Godot internals behind a private helper if direct embedding would leak engine implementation details into Lexicon.

**Gate:** Lexicon owns no GDScript grammar.

## Phase 5 — Rust Tree-sitter adapter

The Rust-language adapter uses a pinned Tree-sitter grammar and the Lexicon scan planner's worker, shard, and fan-in settings. Workers parse repository files independently. The adapter merges those file results in path order and links declarations, imports, and traits. Function inference uses the shared index and merges worker results in stable order. Cargo metadata supplies workspace and target information.

The native fixtures cover deterministic output across worker counts, module ownership and incomplete-file recovery, call and trait relationships, dependency and dataflow records, and error and outcome facts. Compiler-dependent behavior such as procedural macro expansion remains outside the adapter's static analysis boundary. See [Lexicon Rust migration](../../lexicon/docs/RUST_MIGRATION.md).

## Phase 6 — Python: restore CPython behind the Rust adapter

Priority decision (2026-10-03): restoring the pre-port CPython standard-library `ast` frontend is the next frontend work item. Keep the Rust host, adapter normalization, facts-v1, immutable storage and publication. Kotlin and GDScript migrations can proceed independently. The phase number does not determine execution order.

Use optimized Go reference `758af9daf6e71fc0a7ebb837875efe366f6403fd` as the historical CPython extraction oracle. Recover its proven extraction and bounded-memory techniques behind ADR 0007's observation seam rather than restoring the Go host or exporting another facts contract. CPython owns syntax and available symbol-table evidence; Lexicon still owns repository-local binding and graph inference.

### Evidence and limits

The pre-port Hermes cold scan took 134.574 seconds on 6,694 Python files / 84.3 MB. A September 26 Rust checkpoint took 462.842 seconds on 7,114 files / 88,964,777 bytes. Different corpora and checkpoints prevent a controlled slowdown ratio or attribution to RustPython. Later fixes have not established a matched full-Hermes cold comparison.

The October 1 pinned 544-file sample took 35.406 seconds cold, 1.860 seconds unchanged and 12.531 seconds for one edit. Scoped adapter work took 0.332 seconds while interstack refresh took 6.008 seconds. Parser restoration does not replace diagnosis of resolver, materialization, interstack and publication costs.

### Implementation and acceptance

1. Freeze identical pinned sources, interpreter version, build profile, machine conditions and scan configuration for RustPython and CPython. Retain both current output and the historical oracle with revisions.
2. Restore batched CPython extraction behind the Rust adapter. Measure startup, parsing/extraction, observation encoding and IPC separately. Avoid per-file subprocesses and bound source/AST lifetimes.
3. Preserve imports, scopes, source spans, repository-local binding, cross-file calls, callback/value propagation, protocols, higher-order relationships, error/outcome analysis, canonical identities, certainty and unresolved policy. Classify added, missing and changed facts by semantic category; counts and hashes alone cannot prove frontend equivalence.
4. Compare complete cold, unchanged and one-file-edit scans on identical sources, reporting wall time, peak process-tree RSS, output size and stage costs. Compare edited incremental output with an independent full analysis of the edited source.
5. Switch production to CPython when equivalent-or-improved useful semantics and a material performance benefit are demonstrated without unexplained wall-time or RSS regressions. Remove RustPython and migration-only comparison scaffolding at the integration gate; retain one production frontend.
6. If the gates fail, record the measured blocker and revisit the choice before cutover. Tiny fixtures, censored runs and unpaired historical timings cannot establish success.

**Gate:** semantic calibration, deterministic facts-v1/publication checks, matched end-to-end performance and incremental/full equivalence precede cutover. Restoration is planned, not implemented; RustPython remains production until acceptance.

Evidence: [wide performance restoration](../development/lexicon-wide-performance-restoration.md), [cold-path repairs](../development/lexicon-incremental-phase5-repairs-2026-10-01.md), and [scaling/publication checkpoint](../development/lexicon-phase5-scaling-publication-2026-10-01.md).

## Phase 7 — Ruby: Tree-sitter to Prism

Replace Tree-sitter Ruby with Prism.

Retain higher-level conservative Ruby graph semantics where runtime dynamism prevents the frontend from proving a unique target.

**Gate:** Prism is the sole Ruby parser authority.

## Phase 8 — Java: complete the javac transition

Java already uses javac attribution but retains a custom parser/fallback semantic implementation.

Invert the relationship so javac is authoritative and Lexicon is the consumer. Delete compiler-semantic reconstruction that javac supplies.

Keep Java late in the sequence because the current development host lacks the required JDK environment.

**Gate:** javac owns Java syntax and compiler semantics; no independent Java parser remains merely as fallback.

## Phase 9 — Audit already-correct adapters

Do not rewrite correct adapters for symmetry.

Audit and retain:

- C# -> Roslyn / MSBuild;
- Go -> Go parser/types/packages/SSA/VTA helper;
- TypeScript/JavaScript -> TypeScript Compiler API.

Normalize boundary concepts only where they materially reduce duplication or improve performance. Do not force every language through identical helper internals.

## Phase 10 — Document LotusScript as an exception

Perform one focused search for a reusable authoritative LotusScript compiler/parser frontend.

If none is available under usable terms, document LotusScript as an explicit exception to the language-authoritative frontend invariant.

Its Lexicon-owned parser then remains deliberate ownership until an authoritative frontend becomes usable.

## Phase 11 — Performance deepening

After frontend cutovers, profile the family as a whole.

Optimize in this order:

1. compiler-native project/batch analysis;
2. compiler-native concurrency;
3. removal of duplicate parsing/resolution in Lexicon;
4. compact observation emission;
5. streaming or bounded serialization where payloads justify it;
6. reuse of frontend state within one scan;
7. persistent workers/daemons only when startup is proven material.

The default is to exploit mature compiler architecture before adding new Lexicon performance machinery.

## Migration strategy

Use a **staged hard cut, one language at a time**:

```text
freeze oracle + benchmark
        |
        v
build authoritative frontend path
        |
        v
calibrate semantic differences
        |
        v
measure wall time / RSS
        |
        v
cut production ownership
        |
        v
delete old parser/resolver
        |
        v
integration gate
```

For each language:

- keep one canonical production implementation;
- do not preserve the old parser as a fallback;
- do not add wrappers or compatibility aliases merely to keep an intermediate migration green;
- allow a scoped red migration window when necessary;
- verify the coherent migrated subgraph during that window;
- restore full repository build/test correctness at the language integration gate.

The real compatibility boundaries are facts-v1, canonical identities where semantics remain equivalent, snapshot/publication behaviour, deterministic ordering, and downstream consumers. Bugs or approximations in the retired parser are not compatibility requirements.

## Testing decisions

Completed language migrations are tested through:

- existing semantic fixture/oracle suites;
- facts-v1 validation;
- canonical identity/determinism checks;
- representative real-repository semantic calibration;
- frontend/toolchain diagnostics;
- end-to-end wall-time and peak-RSS benchmarks;
- incremental/full equivalence where the language supports narrowed analysis.

Semantic differences from the old implementation must be adjudicated. They are not automatically regressions when the authoritative frontend demonstrates that the previous adapter was wrong or incomplete.

## Completion gates

The re-port is complete when:

- no independently maintained programming-language grammar remains except documented exceptions, including Tree-sitter C/C++ and Rust;
- compiler semantics are not redundantly reconstructed where the authoritative frontend exposes them;
- each migrated language has one canonical production frontend path;
- old parser/resolver implementations and migration-only scaffolding are deleted;
- facts-v1 and publication contracts remain valid;
- deterministic output requirements remain satisfied;
- representative real-repository performance is measured for every migrated language;
- equivalent-or-improved semantic depth has no unexplained material wall-time or RSS regression;
- integration tests and whole-repository gates pass after each language cutover.

## Current sequencing

Planned migration order:

1. baseline and shared seam;
2. C/C++: cancelled Clang cutover; retain Tree-sitter;
3. Python: restore and calibrate CPython first;
4. Kotlin;
5. GDScript;
6. Rust Tree-sitter adapter implemented.
7. Ruby;
8. Java;
9. audit C#, Go, and TypeScript/JavaScript;
10. confirm/document LotusScript exception;
11. family-wide performance deepening.

C/C++ is no longer the pilot or a prerequisite. Preserve already-native frontend integrations and evaluate remaining proposals independently. Implementing Lexicon in Rust does not require replacing language-native frontends with Rust parsers.

## Related docs

- [Roadmap](roadmap.md)
- [Frontend ownership decision](../decisions/0007-authoritative-frontends-emit-observations.md)
- [Rust migration](../../lexicon/docs/RUST_MIGRATION.md)

## Notes

Cancellation changes planning only; existing facts and production adapter behavior are unchanged.
