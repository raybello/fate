#!/usr/bin/env bash
# Copies the files the clients load on demand instead of compiling in
# (FATE-119) into <out>/assets/..., keeping their repo paths:
#
# - every glb that any file under data/ references (`"assets/....glb"`):
#   vehicles, props, weapons, prefab models, enemies. FATE-134: this is
#   derived, so a new feature's models need no line here. A reference to a
#   file that does not exist yet (a placeholder) is reported and skipped;
# - every UI image marked `stream: true` in data/icons.ron (the title
#   backdrop);
# - the HUD's damage-silhouette masks, assets/ui/vehicle_topdown_*_regions.png
#   (FATE-138: the HUD fetches the current vehicle's; their colour tables
#   stay compiled in);
# - the meteor-strike's baked textures, assets/vfx/meteor-*.png (FATE-37:
#   painting them took over a second);
# - every ported effect's geometry, assets/vfx/*.vfxgeo (the wasm diet: it
#   was 2.7 MB of the wasm's embedded data).
#
# The web client fetches them relative to the page; the native client reads
# them from assets/ next to the executable (or Contents/Resources on macOS).
#
#   scripts/copy-streamed-assets.sh <out-dir>
set -euo pipefail
cd "$(dirname "$0")/.."

out=${1:?usage: copy-streamed-assets.sh <out-dir>}
models=""
for p in $(grep -rohE '"assets/[^"]+\.glb' data | tr -d '"' | sort -u); do
  if [ -f "$p" ]; then
    models="$models $p"
  else
    echo "skipped $p: referenced in data/ but not in the repo yet" >&2
  fi
done
[ -n "$models" ] || { echo "no models referenced" >&2; exit 1; }
ui=$(grep 'stream: true' data/icons.ron | sed -n 's/.*id: *"\([^"]*\)".*/assets\/ui\/\1.png/p')
silhouettes=$(ls assets/ui/vehicle_topdown_*_regions.png)
vfx=$(ls assets/vfx/meteor-*.png assets/vfx/*.vfxgeo)
n=0
for p in $models $ui $silhouettes $vfx; do
  [ -f "$p" ] || { echo "missing $p" >&2; exit 1; }
  mkdir -p "$out/$(dirname "$p")"
  cp "$p" "$out/$p"
  n=$((n + 1))
done
echo "copied $n streamed files into $out/assets ($(du -sh "$out/assets" | cut -f1))"
