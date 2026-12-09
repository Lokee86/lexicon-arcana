# Lexicon tooling scripts

This directory contains repository-maintenance, validation, reporting, smoke-test, runtime-evidence, and release-packaging utilities.

## Purpose

The scripts support development and release verification. They are not part of the adapter facts contract or the snapshot consumer API.

## Direct files

| File | Responsibility |
| --- | --- |
| `validate_jsonl.py` | Validate facts-v1 JSONL structure, identities, ownership, references, and canonical ordering |
| `semantic_report.py` | Summarize emitted node, relation, unresolved, and ownership counts |
| `semantic_depth.py` | Report deterministic C-family semantic-depth metrics and compare source-target-relation tuples |
| `call_resolution_metrics.py` | Aggregate C-family call sites by source path and span, preserving definite and possible resolution semantics |
| `reconcile_runtime.py` | Validate runtime-evidence streams and classify observations against a static facts stream |
| `package_release.py` | Build a clean application distribution containing the executable and required adapter runtimes |
| `smoke_app.py` | Exercise initialization and core application behavior against temporary repositories |
| `smoke_operations.py` | Exercise operational commands such as export, garbage collection, language selection, and consumers |
| `smoke_installers.py` | Install an extracted release package into a temporary location and verify its executable, adapters, and version |
| `test_package_release.py` | Regression test for release installer packaging |
| `test_reconcile_runtime.py` | Regression tests for runtime-evidence reconciliation |
| `test_semantic_report.py` | Regression tests for semantic reporting |

## Common commands

Validate and summarize an adapter stream:

```text
python tools/validate_jsonl.py /path/to/facts.jsonl
python tools/semantic_report.py /path/to/facts.jsonl
python tools/semantic_depth.py /path/to/c-family-facts.jsonl
python tools/semantic_depth.py LEFT.jsonl RIGHT.jsonl
python tools/call_resolution_metrics.py /path/to/c-family-facts.jsonl
```

`semantic_depth.py` remains adapter-independent: it reads facts-v1 records and reports occurrence and unique source-target-pair counts for relations, callable evidence, macro-body and macro-mediated calls, resolution-evidence labels, macro expansion depth, recursion, argument flow, declarations, and unresolved reasons. The one-file form is intended for C-family calibration and validation output; the two-file form compares shared, left-only, and right-only edge tuples using node paths and qualified names instead of fact IDs.

`call_resolution_metrics.py` parses facts-v1 records without depending on an adapter implementation; it is intended for C and C++ adapter output. It counts unique call sites, not raw call edges. The stable JSON object contains `call_sites` (`total`, `definite_only`, `possible_only`, `definite_plus_possible`, and `unresolved_only`), `unresolved_reason_counts`, `possible_target_fanout` (site count and nearest-rank `p50`, `p75`, `p90`, `p95`, and `p99` percentiles), and `highest_fanout_call_sites`. Highest-fanout output defaults to 10 sites and can be bounded with `--limit N`; use `--output PATH` to write the JSON file.

Run tooling regressions and application smoke coverage:

```text
python tools/test_reconcile_runtime.py
python tools/test_semantic_report.py
python tools/smoke_app.py
python tools/smoke_operations.py
pytest tools/test_package_release.py
```

Build and verify a release directory:

```text
python tools/package_release.py --output release --version <version>
python tools/smoke_operations.py --distribution release
python tools/smoke_installers.py --distribution release --version <version>
```

Omit `--version` only for a local packaging test where a `dev` application version is acceptable.

## Does not own

These scripts do not define facts-v1, objects-v1, snapshots-v1, or runtime-evidence-v1 semantics. The normative contracts live under [`spec/`](../spec/README.md).

The scripts also do not replace adapter fixtures or the real-repository corpus. The complete test matrix and semantic corpus live under [`evaluation/`](../evaluation/README.md).

## Placement rules

Put bounded developer or release utilities here when they operate across application components or contracts.

Language-specific test helpers belong in the owning adapter. Repeatable corpus orchestration belongs in `evaluation/`. Production application behavior belongs in Rust modules under `src/` (and `lexicon-cli/`) or the owning external adapter runtime, not in a Python maintenance script.
