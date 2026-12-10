---
name: warlock
description: Use Lexicon, Arcana, and Pitlord for repository investigation and refactor review.
---

# Warlock

Start with `warlock_status` and use `warlock_help` with topic `manual` for setup. If the checkout needs an index, request `warlock_lexicon_init` and wait for approval. Verify that Lexicon and Arcana report matching snapshots.

Load Lexicon to find the semantic owner, Arcana to trace effects, or Pitlord diagnostics to interpret architecture evidence. For a refactor, record the starting snapshot, resolve affected symbols, and bound the graph impact. After edits, request a refresh and compare graph and policy results against that starting snapshot.

Load Pitlord policy when the goal is to create or maintain the project's rules. Verify conclusions against source. Hermes adds `mcp__warlock__` to the tool names.
