# Lexicon release packaging

Parent index: [Lexicon Documentation](README.md)

## Purpose

Define the Lexicon build, bundle, installation, runtime assets, and release checks for Warlock releases.

## Overview

The shared root workflow builds the native Rust `lexicon-cli` executable and packages the remaining external adapter runtime assets (`go-semantic`, `csharp`, and `typescript`). Legacy Go application binaries (`cmd/lexicon`), legacy Go adapters (`c-family`, `gdscript`, `generic`, `java`, `kotlin`, `lotusscript`), and JDK packaging helpers (`java_release.py`, `bootstrap_jdk.py`) were retired in `0.2.0`.

## Build

From the shared repository root, build Lexicon only:

```text
python scripts/workflow.py build --version <version> --component lexicon
```

Build the combined Warlock bundle:

```text
python scripts/workflow.py build --version <version>
```

The disposable build layout contains:

```text
build/
  bin/
    lexicon
    arcana       # combined build
    pitlord      # combined build
    warlock-mcp  # combined build
  adapters/      # Lexicon runtime adapter assets
  skills/        # combined build
  LICENSE.md
  LICENSING.md
  THIRD_PARTY_NOTICES.md
```

On Windows, executables use the `.exe` suffix.

## Release archives

Create tested release archives and SHA-256 checksums with:

```text
python scripts/workflow.py release --version <version>
```

The release directory contains independent Lexicon, Arcana, and Pitlord archives plus a combined `lexicon-arcana-bundle-<version>-<platform>-<arch>.zip`.

The combined bundle includes the four commands under `bin/`, Lexicon `adapters/`, the Lexicon + Arcana agent skill, `install.py`, legal files, and `VERSION`. The bundled MCP server uses the same Lexicon adapters. [Warlock MCP setup](../../docs/reference/warlock-mcp.md)

## Installation

From an extracted combined bundle:

```text
python install.py --bin-dir /path/on/your/PATH
```

Install only Lexicon with:

```text
python install.py --bin-dir /path/on/your/PATH --component lexicon
```

The installer does not modify `PATH`. See the shared [installation guide](../../docs/reference/installation.md) for component selection and agent-skill installation.

## Build requirements

A complete release requires the toolchains for the Rust crates and remaining external adapter runtimes:

- Python 3.12 or newer;
- Rust 1.90 or newer;
- Go 1.26 or newer (for Pitlord and `adapters/go-semantic/`);
- Node.js 22 (for `adapters/typescript/`);
- .NET 8 SDK (for `adapters/csharp/`).

Java analysis runs natively in Rust and does not require a JDK.

## Runtime packaging

The root release workflow produces `lexicon` from `lexicon-cli/Cargo.toml` backed by the Rust `lexicon` library (`0.2.0`).

Packaged external adapter assets remain only for `adapters/go-semantic/`, `adapters/typescript/`, and `adapters/csharp/`. Native Go analysis belongs to the Rust `GoAdapter`, and its private `lexicon-go-semantic[.exe]` helper plus `VERSION` are packaged under `adapters/go-semantic/`, version-verified, archived, and installed with Lexicon. There is no legacy facts-v1 runtime fallback. The helper itself is prebuilt, but typed Go semantics use `go/packages`, so an installed `go` executable remains a runtime prerequisite. Exact status is maintained in [Rust migration](RUST_MIGRATION.md).

## Verification

Before publishing a release:

1. run `python scripts/workflow.py test`;
2. build with the intended version;
3. verify `lexicon version` from the build output;
4. initialize a temporary mixed-language repository;
5. run `status`, `doctor`, `scan`, and representative semantic lookups;
6. for a combined build, synchronize Arcana and verify its protocol capabilities;
7. run `python scripts/workflow.py smoke`;
8. create release archives and verify `SHA256SUMS.txt`;
9. confirm generated build state, caches, tests, and evaluation output are not included unintentionally.

## Generated state

Release binaries and bundle contents are build artifacts. Repository analysis state created by an installed Lexicon remains under the analyzed repository's `.lexicon/` directory and should normally be ignored by that source repository.

The release process must not package repository-local `.lexicon/` or `.arcana/` state.

## Code map

| Packaging concern | Current implementation | Verification |
| --- | --- | --- |
| Root build/test/install/release workflow | `../scripts/workflow.py` | `../scripts/test_workflow.py` |
| Rust Lexicon executable | `../lexicon-cli/Cargo.toml`, `../lexicon-cli/src/` | Lexicon CLI tests |
| Lexicon library | `Cargo.toml`, `src/` | Lexicon library tests |
| Runtime adapter staging | `../scripts/workflow.py::package_lexicon_adapters` | workflow smoke/test path |
| Combined installer | `../scripts/install.py` | workflow smoke path |
| Release archive/checksum assembly | `../scripts/workflow.py::package_artifacts` | workflow tests |

## Related docs

- [Operator how-to](HOWTO.md)
- [Development and verification](DEVELOPMENT.md)
- [Rust migration](RUST_MIGRATION.md)
- [Shared installation guide](../../docs/reference/installation.md)
- [Root release workflow](../../docs/development/release-workflow.md)

## Notes

The root workflow is the release authority during migration. Component-local legacy build scripts or adapter executables may remain for parity and runtime support without defining the product-level build boundary.
