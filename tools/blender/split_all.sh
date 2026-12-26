#!/usr/bin/env bash
# Re-split every pack vehicle and redraw its gallery previews (FATE-108).
#
#   tools/blender/split_all.sh            # every tools/blender/vehicles/*.toml
#   tools/blender/split_all.sh sedan bus  # just these ids
#
# Run from the repo root. BLENDER overrides the Blender binary (default: the
# macOS app bundle). Outputs are deterministic: re-running rewrites the same
# bytes (see docs/specs/vehicle-assets.md).
set -euo pipefail
BLENDER=${BLENDER:-/Applications/Blender.app/Contents/MacOS/Blender}
SRC=assets/source/source_engine_vehicles.glb
pickup=0
if [ $# -gt 0 ]; then
  ids=("$@")
else
  pickup=1
  ids=()
  for f in tools/blender/vehicles/*.toml; do ids+=("$(basename "$f" .toml)"); done
fi
for id in "${ids[@]}"; do
  "$BLENDER" -b --factory-startup --python tools/blender/split_vehicle.py -- \
    "$SRC" "tools/blender/vehicles/$id.toml" "assets/vehicles/$id" 2>&1 | grep -E "^SPLIT|Error|Traceback" || true
  test -f "assets/vehicles/$id/$id.glb"
  "$BLENDER" -b --factory-startup --python tools/blender/preview_vehicle.py -- \
    "assets/vehicles/$id/$id.glb" "docs/assets/img/vehicles/$id" 2>&1 | grep -E "^PREVIEW|Error|Traceback" || true
done
# The pickup is split by split_pickup.py (FATE-95); only its gallery renders
# are redrawn here.
if [ "$pickup" = 1 ]; then
  "$BLENDER" -b --factory-startup --python tools/blender/preview_vehicle.py -- \
    assets/vehicles/pickup/pickup.glb docs/assets/img/vehicles/pickup 2>&1 | grep -E "^PREVIEW|Error|Traceback" || true
fi
