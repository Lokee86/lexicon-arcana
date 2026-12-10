# Warlock Toolchain

[![Release](https://img.shields.io/github/v/release/Lokee86/warlock-toolchain?style=flat-square)](https://github.com/Lokee86/warlock-toolchain/releases/latest)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square)](LICENSE.md)
[![Rust](https://img.shields.io/badge/rust-workspace-orange?style=flat-square)](Cargo.toml)

**Deterministic code intelligence, call graphs, and architecture linting for large repositories and coding agents.**

Stop grepping blind and burning context windows rediscovering how a codebase fits together. Warlock Toolchain compiles your repository once into immutable, content-addressed semantic facts and binary call graphs — then answers symbol, caller, blast-radius, and architectural health questions in milliseconds to seconds, locally, with zero cloud services or LLM calls.

Three standalone Rust CLIs in one Apache 2.0 release:

| Tool | What it does |
| --- | --- |
| **`lexicon`** | Polyglot static analyzer across **13+ languages** + cross-stack HTTP/message/config linker. Publishes content-addressed facts into `.lexicon/` and serves instant `find`, `show`, `refs`, and `calls` lookups with automatic incremental refresh. |
| **`arcana`** | Packed binary repository graph engine (`graph.arcana` + `repository.arcana`). Answers multi-hop traversal, transitive impact, shortest call paths, architecture communities, unresolved references, and serves coding agents over `arcana.query.v1` JSONL. |
| **`pitlord`** | Structural & semantic architecture linter. Diagnoses dependency knots (SCCs), hub bottlenecks, blast radius, boundary bypasses, unstable dependency direction, swallowed errors, and unobserved async outcomes — with CI policy rules and baselines. |

---

## Why it matters (measured, not hand-waved)

### Real-repo scale (`hermes-agent`: 13,585 Python files · 1.50M nodes · 3.33M edges · 6.77M facts)

| Operation | Measured wall time |
| --- | ---: |
| Cold full semantic index (`lexicon init`) | **114 s** *(mirror-free, zero repo copy)* |
| Incremental no-op check (`lexicon scan`) | **0.43 s** |
| Architecture community map (`pitlord inspect`) | **2.4 s** |
| Full 12-analyzer architecture + semantic audit (`pitlord scan`) | **11.8 s** |

### Coding-agent impact (Detekt investigation benchmark)

On a frozen real-world investigation, giving a coding agent Lexicon + Arcana alongside standard file/grep tools cut:

- **−36% wall time** (`470.2 s` → `300.6 s`)
- **−42% fresh input tokens** (`195k` → `113k`)
- **−23% total input tokens** (`1.906M` → `1.472M`)
- **−24% agent turns** (`25` → `19`)

while preserving full answer quality and source grounding. *(Task-specific benchmark — see [Agent benchmark findings](docs/development/agent-benchmark-findings.md).)*

---

## 60-Second Quick Start

### 1. Install

**Pre-built binaries (Windows and Linux x86-64, macOS Apple Silicon and Intel):** download the latest bundle from [GitHub Releases](https://github.com/Lokee86/warlock-toolchain/releases/latest) (`lexicon`, `arcana`, `pitlord`, packaged language adapters, and the agent `SKILL.md` included).

**Or build from source** (single Rust Cargo workspace):

```bash
cargo build --release --locked --workspace
```

See the [installation guide](docs/reference/installation.md) for external adapter runtimes (`go-semantic`, `csharp`, `typescript`).

### 2. Index a repository once

```bash
# Extract semantic facts directly from your working tree (no repo mirroring)
lexicon init --repo /path/to/repo

# Compile the binary call/dependency graph and auto-sync after future scans
arcana sync \
  --lexicon /path/to/repo/.lexicon \
  --state /path/to/repo/.arcana \
  --register
```

### 3. Ask real questions immediately

```bash
# Instant symbol & one-hop call lookups (auto-refreshes changed files on read)
lexicon find ScanEngine --repo /path/to/repo --kind type
lexicon refs ScanEngine --repo /path/to/repo
lexicon calls handle_request --repo /path/to/repo

# See the real architectural communities & coupling knots in seconds
pitlord inspect --repo /path/to/repo

# Run structural + semantic architecture diagnostics
pitlord scan --repo /path/to/repo --analyzers architecture,semantic
```

---

## Supported Languages

| Surface | Engine | Semantics |
| --- | --- | --- |
| **Rust, Python, C/C++, Java, Kotlin, Ruby, GDScript, LotusScript** | Native Rust (in-process) | Declarations, imports/includes, inheritance, call resolution, dataflow, error handling, async outcomes |
| **Go** | Native Rust + `go-semantic` helper | Full `go/packages` + SSA type-checked resolution |
| **C#** | Native Rust + packaged Roslyn binary | Full Roslyn compiler symbol & call semantics |
| **TypeScript, JavaScript, Svelte** | Native Rust + Node/TS bridge | TypeScript compiler-backed symbols, imports & calls |
| **Cross-stack (`interstack`)** | Native Rust (built-in) | Links HTTP routes ↔ clients, message queues, CLI/process spawns, and shared config keys across languages |
| **Generic fallback** | Native Rust | Conservative structural surface for other text/source files |

---

## What Pitlord Catches

Out of the box, `pitlord scan` runs **12 parallel deterministic analyzers** over your Arcana graph — no config required:

- **Architecture & coupling:** dependency pressure, dependency knots (strongly connected component cycles), dependency depth, unstable dependency direction, hub bottlenecks, transitive impact blast radius, boundary cohesion, boundary bypasses, symbol & cross-file intermediary bypasses.
- **Semantic safety:** swallowed errors (`try`/`except` or error handlers that drop failures silently) and unobserved async/fallible outcomes.
- **CI enforcement:** define explicit architectural rules with `pitlord check`, ratchet legacy debt with baselines, and run `pitlord docs` to catch documentation drift.

---

## Built for Coding Agents

Warlock Toolchain is designed to **augment** direct source reading and `ripgrep`, never replace them:

1. Use `lexicon find / show / refs / calls` to jump straight to semantic owners and callers (with automatic incremental refresh; pass `--no-refresh` to skip working-tree checks).
2. Use `arcana` (`arcana.query.v1` JSONL protocol or `arcana query`) when you need multi-hop impact, shortest call chains, or architectural communities.
3. Use `pitlord inspect / scan` before refactoring to see where the actual load-bearing boundaries and dependency knots sit.
4. Read the owning source files directly to verify and edit.

The release bundle ships [`skills/lexicon-arcana/SKILL.md`](skills/lexicon-arcana/SKILL.md), ready to drop into coding-agent skill directories.

Warlock v0.4.0 bundles include the local stdio server with 58 repository tools. [Configure Warlock MCP](docs/reference/warlock-mcp.md)

The Hermes plugin connects to this server and adds five workflow skills. [Hermes setup](integrations/hermes/README.md)

---

## How It Fits Together

```text
your working tree (Git or non-Git)
   │
   ▼  lexicon init / scan       (racy-stat direct scan, zero repo duplication)
.lexicon/                       content-addressed binary v2 facts + snapshots
   │
   ▼  arcana sync               (incremental overlays or packed rebuild)
.arcana/                        binary graph.arcana + repository.arcana
   │
   ├─► lexicon find / refs / calls   (instant one-hop lookups)
   ├─► arcana query / protocol       (multi-hop graph, impact, paths, agent JSONL)
   └─► pitlord inspect / scan / check (architecture diagnosis & CI policy gating)
```

Each layer is **deterministic**, **immutable**, and **independently usable** — `lexicon` works standalone without `arcana`, and `arcana`'s graph core works independently of `lexicon`. Add `.lexicon/` and `.arcana/` to `.gitignore`; commit `.lexiconignore` when sharing repo-specific exclusions.

---

## Development

```bash
# Build all workspace crates (lexicon, lexicon-cli, arcana, pitlord-*)
cargo build --release --locked --workspace

# Run the full Rust workspace test suite
cargo test --workspace --all-targets --locked

# Run combined build, test, and packaging workflow
python scripts/workflow.py test
```

---

## Documentation

- **Getting started:** [Installation](docs/reference/installation.md) · [Lexicon Reference](docs/reference/lexicon.md) · [Arcana Reference](docs/reference/arcana.md) · [Lexicon How-To](lexicon/docs/HOWTO.md) · [Arcana How-To](arcana/docs/HOWTO.md)
- **Component docs:** [Lexicon Docs](lexicon/docs/README.md) · [Lexicon Spec Contracts](lexicon/spec/README.md) · [Arcana Docs](arcana/docs/README.md) · [Lexicon → Arcana Contract](arcana/docs/LEXICON_CONTRACT.md)
- **Architecture & governance:** [Documentation Index](docs/INDEX.md) · [Component Architecture](docs/architecture/components.md) · [Analysis Stack](docs/architecture/analysis-stack.md) · [Architecture Decisions](docs/decisions/INDEX.md)

## License

Licensed under the [Apache License, Version 2.0](LICENSE.md). See [LICENSING.md](LICENSING.md) and [CONTRIBUTING.md](CONTRIBUTING.md).
