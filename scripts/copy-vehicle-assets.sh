#!/usr/bin/env bash
# Copies the vehicle and prop glb files that data/parts, data/vehicles and
# data/props reference into <out>/assets/..., keeping their repo paths
# (FATE-119). The clients
# no longer embed them: the web client fetches them relative to the page,
# and the native client reads them from assets/ next to the executable
# (or Contents/Resources on macOS).
#
#   scripts/copy-vehicle-assets.sh <out-dir>
set -euo pipefail
cd "$(dirname "$0")/.."

out=${1:?usage: copy-vehicle-assets.sh <out-dir>}
paths=$(grep -oh '"assets/vehicles/[^"]*\.glb"' data/parts/*.ron data/vehicles/*.ron data/props/*.ron \
  | tr -d '"' | sort -u)
[ -n "$paths" ] || { echo "no vehicle models referenced" >&2; exit 1; }
n=0
for p in $paths; do
  mkdir -p "$out/$(dirname "$p")"
  cp "$p" "$out/$p"
  n=$((n + 1))
done
echo "copied $n vehicle models into $out/assets ($(du -sh "$out/assets" | cut -f1))"
