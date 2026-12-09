# Contributing to the Warlock Toolchain

Issues, design proposals, documentation improvements, and pull requests are welcome.

## License

This repository is licensed under the [Apache License, Version 2.0](LICENSE.md). By submitting a pull request or other contribution for inclusion, you agree that your contribution is licensed under the Apache License 2.0 (Section 5 — inbound = outbound), with no separate CLA required.

## Verification before submitting a pull request

Run the Rust workspace tests and root repository verification checks:

```text
cargo test --workspace --all-targets --locked
python scripts/workflow.py test
```

See [Development documentation](docs/INDEX.md) and [Architecture verification](docs/development/architecture-verification.md) for documentation-coverage and Pitlord policy requirements.
