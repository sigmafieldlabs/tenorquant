#!/usr/bin/env bash
# Runs the checks that CI runs, across Rust, Python, and JavaScript/WebAssembly.
#
#   scripts/test.sh                  every stage
#   scripts/test.sh lint rust        only the stages named: lint, rust, python, js, guides
#
# Every stage runs even when an earlier one fails, and a summary is printed at the end.

set -uo pipefail
cd "$(dirname "$0")/.." || exit 1
root=$(pwd)

if [ $# -eq 0 ]; then
  stages=(lint rust python js guides)
else
  stages=("$@")
fi

results=()
failed=0

run() {
  printf '\n\033[1m$ %s\033[0m\n' "$*"
  if ! "$@"; then
    stage_ok=0
    return 1
  fi
}

missing() {
  printf '\n\033[31mmissing:\033[0m %s\n' "$1"
  stage_ok=0
}

venv_python() {
  if [ ! -x .venv/bin/python ]; then
    local python=${PYTHON:-python3}
    if ! "$python" -c 'import sys; sys.exit(sys.version_info < (3, 11))' 2>/dev/null; then
      missing "Python 3.11 or later (set PYTHON to its path)"
      return 1
    fi
    "$python" -m venv .venv || return 1
  fi
  if ! .venv/bin/python -c 'import pytest, jsonschema' 2>/dev/null; then
    .venv/bin/python -m pip install --quiet --disable-pip-version-check maturin pytest jsonschema
  fi
}

stage_lint() {
  venv_python || return
  run cargo fmt --all --check
  run cargo clippy --workspace --exclude tenorquant-py --all-targets --all-features -- -D warnings
  run cargo clippy --workspace --exclude tenorquant-py --target wasm32-unknown-unknown --no-default-features -- -D warnings
  run cargo run --quiet -p tenorquant-codegen -- --check
  run .venv/bin/python scripts/check_schemas.py
  run .venv/bin/python scripts/check_docs.py --public-only
  run .venv/bin/python scripts/reference_docs.py --check
  run .venv/bin/python scripts/check-consistency.py --run-examples
}

stage_rust() {
  run cargo test --workspace --exclude tenorquant-py --all-features
  run cargo test --workspace --exclude tenorquant-py --no-default-features
  run cargo test --manifest-path fuzz/Cargo.toml
  RUSTDOCFLAGS="-D warnings" run cargo doc --workspace --no-deps --exclude tenorquant-py --all-features
}

stage_python() {
  venv_python || return
  if command -v maturin >/dev/null 2>&1 || [ -x .venv/bin/maturin ]; then
    (cd bindings/python && VIRTUAL_ENV="$root/.venv" PATH="$root/.venv/bin:$PATH" \
      run maturin develop --release --quiet) || stage_ok=0
  else
    PYO3_PYTHON="$root/.venv/bin/python" run cargo rustc -p tenorquant-py \
      --features pyo3/extension-module -- -C link-arg=-undefined -C link-arg=dynamic_lookup
    mkdir -p "$root/.venv/lib/python3.12/site-packages/tenorquant"
    cp "$root/target/debug/libtenorquant.dylib" \
      "$root/.venv/lib/python3.12/site-packages/tenorquant/tenorquant.cpython-312-darwin.so"
    cp "$root/bindings/python/tenorquant/__init__.py" \
      "$root/bindings/python/tenorquant/_types.py" \
      "$root/bindings/python/tenorquant/bridge.py" \
      "$root/.venv/lib/python3.12/site-packages/tenorquant/"
  fi
  run .venv/bin/python -m pytest --quiet bindings/python/tests
}

stage_js() {
  local wanted
  wanted=$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/version = |"/, ""); print }' Cargo.lock)
  if ! rustup target list --installed 2>/dev/null | grep -q '^wasm32-unknown-unknown$'; then
    missing "the WebAssembly target: rustup target add wasm32-unknown-unknown"
    return
  fi
  if [ "$(wasm-bindgen --version 2>/dev/null)" != "wasm-bindgen $wanted" ]; then
    missing "wasm-bindgen $wanted: cargo install wasm-bindgen-cli --version $wanted --locked"
    return
  fi
  if ! node -e 'process.exit(Number(process.versions.node.split(".")[0]) < 22 ? 1 : 0)' 2>/dev/null; then
    missing "Node 22 or later"
    return
  fi
  CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER="$root/bindings/wasm/test-runner.sh" \
    run cargo test -p tenorquant-wasm --target wasm32-unknown-unknown
  run bash bindings/wasm/build.sh
  local size
  size=$(gzip -9 -c bindings/wasm/pkg/tenorquant_bg.wasm | wc -c | tr -d ' ')
  echo "The engine is $size bytes gzipped (budget 2.5 MiB)"
  run test "$size" -le 2621440
  run node --test bindings/wasm/test/*.test.mjs
  if [ -x "$root/../SigmaField/node_modules/.bin/tsc" ]; then
    run "$root/../SigmaField/node_modules/.bin/tsc" -p bindings/wasm/test
  else
    run npx --yes -p typescript@5.9.3 tsc -p bindings/wasm/test
  fi
}

stage_guides() {
  venv_python || return
  run .venv/bin/python scripts/guides.py --python "$root/.venv/bin/python"
}

for stage in "${stages[@]}"; do
  stage_ok=1
  case "$stage" in
    lint) stage_lint ;;
    rust) stage_rust ;;
    python) stage_python ;;
    js) stage_js ;;
    guides) stage_guides ;;
    *) printf 'unknown stage: %s (expected: lint, rust, python, js, guides)\n' "$stage" >&2; exit 2 ;;
  esac
  if [ "$stage_ok" -eq 1 ]; then
    results+=("PASS  $stage")
  else
    results+=("FAIL  $stage")
    failed=1
  fi
done

printf '\n=== Summary ===\n'
for line in "${results[@]}"; do
  printf '  %s\n' "$line"
done
exit "$failed"
