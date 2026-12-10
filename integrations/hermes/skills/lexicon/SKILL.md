---
name: lexicon
description: Find semantic owners, declarations, references, and direct callers with Lexicon.
---

# Lexicon

Use `warlock_lexicon_find` with the smallest query, language, kind, or path scope that identifies the declaration. Include locals when needed. Carry the returned snapshot and qualified selector into `warlock_lexicon_show`, `warlock_lexicon_refs`, or `warlock_lexicon_calls`.

Open the owning source span to verify behavior and surface unresolved evidence. If the working tree changed, request `warlock_lexicon_scan` before relying on a newer snapshot. Use `warlock_lexicon_doctor` for adapter or state problems and request a fact export for evidence beyond the bounded lookup.
