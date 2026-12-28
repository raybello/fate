#!/usr/bin/env bash
# Copies the sim's geometry-only glbs (FATE-132, the wasm diet part 2) into
# <out>/assets/sim/<repo path>. The web build no longer embeds them;
# `crates/game/build.rs` writes them into fate-game's OUT_DIR/sim, and the web
# client fetches the ones a scene (or the save's garage) needs before it is
# built. Native builds keep embedding them.
#
#   scripts/copy-sim-models.sh <cargo profile dir> <out-dir>
#   e.g. scripts/copy-sim-models.sh target/wasm32-unknown-unknown/wasm-release dist/web
set -euo pipefail

profile=${1:?usage: copy-sim-models.sh <cargo profile dir> <out-dir>}
out=${2:?usage: copy-sim-models.sh <cargo profile dir> <out-dir>}
# The newest fate-game build script output (an older hash may linger).
sim=$(find "$profile/build" -type d -path '*fate-game*/out/sim' -print0 2>/dev/null \
  | xargs -0 ls -td 2>/dev/null | head -1 || true)
[ -n "$sim" ] && [ -d "$sim" ] || { echo "no fate-game sim models under $profile/build (build the client first)" >&2; exit 1; }
mkdir -p "$out/assets/sim"
cp -R "$sim/." "$out/assets/sim/"
n=$(find "$out/assets/sim" -name '*.glb' | wc -l | tr -d ' ')
echo "copied $n sim models into $out/assets/sim ($(du -sh "$out/assets/sim" | cut -f1))"
