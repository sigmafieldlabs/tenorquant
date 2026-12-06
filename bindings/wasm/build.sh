#!/usr/bin/env bash
# Build the JavaScript and TypeScript package into bindings/wasm/pkg.
set -euo pipefail
cd "$(dirname "$0")/../.."

out=bindings/wasm/pkg
cargo build -p tenorquant-wasm --target wasm32-unknown-unknown --profile wasm-release
rm -rf "$out"
wasm-bindgen --target web --out-dir "$out" --out-name tenorquant --remove-name-section \
  target/wasm32-unknown-unknown/wasm-release/tenorquant_wasm.wasm
cp bindings/wasm/package.json \
   bindings/wasm/types.d.ts \
   bindings/wasm/js/shared.js \
   bindings/wasm/js/index.js \
   bindings/wasm/js/node.js \
   bindings/wasm/js/index.d.ts \
   bindings/wasm/worker.js \
   bindings/wasm/client.js \
   bindings/wasm/client.d.ts \
   LICENSE-MIT \
   LICENSE-APACHE \
   "$out"/
if [ -f bindings/wasm/README.md ]; then
  cp bindings/wasm/README.md "$out"/
fi
{ printf '/// <reference lib="esnext.disposable" />\n'; cat "$out/tenorquant.d.ts"; } > "$out/tenorquant.d.ts.tmp"
mv "$out/tenorquant.d.ts.tmp" "$out/tenorquant.d.ts"
echo "Built $out ($(wc -c < "$out/tenorquant_bg.wasm") bytes of WebAssembly)"
