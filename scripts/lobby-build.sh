#!/usr/bin/env bash
# Builds the browser lobby (crates/lobby-web, FATE-60) into the web build's
# folder: fate_lobby_web.js, fate_lobby_web_bg.wasm and the named copy. The
# page loads it only for online play, so the client's wasm, and its size
# budget, leave the SpacetimeDB SDK out.
#
#   scripts/lobby-build.sh [out-dir] [profile]     (default dist/web wasm-release)
#   env WASM_BINDGEN=path  wasm-bindgen CLI to use (default: the one on PATH)
#
# A cargo command of its own, so nothing the SDK asks of a shared crate
# reaches the client's build.
set -euo pipefail
cd "$(dirname "$0")/.."

out=${1:-dist/web}
profile=${2:-wasm-release}
mkdir -p "$out"
cargo build -p fate-lobby-web --target wasm32-unknown-unknown --profile "$profile"
scripts/wasm-bindgen.sh \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/fate_lobby_web.wasm" "$out"
