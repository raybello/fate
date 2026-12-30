#!/usr/bin/env bash
# Packs the files the clients load on demand (FATE-119) into fate.pak
# (FATE-65; docs/specs/asset-pack.md). `fate_pak::build::streamed` picks
# them from data/, so a new model needs no line here (FATE-134).
#
#   scripts/build-pak.sh web <cargo profile dir> <out-dir>
#       fate.pak (the index) and its content-hashed volumes, fate-vol.*.pak,
#       next to the wasm. Also packs the sim's geometry-only glbs (FATE-132),
#       which crates/game/build.rs wrote during the client's build, e.g. in
#       target/wasm32-unknown-unknown/wasm-release.
#   scripts/build-pak.sh desktop <out-dir>
#       one fate.pak, for the executable's folder (Contents/Resources on
#       macOS). Native builds embed the sim's models.
set -euo pipefail
usage="usage: build-pak.sh web <cargo profile dir> <out-dir> | desktop <out-dir>"
kind=${1:?$usage}
case "$kind" in
web)
  profile=${2:?$usage}
  out=${3:?$usage}
  # The newest fate-game build script output (an older hash may linger).
  sim=$(find "$profile/build" -type d -path '*fate-game*/out/sim' -print0 2>/dev/null \
    | xargs -0 ls -td 2>/dev/null | head -1 || true)
  [ -n "$sim" ] && [ -d "$sim" ] || { echo "no fate-game sim models under $profile/build (build the client first)" >&2; exit 1; }
  # Small volumes: a host without range requests sends a whole one for an
  # entry, and 1 MiB ones delayed the menu by 0.3 s (asset-pack.md).
  set -- --volume-kib 256 --sim "$sim"
  ;;
desktop)
  out=${2:?$usage}
  set --
  ;;
*)
  echo "$usage" >&2
  exit 2
  ;;
esac
root=$(cd "$(dirname "$0")/.." && pwd)
cargo run --release --quiet --manifest-path "$root/Cargo.toml" -p fate-pak --features build -- "$out" "$@"
