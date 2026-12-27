# assets/

Game art lives here (the owner's rule), as glTF 2.0 binary (`.glb`). Git treats
`*.glb`, `*.png` and `*.blend` as binary (see `.gitattributes`).

## Layout

| Path | What goes there |
| --- | --- |
| `assets/source/` | Originals exactly as received or authored: third-party downloads and `.blend` masters. Never edited in place. |
| `assets/source/previews/` | Preview renders of source files (`tools/blender/inventory.py`); not shipped. |
| `assets/source/inventory.md` | Table of every mesh in the vehicle pack, generated with the previews. |
| `assets/vehicles/<name>/` | Game-ready, part-level vehicles: `<name>.glb` and its `<name>.ron` manifest, written by `tools/blender/split_pickup.py` (the pickup, FATE-95) or `tools/blender/split_vehicle.py` from `tools/blender/vehicles/<name>.toml` (the other 16 pack meshes, FATE-108). |
| `assets/CREDITS.md` | Source, author and licence for every third-party file. |
| `assets/ORIGINAL.md` | Globs covering in-house work. `fate-tools credits-check` (FATE-96) fails CI when a file is in neither file. |

Game-ready exports derived from the originals (split per part, with collision
and anchors) go in `assets/vehicles/`. The scripts under `tools/blender/` make
them; never edit an export by hand. See `docs/specs/asset-pipeline.md` and
`docs/specs/vehicle-assets.md`.

## Rules for game-ready models

These follow conventions page 05:

- Units are metres. Space is right-handed and Y-up, like glTF. Vehicle forward
  is −Z and right is +X.
- Collision hulls are convex meshes named `COL_<part>[_n]`.
- Joint anchors are empties named `ANCHOR_<joint>`, with local X as the hinge
  axis.
- Wheels are centred on the hub.
- Blender 5.3 is used headless for conversions.

## Adding an asset

1. Put the original in `assets/source/`.
2. Add a row to `assets/CREDITS.md` with the licence and status. A file without
   a row will fail the credits check once FATE-96 lands.
3. Mention the asset in the PR description.

## Contents

- `source/source_engine_vehicles.glb`: 17 textured vehicles, CC-BY-4.0, by
  Leafia dev. Cleared with attribution; see `CREDITS.md`.
- `vehicles/pickup/pickup.glb`: the utility pickup from that pack, split into
  16 part nodes with 12 hulls and 34 anchors, 3,219 triangles (FATE-95).
