#!/usr/bin/env bash
# Use as CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER for wasm-bindgen tests.
set -euo pipefail
module=$1
shift
exec wasm-bindgen-test-runner "$module" "$@"
