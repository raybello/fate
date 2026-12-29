#!/usr/bin/env bash
# FATE-13 (CI's physics-bench job): bench.vehicles30 (3,600 ticks) natively
# and as wasm32 under Node WASI, both checked against the golden hashes
# recorded on macOS arm64. Step timings go in the bench-results/ artefact;
# the 8 ms budget is the perf check's (FATE-20). Since FATE-159 the job may
# run on a self-hosted Mac or Linux runner: the native result is named for
# the platform it ran on.
set -euo pipefail
mkdir -p bench-results
os=$(uname -s | tr '[:upper:]' '[:lower:]')
arch=$(uname -m)
[ "$arch" = arm64 ] && arch=aarch64
cargo run -p fate-sim --release --example vehicles30 -- \
  --label "ci-$os" --out "bench-results/rapier-$os-$arch.json" \
  --check crates/sim/benches/vehicles30.hashes
rustup target add wasm32-wasip1
cargo build -p fate-sim --release --example vehicles30 --target wasm32-wasip1
node --no-warnings crates/tools/scripts/run_wasi.mjs \
  target/wasm32-wasip1/release/examples/vehicles30.wasm bench-results -- \
  --label ci-wasm32 --no-impact --out /out/rapier-wasm32-node.json \
  --write-hashes /out/wasm32.hashes
diff crates/sim/benches/vehicles30.hashes bench-results/wasm32.hashes
