# Release workflow

Parent index: [Development Documentation](INDEX.md)

## Purpose

Define the build, test, packaging, installation, verification, and GitHub release workflow for Lexicon + Arcana.

## Overview

The root workflow composes Lexicon (`0.2.0`) and Arcana (`0.2.0`):

- Lexicon: native Rust library and CLI (`lexicon-cli`) plus external adapter runtimes (`go-semantic`, `csharp`, `typescript`);
- Arcana: Rust application and `arcana.query.v1` protocol.

Grimoire, its MCP/discovery runtime, its skill, Lodestone, and the retired legacy Go Lexicon engine/adapters are not active release inputs.

## Requirements

A complete source build expects:

- Python 3.12 or newer;
- Go 1.26 or newer (for Pitlord and `lexicon/adapters/go-semantic/`);
- Rust 1.90 or newer;
- .NET 8 SDK (for `lexicon/adapters/csharp/`);
- Node.js 22 (for `lexicon/adapters/typescript/`).

Use `py -3` instead of `python` when that is the configured Windows launcher.

## CPU bounds

The root workflow defaults to one worker across Go and Cargo:

```bash
python scripts/workflow.py test
python scripts/workflow.py build --version 0.2.0-dev
python scripts/workflow.py release --version 0.2.0 --output dist
```

Increase concurrency only deliberately:

```bash
python scripts/workflow.py test --jobs 2
python scripts/workflow.py release --version 1.2.3 --jobs 2
```

`build` also accepts repeatable component selectors:

```bash
python scripts/workflow.py build --version dev --component lexicon
python scripts/workflow.py build --version dev --component arcana
python scripts/workflow.py build --version dev --component lexicon --component arcana
```

Only `lexicon` and `arcana` are valid active components.

## Tests

`python scripts/workflow.py test` runs:

1. the repository Pitlord policy;
2. documentation validation;
3. `go-semantic` helper Go tests (`lexicon/adapters/go-semantic/`);
4. the C# adapter Python test;
5. the TypeScript adapter tests;
6. Lexicon Rust library tests;
7. Lexicon Rust CLI tests;
8. Arcana Rust tests.

The retired root Grimoire Go module is no longer part of the active test matrix.

The deterministic packaging/install smoke suite is:

```bash
python scripts/workflow.py smoke
python scripts/test_workflow.py
```

It verifies component selection, archive layout, checksums, adapter installation, version validation, protocol capability checks, and concurrency bounds.

## Build layout

A complete build produces:

```text
build/
  bin/
    lexicon(.exe)
    arcana(.exe)
    pitlord(.exe)
    warlock-mcp(.exe)
  adapters/
    <Lexicon runtime adapters>
  skills/
    lexicon-arcana/
      SKILL.md
```

Lexicon CLI receives the requested release version through `LEXICON_VERSION` (defaulting to `CARGO_PKG_VERSION`). Arcana receives it through `ARCANA_RELEASE_VERSION` (defaulting to `CARGO_PKG_VERSION`). `warlock-mcp` receives the binary version through `WARLOCK_MCP_VERSION` and reports the catalog version in its MCP handshake.

After Arcana is built, the workflow creates a minimal temporary snapshot and requires compatible `arcana.query.v1` capability negotiation. Combined builds also run the built Lexicon on a temporary Rust repository, require a snapshot with a dependency index, and require the built Arcana to sync that snapshot and publish the same snapshot ID.

## Local installation

Install both products:

```bash
python scripts/workflow.py install --source build --bin-dir /path/on/your/PATH
```

Install a single product:

```bash
python scripts/workflow.py install --source build --bin-dir /path/on/your/PATH --component lexicon
python scripts/workflow.py install --source build --bin-dir /path/on/your/PATH --component arcana
```

Selecting Lexicon also installs its runtime adapter tree. When Lexicon and Arcana are installed together, the installer writes the production `lexicon-arcana` skill to `~/.agents/skills` and `~/.hermes/skills` by default. Use repeatable `--skills-dir` options to choose other roots or `--skip-skills` to omit it. Installing only one component does not install the combined skill. Bundles containing `warlock-mcp` install the executable by default. Configure the client with the executable path and an authorized checkout. [Warlock MCP setup](../reference/warlock-mcp.md)

