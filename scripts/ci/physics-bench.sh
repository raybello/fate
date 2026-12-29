#!/usr/bin/env bash
# FATE-13 (one step of CI's linux-release job since FATE-145): bench.vehicles30
# (3,600 ticks) natively and as wasm32 under Node WASI, both checked against
# the golden hashes recorded on macOS arm64. Step timings go in the
# bench-results/ artefact; the 8 ms budget is the perf check's (FATE-20).
set -euo pipefail
mkdir -p bench-results
cargo run -p fate-sim --release --example vehicles30 -- \
  --label ci-linux --out bench-results/rapier-linux-x86_64.json \
  --check crates/sim/benches/vehicles30.hashes
rustup target add wasm32-wasip1
cargo build -p fate-sim --release --example vehicles30 --target wasm32-wasip1
node --no-warnings crates/tools/scripts/run_wasi.mjs \
  target/wasm32-wasip1/release/examples/vehicles30.wasm bench-results -- \
  --label ci-wasm32 --no-impact --out /out/rapier-wasm32-node.json \
  --write-hashes /out/wasm32.hashes
diff crates/sim/benches/vehicles30.hashes bench-results/wasm32.hashes
