#!/usr/bin/env bash
# Builds the WebAssembly module and generates JS bindings:
#   web/pkg/          ES module for browsers (used by web/rustaco.js)
#   target/pkg-node/  CommonJS module for Node tests
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build -p rustaco-wasm --target wasm32-unknown-unknown --release
WASM=target/wasm32-unknown-unknown/release/rustaco_wasm.wasm

wasm-bindgen --target web --out-dir web/pkg "$WASM"
wasm-bindgen --target nodejs --out-dir target/pkg-node "$WASM"
echo "built: web/pkg and target/pkg-node"
