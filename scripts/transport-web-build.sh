#!/usr/bin/env bash
# Builds the browser transport probe (FATE-55) into dist/transport-probe and
# the dev server it talks to. scripts/transport-web.mjs then drives it in
# headless Chrome. Needs the wasm32 target and wasm-bindgen 0.2.131.
set -euo pipefail
out=${1:-dist/transport-probe}
cargo build --release -p fate-transport --example web_probe --target wasm32-unknown-unknown
cargo build --release -p fate-transport --bin fate-dev-server
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --out-dir "$out" \
  target/wasm32-unknown-unknown/release/examples/web_probe.wasm
cp crates/transport/web/ring.js crates/transport/web/net-worker.js crates/transport/web/probe.html "$out"/
echo "built $out"
