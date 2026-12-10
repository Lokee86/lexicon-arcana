---
name: arcana
description: Trace Arcana relationships, reachability, impact, and changes between graph snapshots.
---

# Arcana

Resolve a graph symbol or file before traversing. Carry the returned snapshot ID with numeric node IDs. Use incoming neighbors for callers, outgoing neighbors for targets, bounded paths for explanatory chains, and impact for transitive dependents.

Choose entry points and whether possible calls count before interpreting reachability or dead-symbol candidates. Report unresolved evidence and traversal scope. Compare two retained graphs with `warlock_arcana_diff`. Page through graph slices using the returned offset. Embeddings require an operator-configured endpoint and approval.
