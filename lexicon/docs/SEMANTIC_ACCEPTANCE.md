# Semantic analysis acceptance gates

Parent index: [Lexicon Documentation](README.md)

## Purpose

This document defines the minimum semantic acceptance gates for Lexicon adapters and cross-language integration behavior.

## Overview

Acceptance separates dataflow, dispatch, dependencies, runtime evidence, and integration so an adapter cannot claim semantic readiness from parser success alone.

Lexicon semantic work is accepted by observable fact behavior rather than parser implementation claims.

## Dataflow

Every supported adapter family must have fixtures that prove:

- a resolved value use emits `reads`;
- a resolved assignment target emits `writes`;
- compound updates emit both relations;
- member or field access resolves only with sound local evidence;
- lexical shadowing selects the nearest declaration;
- unresolved, external, and built-in names do not receive fabricated targets.

C and C++ share the C-family adapter but require fixture coverage for both grammars and cross-language header/source resolution. JavaScript and Svelte are covered through the TypeScript adapter but require their own fixture coverage.

## Dispatch

Each language must test the dispatch mechanisms it actually provides. Formal interface or trait languages must distinguish contract declarations from concrete runtime targets. Dynamic languages must retain unsupported reflection, monkey patching, and runtime mutation as unresolved evidence.

A single proven target emits `calls`. Multiple sound concrete targets emit `possible-calls`. An interface or trait declaration must not be substituted for an implementation target merely because its method name matches.

## Dependencies

Each ecosystem must test normal dependencies, development or test dependencies, local path dependencies where supported, malformed or dynamic declarations, and deterministic ordering. Manifest readers never execute project code.

`imports` remains source-level import evidence. `depends-on` records package, module, plugin, resource, or manifest dependency evidence and does not replace `imports`.

## Runtime evidence

Runtime observations use `spec/runtime-evidence-v1.md`. Acceptance requires validation of canonical ordering, repository and stable-ID matching, and reconciliation into confirmed, possible, unmodeled, external, or stale-ID categories. A missing runtime observation is never negative evidence against a static edge.

## Integration

Before merging a semantic stream:

1. run its adapter-specific tests;
2. run all root and adapter suites affected by the changes;
3. validate representative emitted JSONL through `tools/validate_jsonl.py`;
4. summarize emitted relations through `tools/semantic_report.py`;
5. verify deterministic output by comparing two identical runs;
6. inspect unresolved counts and explicitly document unsupported forms.

A stream is incomplete when its promised relation count is zero for its acceptance fixtures, even when its tests otherwise pass.

The repeatable real-repository implementation of these gates lives under `evaluation/`. Run `python evaluation/bootstrap_corpus.py`, `python evaluation/run_tests.py`, and `python evaluation/run_validation.py --jobs 3`. A successful complete validation replaces the tracked `evaluation/validation/baseline.json`; details and current results are documented in `SEMANTIC_CORPUS_VALIDATION.md`.

## Code map

| Acceptance area | Primary implementation or artifact | Verification |
| --- | --- | --- |
| Dataflow and relationships | owning `src/adapters/<language>/` (or external `adapters/<language>/`) implementation | adapter-focused tests and fixtures |
| Dispatch and call resolution | owning adapter resolver/call modules | semantic and calibration tests |
| Dependency evidence | adapter dependency modules and `DEPENDENCY_SEMANTICS.md` | adapter and incremental-planning tests |
| Runtime evidence contract | `spec/` and adapter emitters | contract validators and fixtures |
| Cross-language integration | `src/interstack/`, Arcana ingestion | interstack tests, Arcana sync/protocol tests |

The acceptance document does not own language parsers or downstream graph semantics.

## Related docs

- [Development and verification](DEVELOPMENT.md)
- [Semantic corpus validation](SEMANTIC_CORPUS_VALIDATION.md)
- [Dependency semantics](DEPENDENCY_SEMANTICS.md)
- [Adapter documentation](../adapters/README.md)

## Notes

Acceptance gates define required evidence; language-specific limits remain in each adapter README and current status document.