## Rust migration release packaging

```bash
python scripts/workflow.py release --version 1.2.3 --output dist
```

These archives package the Rust Lexicon migration executable. Do not publish or document them as the preferred Lexicon runtime until the optimization gap is closed.

The release directory contains:

```text
dist/1.2.3/
  lexicon-1.2.3-<platform>-<arch>.zip
  arcana-1.2.3-<platform>-<arch>.zip
  lexicon-arcana-bundle-1.2.3-<platform>-<arch>.zip
  release-manifest.json
  SHA256SUMS.txt
```

The combined bundle contains:

```text
bin/
adapters/
skills/
  lexicon-arcana/
    SKILL.md
install.py
VERSION
LICENSE.md
LICENSING.md
THIRD_PARTY_NOTICES.md
```

Archives use sorted entries and fixed timestamps for deterministic packaging. Local release commands create files only; they do not publish, tag, or push.

## GitHub release workflow

`.github/workflows/release.yml` builds combined bundles on version tags or manual dispatch (default `0.4.0`). The matrix runs natively on Windows and Linux x86-64, macOS Apple Silicon (`darwin-aarch64`), and macOS Intel (`darwin-x86_64`). It checks out only this repository, installs Go 1.26 (for `lexicon/adapters/go-semantic/`), .NET 8 SDK (for `lexicon/adapters/csharp/`), Node 22 (for `lexicon/adapters/typescript/`), and Rust (for `lexicon`, `arcana`, `pitlord`, and `warlock-mcp`), runs the same root release workflow, and uploads `lexicon-arcana-bundle-*` artifacts.

The build verifies the Warlock MCP executable and runs the stdio contract fixture. The macOS jobs extract the ZIP and exercise the Lexicon, Arcana, Pitlord, and Warlock MCP entry points before uploading it. Historical artifact-only builds exercise Warlock MCP when the tagged bundle includes it. The publish job attaches the ZIPs and a combined SHA-256 manifest to the GitHub release.

Set the optional `artifact_tag` input to build from an existing version tag without publishing.

```bash
gh workflow run release.yml -f artifact_tag=v0.4.0
```

GitHub releases are titled `Warlock Toolchain <version>`.

## Hermes plugin verification

The `hermes-plugin.yml` workflow verifies the pinned Warlock v0.4.0 archive digest on Windows and Linux x86-64, Apple Silicon, and Intel Mac. The smoke suite exercises the bundled stdio server in stock Hermes and tests form approval. The catalogue validator runs on Linux. [Hermes Warlock plugin](hermes-plugin.md)

## Release verification

Before external publication:

1. inspect `release-manifest.json`;
2. verify `SHA256SUMS.txt`;
3. exercise `lexicon version`;
4. exercise `arcana --version`;
5. run a representative Lexicon scan;
6. synchronize Arcana from the resulting Lexicon snapshot and run a bounded protocol query;
7. exercise `warlock-mcp --version` from the combined bundle;
8. confirm `skills/lexicon-arcana/SKILL.md` is present in the combined bundle and is installed byte-identically to a selected skill root.

## Code map

| Release concern | Primary implementation | Related tests or gates |
| --- | --- | --- |
| Root workflow | `scripts/workflow.py` | `scripts/test_workflow.py` |
| Bundle installer | `scripts/install.py` | workflow smoke checks |
| GitHub release | `.github/workflows/release.yml` | release job |
| Repository policy/docs | `tools/pitlord/`, `scripts/check_docs.py` | root test workflow |
| Lexicon packaging | `lexicon/tools/package_release.py` | Lexicon packaging tests |
| Arcana artifact/protocol | `arcana/Cargo.toml`, `arcana/build.rs`, `arcana/src/` | Cargo tests and protocol capability check |

## Related docs

- [Installation](../reference/installation.md)
- [Component architecture](../architecture/components.md)
- [ADR 0006](../decisions/0006-retire-grimoire-lead-with-lexicon-arcana.md)
- [Lexicon release packaging](../../lexicon/docs/RELEASE_PACKAGING.md)

## Notes

The shared workflow composes independently owned artifacts. It does not restore Grimoire runtime behavior or redefine Lexicon/Arcana internal contracts.
