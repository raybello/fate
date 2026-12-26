# Assets and Blender

Models live under `assets/` as glTF 2.0 binary (`.glb`). The layout and
naming rules are in `assets/README.md` in the repo; the essentials are here.
The full description of the pickup pipeline is in the
[asset pipeline spec](../specs/asset-pipeline.md).

![The split pickup, textured](../assets/img/fate-95/assembled.png)

## Naming rules for game-ready parts

| Element | Convention |
| --- | --- |
| Units and axes | Metres; right-handed, Y-up; vehicle forward −Z, right +X |
| Origin | On the ground, midway between the axles |
| Part nodes | `frame`, `bed`, `panel_<name>`, `wheel_<fl/fr/rl/rr>`, `hub_<corner>` |
| Collision hulls | Convex meshes named `COL_<part>[_n]`, children of their part, ≤ 64 vertices, ≤ 12 per vehicle |
| Joint anchors | Empties named `ANCHOR_<joint>`; local X is the hinge axis |
| Wheels | Centred on the hub, spin axis local X |
| Manifest | `<name>.ron` next to the glb, written by the script, never by hand |
| Tool | Blender 5.3, run headless |

```mermaid
flowchart LR
  src["assets/source/*.glb<br/>(originals, never edited)"] --> inv["inventory.py<br/>previews, pick a mesh"]
  src --> split["split_pickup.py + &lt;name&gt;.json<br/>parts, COL_, ANCHOR_"]
  split --> game["assets/vehicles/&lt;name&gt;/&lt;name&gt;.glb<br/>+ &lt;name&gt;.ron manifest"]
  game --> check["fate-tools asset-check"]
  game --> data["data/parts/*.ron (FATE-22)<br/>mass, stats, perk slots"]
  data --> sim["fate-sim assembly"]
```

## Running the scripts

All three scripts run headless with the shared Blender; nothing is
installed per worktree.

```sh
B=/Applications/Blender.app/Contents/MacOS/Blender

# 1. Previews of every mesh in a pack, plus assets/source/inventory.md
$B -b --factory-startup --python tools/blender/inventory.py -- \
   assets/source/source_engine_vehicles.glb assets/source

# 2. Split one vehicle (config in tools/blender/pickup.json)
$B -b --factory-startup --python tools/blender/split_pickup.py -- \
   assets/source/source_engine_vehicles.glb tools/blender/pickup.json assets/vehicles/pickup

# 3. Preview renders for the docs and the PR
$B -b --factory-startup --python tools/blender/preview_pickup.py -- \
   assets/vehicles/pickup/pickup.glb docs/assets/img/fate-95

# 4. Check, then regenerate the docs tables
cargo run -p fate-tools -- asset-check assets/vehicles/pickup/pickup.glb assets/vehicles/pickup/pickup.ron
cargo run -p fate-tools -- docs-gen
```

The first run of `inventory.py` takes about two minutes, because it writes
the PNGs at maximum compression. The outputs are byte-identical between runs
on the same Blender version.

## Processing another vehicle from the pack

1. Find the mesh in `assets/source/inventory.md` (the previews are numbered
   in the same order) and note its node name.
2. Copy `tools/blender/pickup.json` to `tools/blender/<name>.json` and set
   `source_node` and `length_m`.
3. Find the wheels. Import the pack in Blender (or use a short `-b --python`
   probe) and read each wheel's centre and radius in pack units. Put them in
   `wheel_search`. If the script stops with "no wheel pieces found", the
   cylinder misses: increase `tolerance` or `half_width` a little.
4. Adjust `regions` (metres in vehicle space, Blender axes: x right,
   y forward, z up). Run the split, then `preview_pickup.py`, and look at
   `parts.png` and `exploded.png`. Repeat until each panel holds what it should.
5. Run `asset-check`, add the generated tables to the docs (see
   `render_vehicle_asset` in `crates/tools/src/docs_gen.rs`), and add a
   CREDITS row for the derived file.

The output files take their name from the config file: `<name>.json` gives
`<name>.glb` and `<name>.ron`. Run the script from the repo root, so that the
manifest's `glb:` path is repo-relative.

## Licensing

Every third-party file needs a row in `assets/CREDITS.md`: path, title,
author, SPDX licence, source URL, date added, status and notes. A derived
file (split, retopologised or re-textured) gets its own row with the same
attribution and the note "modified from <original>".

| Licence | Allowed? |
| --- | --- |
| CC0 | Yes |
| CC-BY | Yes, with attribution in CREDITS.md and the in-game credits |
| CC-BY-NC, CC-BY-ND, unclear provenance | Prototype only; never in a public release |

FATE-96 adds `fate-tools credits-check`, which fails CI when a file under
`assets/` has no CREDITS row.
