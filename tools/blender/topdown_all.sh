#!/usr/bin/env bash
# Renders the top-down damage silhouette and part-regions mask of every
# vehicle the HUD shows (the art pickup, the ten fleet vehicles and the
# crane) into assets/ui/vehicle_topdown_<id>.png, _regions.png and
# _regions.ron, with tools/blender/topdown_vehicle.py.
#
#   tools/blender/topdown_all.sh [path/to/Blender]
set -euo pipefail
cd "$(dirname "$0")/../.."
blender=${1:-/Applications/Blender.app/Contents/MacOS/Blender}
for id in pickup ambulance armoured_car armoured_van box_truck cab_truck city_bus \
  crane_k51 panel_van police_sedan sedan semi_tractor; do
  "$blender" -b --factory-startup --python tools/blender/topdown_vehicle.py -- \
    "assets/vehicles/$id/$id.glb" assets/ui "vehicle_topdown_$id" 2>&1 | grep -E "^wrote|Error" || true
done
