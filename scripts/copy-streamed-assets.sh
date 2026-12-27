#!/usr/bin/env bash
# Copies the files the clients load on demand instead of compiling in
# (FATE-119) into <out>/assets/..., keeping their repo paths:
#
# - every vehicle and prop glb that data/parts, data/vehicles and data/props
#   reference;
# - every UI image marked `stream: true` in data/icons.ron (the title
#   backdrop);
# - the meteor-strike's baked textures, assets/vfx/meteor-*.png (FATE-37:
#   painting them took over a second).
#
# The web client fetches them relative to the page; the native client reads
# them from assets/ next to the executable (or Contents/Resources on macOS).
#
#   scripts/copy-streamed-assets.sh <out-dir>
set -euo pipefail
cd "$(dirname "$0")/.."

out=${1:?usage: copy-streamed-assets.sh <out-dir>}
models=$(grep -oh '"assets/vehicles/[^"]*\.glb"' data/parts/*.ron data/vehicles/*.ron data/props/*.ron \
  | tr -d '"' | sort -u)
[ -n "$models" ] || { echo "no vehicle models referenced" >&2; exit 1; }
ui=$(grep 'stream: true' data/icons.ron | sed -n 's/.*id: *"\([^"]*\)".*/assets\/ui\/\1.png/p')
vfx=$(ls assets/vfx/meteor-*.png)
n=0
for p in $models $ui $vfx; do
  [ -f "$p" ] || { echo "missing $p" >&2; exit 1; }
  mkdir -p "$out/$(dirname "$p")"
  cp "$p" "$out/$p"
  n=$((n + 1))
done
echo "copied $n streamed files into $out/assets ($(du -sh "$out/assets" | cut -f1))"
