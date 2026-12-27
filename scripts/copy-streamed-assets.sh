#!/usr/bin/env bash
# Copies the files the clients load on demand instead of compiling in
# (FATE-119) into <out>/assets/..., keeping their repo paths:
#
# - every vehicle, prop and weapon glb that data/parts, data/vehicles,
#   data/props and data/structures reference (FATE-98: assets/props;
#   FATE-49: assets/weapons);
# - every prefab model (`model: Some(("assets/props/...", node))`) in
#   data/prefabs (FATE-52: the camp's props), and the excavator's
#   (data/excavator.ron);
# - every enemy model in data/enemies (FATE-50: the Hollow drones);
# - every UI image marked `stream: true` in data/icons.ron (the title
#   backdrop);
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
models=$(grep -ohE '"assets/(vehicles|props|weapons|enemies)/[^"]*\.glb' data/parts/*.ron data/vehicles/*.ron data/props/*.ron \
  data/structures/*.ron data/prefabs/*.ron data/enemies/*.ron data/excavator.ron | tr -d '"' | sort -u)
[ -n "$models" ] || { echo "no vehicle models referenced" >&2; exit 1; }
ui=$(grep 'stream: true' data/icons.ron | sed -n 's/.*id: *"\([^"]*\)".*/assets\/ui\/\1.png/p')
vfx=$(ls assets/vfx/meteor-*.png assets/vfx/*.vfxgeo)
n=0
for p in $models $ui $vfx; do
  [ -f "$p" ] || { echo "missing $p" >&2; exit 1; }
  mkdir -p "$out/$(dirname "$p")"
  cp "$p" "$out/$p"
  n=$((n + 1))
done
echo "copied $n streamed files into $out/assets ($(du -sh "$out/assets" | cut -f1))"
