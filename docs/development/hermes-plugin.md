# Hermes Warlock Plugin

Parent index: [Development](INDEX.md)

## Purpose

Package the Warlock operations and workflow skills for stock Hermes and pin the source for community catalogue review.

## Overview

The [portable plugin](../../integrations/hermes/plugin.json) registers five skills and a stdio MCP connection. Its dependency-free launcher passes the active profile's checkout, data directory, and optional preset and embedding settings to the official Warlock v0.4.0 server. It checks the bundle marker and the executable version before starting the server. The [package manual](../../integrations/hermes/README.md) covers installation and workflow examples.

The 58 operations cover Lexicon indexing, watch control, semantic lookup, facts and consumers, Arcana graph queries, ingestion and embeddings, and Pitlord architecture diagnostics, policy review, and exports. The released server owns schemas, snapshot checks, operation execution, and form approval. `warlock_help` serves the manual, an exact tool schema, or any of the five skill guides.

## Catalogue submission

Publish the reviewed Warlock commit and generate an entry from its full SHA.

```sh
python scripts/hermes_catalog_entry.py <full-published-warlock-commit-sha> > warlock.yaml
```

Put that file at `plugin-catalog/warlock.yaml` in a PR to `NousResearch/hermes-agent`. Use the package manual's state and approval disclosures and include validation results in the PR description. The entry uses community tier and points to `integrations/hermes`. [Hermes catalogue admission rules](https://hermesagent.com/docs/developer-guide/plugins/catalog-submission)

## Verification

Use the Hermes 1.0.0 interpreter with its MCP extra. Set `WARLOCK_TEST_BUNDLE` to the verified extracted v0.4.0 archive for the test host. Set `WARLOCK_TEST_HERMES=1` to include package discovery and form approval in a disposable Hermes profile.

```sh
hermes plugins validate integrations/hermes --install-deps
python -m unittest discover -s tests -p test_hermes_warlock.py -v
```

The smoke suite checks pin rejection, all 58 tools and five skills, approved and declined index writes, aligned snapshots, policy reports, and artifact export. The CI matrix checks release hashes and runs the same suite on Windows and Linux x86-64, Apple Silicon, and Intel Mac.

## Code map

| Boundary | Implementation | Verification |
| --- | --- | --- |
| Portable MCP startup and version pin | [Launcher](../../integrations/hermes/launch.py), [MCP manifest](../../integrations/hermes/mcp.json) | [Released-bundle smoke suite](../../tests/test_hermes_warlock.py) |
| Catalogue source pin | [Entry generator](../../scripts/hermes_catalog_entry.py) | Hermes catalogue validator |
| Platform coverage | [Hermes plugin workflow](../../.github/workflows/hermes-plugin.yml) | [Release workflow](release-workflow.md) |

## Related docs

- [Package manual](../../integrations/hermes/README.md)
- [Warlock MCP reference](../reference/warlock-mcp.md)
- [Warlock tool manual](../../warlock-operations/MANUAL.md)

## Notes

Catalogue updates require a new PR with the reviewed source SHA. Update the launcher pin and CI archive hashes together when adopting a new Warlock release.
