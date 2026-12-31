#!/usr/bin/env bash
# Builds the browser client into dist/web (FATE-17):
#   1. cargo build -p fate-client-web for wasm32 (wasm-release profile);
#   2. wasm-bindgen --target web, with the CLI version Cargo.lock pins, through
#      scripts/wasm-bindgen.sh (no name section; the named copy alongside);
#   3. wasm-opt -Oz when it is installed (optional);
#   4. copies crates/client-web/web/index.html;
#   5. builds the online lobby's own wasm module (scripts/lobby-build.sh);
#   6. packs the streamed assets into fate.pak (scripts/build-pak.sh).
#
# Usage: scripts/web-build.sh [--dev | --threads]
#   --dev     use the faster `release` profile instead of wasm-release
#   --threads build the full client with the pinned WASM threads toolchain
#   env OUT=dir           output directory (default dist/web)
#   env WASM_BINDGEN=path wasm-bindgen CLI to use (default: the one on PATH)
#   env SKIP_WASM_OPT=1   keep the linker output for matched profiling builds
#   env FEATURES=list     extra cargo features (`perf`: the profiling build
#                         that scripts/perf-web.mjs --measures reads; never ship it)
#
# Serve the result with scripts/devserve.py, which sends the COOP/COEP
# headers that cross-origin isolation (and wasm threads, FATE-18) need.
set -euo pipefail
cd "$(dirname "$0")/.."

out=${OUT:-dist/web}
profile=wasm-release
[ "${1:-}" = "--dev" ] && profile=release

want=$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/version = |"/, ""); print; exit }' Cargo.lock)
wb=${WASM_BINDGEN:-wasm-bindgen}
have=$("$wb" --version 2>/dev/null | awk '{print $2}') || true
if [ "$have" != "$want" ]; then
  echo "error: wasm-bindgen CLI is '${have:-missing}', Cargo.lock pins $want." >&2
  echo "Install the shared one with: cargo install wasm-bindgen-cli --version $want --locked" >&2
  echo "or point WASM_BINDGEN at a matching binary." >&2
  exit 1
fi

if [ "${1:-}" = "--threads" ]; then
  shared="-C link-arg=--shared-memory -C link-arg=--max-memory=1073741824 -C link-arg=--import-memory"
  shared+=" -C link-arg=--export=__wasm_init_tls -C link-arg=--export=__tls_size"
  shared+=" -C link-arg=--export=__tls_align -C link-arg=--export=__tls_base"
  CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-C target-feature=+atomics,+bulk-memory,+mutable-globals,+simd128 $shared" \
    cargo "+${NIGHTLY:-nightly-2026-08-21}" build -p fate-client-web --target wasm32-unknown-unknown \
    --profile "$profile" --features "threads${FEATURES:+,$FEATURES}" -Z build-std=panic_abort,std
else
  cargo build -p fate-client-web --target wasm32-unknown-unknown --profile "$profile" ${FEATURES:+--features "$FEATURES"}
fi
module_dir="${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile"
mkdir -p "$out"
WASM_BINDGEN="$wb" scripts/wasm-bindgen.sh \
  "$module_dir/fate_client_web.wasm" "$out"

wasm="$out/fate_client_web_bg.wasm"
if [ "${1:-}" != "--threads" ] && [ "${SKIP_WASM_OPT:-0}" != 1 ] && command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt -Oz --enable-simd --enable-bulk-memory --enable-nontrapping-float-to-int \
    --enable-sign-ext --enable-mutable-globals "$wasm" -o "$wasm.opt" && mv "$wasm.opt" "$wasm"
  # wasm-opt renumbers functions, so the named copy no longer matches.
  rm -f "$out/fate_client_web_bg.names.wasm"
fi
cp crates/client-web/web/index.html crates/client-web/web/coi.js crates/client-web/web/coi-sw.js \
  crates/client-web/web/account.js "$out/"
# The network worker for joining a server (FATE-55, FATE-57).
cp crates/transport/web/ring.js crates/transport/web/net-worker.js "$out/"
WASM_BINDGEN="$wb" scripts/lobby-build.sh "$out" "$profile"
scripts/build-pak.sh web "$module_dir" "$out"

raw=$(wc -c <"$wasm" | tr -d ' ')
gz=$(gzip -9 -c "$wasm" | wc -c | tr -d ' ')
printf 'built %s: wasm %.2f MB, %.2f MB gzip\n' "$out" \
  "$(echo "$raw / 1048576" | bc -l)" "$(echo "$gz / 1048576" | bc -l)"
