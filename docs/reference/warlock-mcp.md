# Warlock MCP

Parent index: [Reference](INDEX.md)

## Purpose

Give local MCP clients the 58 Warlock operations for repository indexing, snapshot-bound queries, architecture diagnostics, and policy review.

## Overview

`warlock-mcp` serves the linked Warlock Rust operations over stdio using MCP `2025-11-25`. It registers the same names and schemas as native Mercury. Call `warlock_help` for the manual, five skill guides, or an exact tool schema. [Warlock manual](../../warlock-operations/MANUAL.md) · [MCP stdio](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)

## Install and configure

Use the executable under `bin/` in a combined Warlock bundle that includes MCP. Build it from source with `cargo build --locked -p warlock-mcp`. Set `--bundle` to an extracted matching bundle to supply language adapters and the Arcana executable for consumer registration.

Example configuration for clients using `mcpServers`.

```json
{
  "mcpServers": {
    "warlock": {
      "command": "/opt/warlock/bin/warlock-mcp",
      "args": [
        "--repo", "/work/service",
        "--data-dir", "/home/operator/.local/state/warlock-service",
        "--bundle", "/opt/warlock"
      ]
    }
  }
}
```

Select one absolute checkout and a separate absolute data directory with an existing parent. Open a second connection for a second checkout. The server creates the artifact store when an approved export needs it. `warlock_status` reports setup and snapshot state. Optional `--consumer-presets` and `--embedding-endpoint` come from operator configuration.

## Approvals and outputs

Index writes, exports, changes to policies and baselines, Clippy, embeddings, and consumer or watcher effects require confirmation. The server sends a form request for the actual operation and checkout. Clients without form support receive `approval_required` for those calls. Approval expires after 60 seconds. Cancellation before dispatch leaves the operation unapplied. [Form elicitation](https://modelcontextprotocol.io/specification/2025-11-25/client/elicitation)

Tool results carry structured JSON and an equivalent text block. A Pitlord evaluation can return `passed: false` with findings. Execution failures carry `isError: true` and a stable error code. For large results, use paging or a saved report. Artifact handles resolve under the selected data directory.

## Code map

| Boundary | Implementation | Verification |
| --- | --- | --- |
| MCP lifecycle, discovery, and consent | [Stdio server](../../warlock-mcp/src/main.rs) | [Wire fixture](../../warlock-mcp/tests/stdio.rs) |
| Shared schemas, snapshots, and execution | [Operations library](../../warlock-operations/src/lib.rs) | [Native workflow fixture](../../warlock-operations/tests/workflow.rs) |

## Related docs

- [Warlock manual](../../warlock-operations/MANUAL.md)
- [Install a bundle](installation.md)
- [Release workflow](../development/release-workflow.md)

## Notes

Native and stdio hosts share the tool catalog and generated repository state. The server treats stdout as the protocol stream. Startup and diagnostics go to stderr.
