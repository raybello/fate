#!/usr/bin/env bash
# Builds the FATE-18 threading/SIMD spike into dist/web: four variants of the
# benchmark module plus threads.html and bench-worker.js.
#
#   st-nosimd  stable, single thread, no SIMD128
#   st-simd    stable, single thread, SIMD128 (what the main build ships)
#   mt-nosimd  pinned nightly, +atomics (wasm threads), no SIMD128
#   mt-simd    pinned nightly, +atomics, SIMD128 (the optional threaded build)
#
# Usage: scripts/web-build-bench.sh [variant ...]   (default: all four)
#   env OUT=dir           output directory (default dist/web, or dist/web/o-s
#                         when OPT=s)
#   env OPT=3|s           opt-level (default 3). The shipping wasm-release
#                         profile uses "s", which turns off LLVM's loop
#                         vectoriser, so SIMD128 only pays off at 3 (ADR 0003).
#   env NIGHTLY=toolchain nightly for the threaded variants
#                         (default: nightly-2026-08-21, pinned by ADR 0003)
#
# The threaded variants need nightly because they rebuild std with atomics
# (-Z build-std); stable cannot (see docs/adr/0003-web-threads.md). Serve with
# scripts/devserve.py and open /threads.html.
set -euo pipefail
cd "$(dirname "$0")/.."

opt=${OPT:-3}
default_out=dist/web; [ "$opt" = 3 ] || default_out=dist/web/o-$opt
out=${OUT:-$default_out}
nightly=${NIGHTLY:-nightly-2026-08-21}
variants=("$@")
[ ${#variants[@]} -gt 0 ] || variants=(st-nosimd st-simd mt-nosimd mt-simd)

want=$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/version = |"/, ""); print; exit }' Cargo.lock)
have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}') || true
[ "$have" = "$want" ] || { echo "error: wasm-bindgen CLI is '${have:-missing}', Cargo.lock pins $want (see docs/guides/building.md)" >&2; exit 1; }

# A shared, imported memory (1 GiB max) and the TLS exports wasm-bindgen's
# thread support needs; rustc does not add them for wasm32-unknown-unknown.
shared="-C link-arg=--shared-memory -C link-arg=--max-memory=1073741824 -C link-arg=--import-memory"
shared+=" -C link-arg=--export=__wasm_init_tls -C link-arg=--export=__tls_size"
shared+=" -C link-arg=--export=__tls_align -C link-arg=--export=__tls_base"
common=(-p fate-client-web --target wasm32-unknown-unknown --no-default-features --profile wasm-release)
for v in "${variants[@]}"; do
  case $v in
    st-nosimd) tc=+1.100.1; feats=(); flags="-C target-feature=-simd128" ;;
    st-simd)   tc=+1.100.1; feats=(); flags="-C target-feature=+simd128" ;;
    mt-nosimd) tc=+$nightly; feats=(--features threads -Z build-std=panic_abort,std)
               flags="-C target-feature=+atomics,+bulk-memory,+mutable-globals,-simd128 $shared" ;;
    mt-simd)   tc=+$nightly; feats=(--features threads -Z build-std=panic_abort,std)
               flags="-C target-feature=+atomics,+bulk-memory,+mutable-globals,+simd128 $shared" ;;
    *) echo "unknown variant $v" >&2; exit 2 ;;
  esac
  echo "== $v (opt-level $opt, $tc, ${flags%% -C link-arg*})"
  # One target dir per variant: RUSTFLAGS and toolchains differ, and sharing
  # one would rebuild everything on every switch. Under BENCH_TARGET_ROOT
  # (default target/): CI puts them in the runner's temp dir, so the nightly
  # build-std output (about 1.7 GB) never enters the cached target/ (FATE-145).
  # ${feats[@]+...}: macOS's bash 3.2 calls an empty array unbound under
  # set -u (the self-hosted Macs run this since FATE-159).
  CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="$flags" CARGO_PROFILE_WASM_RELEASE_OPT_LEVEL="$opt" \
    cargo "$tc" build "${common[@]}" ${feats[@]+"${feats[@]}"} --target-dir "${BENCH_TARGET_ROOT:-target}/bench-$v-o$opt" 2>&1 \
    | grep -v -e 'lints.cargo' -e 'cargo-lints' -e 'generated 1 warning' -e '^$' || true
  wasm="${BENCH_TARGET_ROOT:-target}/bench-$v-o$opt/wasm32-unknown-unknown/wasm-release/fate_client_web.wasm"
  [ -f "$wasm" ] || { echo "build of $v failed" >&2; exit 1; }
  rm -rf "$out/bench/$v"
  wasm-bindgen --target web --no-typescript --out-dir "$out/bench/$v" "$wasm"
  printf '   %s (opt %s): %s KB raw, %s KB gzip\n' "$v" "$opt" "$(( $(wc -c <"$out/bench/$v/fate_client_web_bg.wasm") / 1024 ))" \
    "$(( $(gzip -9 -c "$out/bench/$v/fate_client_web_bg.wasm" | wc -c) / 1024 ))"
done
cp crates/client-web/web/threads.html crates/client-web/web/bench-worker.js \
  crates/client-web/web/coi.js crates/client-web/web/coi-sw.js "$out/"
echo "built $out/threads.html"
