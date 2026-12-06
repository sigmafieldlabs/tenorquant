# Contributing to TenorQuant

Thank you for your interest in improving TenorQuant. This guide explains how to develop, verify,
and propose changes.

## Before you start

- For bug reports and feature requests, open an issue using one of the templates.
- For larger changes (a new pricing model, market convention, or public API), open an issue to
  align on the mathematical and convention specification before writing code.
- Everyone taking part is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Development setup

You need Rust 1.88 or later, Python 3.11 or later, and Node.js 22 or later.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <the version in Cargo.lock> --locked
python3 -m venv .venv
.venv/bin/pip install maturin pytest jsonschema
```

To run the independent QuantLib 1.44 reference checks, install
`scripts/reference/requirements.txt` into `.venv`.

## Checks

Run `scripts/test.sh` before opening a pull request. It runs four stages — `lint`, `rust`,
`python`, and `js` — and prints a summary at the end; pass stage names to run a subset, as in
`scripts/test.sh lint rust`.

```sh
# Lint, schema & README consistency
cargo fmt --all --check
cargo clippy --workspace --exclude tenorquant-py --all-targets --all-features -- -D warnings
cargo clippy --workspace --exclude tenorquant-py --target wasm32-unknown-unknown --no-default-features -- -D warnings
cargo run -p tenorquant-codegen -- --check
.venv/bin/python scripts/check_schemas.py
.venv/bin/python scripts/check_docs.py --public-only
.venv/bin/python scripts/check-consistency.py --run-examples

# Rust tests, benchmarks, fuzz smoke tests & rustdoc
cargo test --workspace --exclude tenorquant-py --all-features
cargo test --workspace --exclude tenorquant-py --no-default-features
cargo bench --workspace --exclude tenorquant-py --no-run --all-features
cargo test --manifest-path fuzz/Cargo.toml
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude tenorquant-py --no-deps --all-features

# Python
cd bindings/python && maturin develop --release && cd ../.. && .venv/bin/pytest bindings/python/tests

# JavaScript, TypeScript & WebAssembly runtime
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER="$PWD/bindings/wasm/test-runner.sh" \
  cargo test -p tenorquant-wasm --target wasm32-unknown-unknown
bash bindings/wasm/build.sh
node --test bindings/wasm/test/*.test.mjs
npx --yes -p typescript@5.9.3 tsc -p bindings/wasm/test
```

CI runs the same checks, plus cross-platform Rust tests on Linux, macOS, and Windows, MSRV (`1.88`)
verification, all 22 QuantLib 1.44 / independent Python `--check` generators, Pyodide wheel build
and execution, and dependency licence/advisory auditing via `cargo deny check`.

## Independent reference fixtures

Every numerical method and market convention is validated against QuantLib 1.44 or an independent
Python implementation under `scripts/reference/`:

```sh
.venv/bin/pip install -r scripts/reference/requirements.txt
.venv/bin/python scripts/reference/rates_conventions.py --check
.venv/bin/python scripts/reference/hybrids_p7.py --check
```

Regenerate a fixture only when adding a test case or updating a cited convention, and keep
`crates/tenorquant-api/data/reference/` identical to `data/reference/`.

## Pull requests

- Keep each pull request focused on one cohesive change, with native and WebAssembly tests.
- Respect workspace lints: `unsafe_code = "forbid"`, no `.unwrap()` / `.expect()` / `panic!` /
  `todo!`, and complete rustdoc on all public items.
- Update `CHANGELOG.md` under `## [Unreleased]` for any user-facing change.
- New models or market conventions require an independent validation fixture and a method section in
  `docs/methods/`.
- Every code block in `README.md`, `bindings/python/README.md`, and `bindings/wasm/README.md` must
  fit within 80 columns and execute in its respective test suite; `scripts/check-consistency.py`
  verifies that every Rust program in `README.md` matches a file in `crates/tenorquant/examples/`.
- Public APIs follow Semantic Versioning.

## Licence

By contributing, you agree that your contributions are licensed under the terms of both the MIT
Licence and the Apache Licence, Version 2.0, as described in [README.md](README.md#contributing-and-licence).
