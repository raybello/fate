# Assets and Blender

Models live under `assets/` as glTF 2.0 binary (`.glb`). The layout and
naming rules are in `assets/README.md` in the repo; the essentials are here.
The full description of the pickup pipeline is in the
[asset pipeline spec](../specs/asset-pipeline.md). The other 16 pack meshes
go through the config-driven splitter described in the
[vehicle assets spec](../specs/vehicle-assets.md), and the
[vehicle gallery](../reference/vehicles.md) shows every result.

![The split pickup, textured](../assets/img/fate-95/assembled.png)

## Naming rules for game-ready parts

| Element | Convention |
| --- | --- |
| Units and axes | Metres; right-handed, Y-up; vehicle forward −Z, right +X |
| Origin | On the ground, midway between the first and last axle |
| Part nodes | `frame`, `bed`, `body[_<name>]`, `panel_<name>`, `armour_<name>`, `chunk_<n>`, `wheel_<axle><side>`, `hub_<axle><side>` |
| Wheel names | Axle `f`, `m` or `r` (front to back) and side `l` or `r`: `wheel_fl`, `wheel_mr`, `wheel_rr` |
| Collision hulls | Convex meshes named `COL_<part>[_n]`, children of their part, ≤ 64 vertices, ≤ 16 per vehicle |
| Joint anchors | Empties named `ANCHOR_<joint>`; local X is the hinge axis |
| Wheels | Centred on the hub, spin axis local X |
| Manifest | `<name>.ron` next to the glb, written by the script, never by hand |
| Tool | Blender 5.3, run headless |

```mermaid
flowchart LR
  src["assets/source/*.glb<br/>(originals, never edited)"] --> inv["inventory.py<br/>previews, pick a mesh"]
  src --> split["split_vehicle.py + vehicles/&lt;id&gt;.toml<br/>(pickup: split_pickup.py)<br/>parts, COL_, ANCHOR_"]
  split --> game["assets/vehicles/&lt;name&gt;/&lt;name&gt;.glb<br/>+ &lt;name&gt;.ron manifest"]
  game --> opt["fate-tools mesh-opt<br/>(mandatory, FATE-127)"]
  opt --> check["fate-tools asset-check"]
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

# 4. Optimise the meshes (mandatory: asset-check fails without it), check,
#    then regenerate the docs tables
cargo run --release -p fate-tools -- mesh-opt assets/vehicles/pickup/pickup.glb
cargo run -p fate-tools -- asset-check assets/vehicles/pickup/pickup.glb assets/vehicles/pickup/pickup.ron
cargo run -p fate-tools -- docs-gen
```

The first run of `inventory.py` takes about two minutes, because it writes
the PNGs at maximum compression. The outputs are byte-identical between runs
on the same Blender version.

## Re-splitting the pack vehicles

Every pack mesh except the pickup has a config in `tools/blender/vehicles/`.
One command re-splits them and redraws their gallery previews:

```sh
tools/blender/split_all.sh              # all of them, about 15 minutes
tools/blender/split_all.sh sedan bus    # just these ids
cargo run --release -p fate-tools -- mesh-opt --all
cargo run -p fate-tools -- asset-check --all           # add --pak-sizes for the download
cargo run -p fate-tools -- docs-gen
```

`BLENDER=/path/to/blender` overrides the binary. Re-running gives
byte-identical glb, RON and JPEG files, before `mesh-opt`; `mesh-opt` is
deterministic too, and a no-op on a file it has already optimised.

## Mesh optimisation (mandatory)

Every model under `assets/vehicles`, `assets/props`, `assets/enemies` and
`assets/weapons` goes through `fate-tools mesh-opt` before it is committed
(FATE-127, [mesh optimisation](../specs/mesh-optimisation.md)). It replaces
the manual Blender decimation step: it simplifies only a model over its
class's triangle budget (`data/asset_budgets.ron`), orders every render
mesh for the vertex cache, overdraw and vertex fetch, and stores normals
and UVs compactly. It then gives every render mesh its LOD chain
([`data/model_lods.ron`](../specs/mesh-optimisation.md#lod-chains)), so do not
model LODs by hand. It works per node and copies the node tree, `COL_*`
hulls, `ANCHOR_*` empties, materials and textures unchanged. `asset-check
--all` (CI) fails on a render mesh that has not been through it, or whose
LODs were built from other rules than the file has now, and prints each model's triangles, vertices, ACMR, size, node counts and LODs. It also
fails on any glb under `assets/` outside those four folders (the Blender
sources in `assets/source/` aside): such a model has no class, so no LOD
chain, and the review would never see it. Put a new kind of model in one of
the folders, or add its folder to `MODEL_DIRS` with a class.

The review ends with the totals: triangles at each level over every model,
and the glbs' size with and without the LOD chains. `--pak-sizes` adds the
download, each glb packed as `fate.pak` packs it (zstd 19, about a minute
more). On 31 December 2026, over 71 models:

| | Without LOD chains | With |
| --- | --- | --- |
| Triangles drawn, every model at one level | 490,994 (full) | 323,647 (LOD1), 178,189 (LOD2), 84,900 (LOD3) |
| glb files | 53.49 MB | 57.16 MB (+6.9 %) |
| Download, `fate.pak` | 47.98 MB | 49.68 MB (+3.5 %) |

With the 18 structures at their far version and every other model at its
LOD3, the total is 54,730. The optimised files still import into Blender 5.3 with the same meshes,
empties, triangles and UV layers.

## Materials: metal and roughness (the material step)

The game's lit shader reads a material's base colour texture and its
scalar `metallicFactor` and `roughnessFactor`. It does not sample the
metal-roughness or normal textures. The Codex + TRELLIS.2 pipeline writes
its models with both factors left at glTF's default of 1 and the real values
in a packed texture (blue: metal, green: roughness, red: occlusion). So in
the game every such model was **fully metallic**: its diffuse light,
`albedo × (1 − metal)`, was zero. Rocks, rust, wood, the landmark parts and
the stray items rendered near black, while the Blender preview, which
samples the texture, looked right.

`fate-tools mesh-opt` now ends with the material step
(`crates/tools/src/material_bake.rs`). Each material that has a
metal-roughness texture gets:

$$
\text{roughness} = f_r \cdot \overline{G}, \qquad
\text{metallic} = \min\left(f_m \cdot \overline{B},\ m_{max}\right)
$$

- $\overline{G}$ and $\overline{B}$ are the texture's mean green and blue (0 to 1).
- $f_r$ and $f_m$ are the factors the file had (1 when absent).
- $m_{max}$ is `mesh_opt.max_texture_metallic` in `data/asset_budgets.ron` (0.15): TRELLIS.2 paints metal onto rust, stone and wood.

Then the **albedo lift**: the TRELLIS.2 base colours are about half as bright
as the stone, rust and wood they show (a mean luminance of about 0.08 in
linear light, where grey rock is about 0.2). A base colour image whose mean
luminance $\bar{L}$ (linear light) is under `min_base_albedo` (0.18) is
scaled in linear light by

$$
k = \min\left(\frac{0.18}{\bar{L}},\ k_{max}\right), \qquad k_{max} = \texttt{max\_albedo\_lift} = 2.5
$$

each channel clamped to 1, and re-encoded as JPEG quality 85, as the pipeline
writes them. An image that several materials share is lifted once. Every
other buffer view (geometry, LOD lists, the other textures) keeps its bytes;
the binary chunk is repacked around the new image.

`extras.fate_material` records the version, both means and the lift, so a
second run changes nothing. Materials without that texture (the vehicle pack's, which
set their own factors) are left alone, as are textures, meshes, nodes,
`COL_*` and `ANCHOR_*`. `asset-check` fails on a material with a
metal-roughness texture that has not been through the step.

**Worked example:** `rock_boulder` had no factors, so it was read as metallic
1. Its texture's mean blue is 0.47 and mean green 0.88, so it bakes to
metallic $\min(0.47, 0.15) = 0.15$ and roughness 0.88. Its base colour's
mean luminance was under $0.18 / 2.5 = 0.072$, so it got the full lift of 2.5.

On 31 December 2026 the step changed 72 models: every TRELLIS.2 prop, two
enemies and the crane. 34 materials had a texture mean metal over 0.15 and
were capped. The lift raised 73 of the 79 TRELLIS.2 base colours, 34 of them by
the full 2.5. The models grew from 173.1 to 176.7 MB (+2.1 %) from the
re-encoded images. On 1 January 2027 it ran over the 16 landmark models from
slice 2 (gas station, overpass, water tower, radio mast, plane crash and the
ruins), which had gone in before the step. The four TRELLIS.2 models of slice 3 (the upright tanker and boxcar, the
bent track and the cargo spill) went through it when slice 3 merged main.

Each sheet shows noon and dusk. The top row is before the step, the middle row with the metal and roughness bake, the bottom row with the albedo lift as well. The
pickup (vehicle pack, no metal-roughness texture) is the control and does
not change. From `fate-client-native --dressing-capture <dir> --dressing-materials before|after|lift`.

![A cliff face and a rock slab](../assets/img/world/fate-128-materials-cliff.jpg)

![A boulder](../assets/img/world/fate-128-materials-boulder.jpg)

![A stray drum](../assets/img/world/fate-128-materials-strays.jpg)

![The roadside wreck](../assets/img/world/fate-128-materials-wreck.jpg)

![The pickup, unchanged](../assets/img/world/fate-128-materials-pickup.jpg)

Frame time, native release, headless 1280 × 720, mean of 60 frames including
the readback. Only uniforms change, so frame time should not move. The
boulder's first frames include loading.

| View | Time | Before (ms) | Metal bake (ms) | With lift (ms) |
| --- | --- | --- | --- | --- |
| boulder | noon | 40.36 | 40.19 | 34.19 |
| boulder | dusk | 16.01 | 18.94 | 14.32 |
| cliff | noon | 26.81 | 19.78 | 17.92 |
| cliff | dusk | 17.50 | 15.12 | 15.60 |
| strays | noon | 21.19 | 18.25 | 17.20 |
| strays | dusk | 16.49 | 15.21 | 14.29 |
| wreck | noon | 21.93 | 16.18 | 16.46 |
| wreck | dusk | 24.48 | 14.82 | 16.16 |
| pickup | noon | 15.69 | 17.52 | 20.03 |
| pickup | dusk | 15.46 | 13.65 | 14.66 |

Still open:

- The engine draws no normal maps.

## Processing another vehicle

1. Find the mesh in `assets/source/inventory.md` (the previews are numbered
   in the same order) and note its node name.
2. Copy a config of the same kind from `tools/blender/vehicles/` (the keys
   are listed in `tools/blender/vehicles/README.md`). Set `id`, `node`,
   `kind`, and `length_m` or `scale`.
3. Find the wheels. Use a short `-b --python` probe to list the connected
   pieces that are round in Y–Z, and read each axle's `y`, `z` and tyre
   `radius` in pack units. Set `centre_x` to the middle of the track. If the
   script stops with "no wheel pieces", the cylinder misses: raise
   `tolerance` or lower `inner`. If a wheel picks up a step or a mirror,
   set `outer`.
4. Add `[[rule]]` boxes for the panels (metres in vehicle space, Blender
   axes: x right, y forward, z up). If the body skin is one big piece, set
   `split_large_piece_m` so it is labelled face by face, and add `[[cut]]`
   planes at the panel seams. Run `split_all.sh <id>` and look at
   `docs/assets/img/vehicles/<id>/exploded.jpg`. Repeat until each panel holds
   what it should.
5. Run `mesh-opt`, `asset-check --all` and `docs-gen` (the gallery picks the new vehicle
   up by itself), and add a CREDITS row for the derived file.

Run the scripts from the repo root, so that the manifest's `glb:` path is
repo-relative.

## Licensing

Every third-party file needs a credits row: path, title, author, SPDX
licence, source URL, date added, status and notes. Since FATE-134 each row is
a one-line `<name>.credit.md` file beside the asset it credits, and
`assets/CREDITS.md` is assembled from them (`fate-tools credits-gen`, the
clients' build scripts and the desktop package); it is not committed. A derived
file (split, retopologised or re-textured) gets its own row with the same
attribution and the note "modified from <original>".

| Licence | Allowed? |
| --- | --- |
| CC0 | Yes |
| CC-BY | Yes, with attribution in CREDITS.md and the in-game credits |
| CC-BY-NC, CC-BY-ND, unclear provenance | Prototype only; never in a public release |

Status is one of `cleared`, `prototype-only` or `replace-before-release`.
Only `cleared` assets may ship in a public build. The vehicle pack is
`cleared`: the owner decided to commit it with its CC-BY credit, and that
decision is recorded in its row.

### Adding an asset

1. Put the file under `assets/` in the folder for its kind (see
   `assets/README.md`). Keep third-party originals unchanged in
   `assets/source/`.
2. **Third-party, or derived from third-party** (a split, render or
   re-texture): add a `<name>.credit.md` file beside it holding one table
   row with eight cells: backticked path or glob, title, author, SPDX licence
   id, source link, date added, status and notes. A derived file says what it
   was made from. CC-BY needs an attribution paragraph under
   `## Attribution text` in `assets/CREDITS.base.md` for the credits screen.
3. **Made in-house** (generated textures, manifests, prompts, docs): make
   sure a glob in `assets/ORIGINAL.md` covers it, or add a bullet with the
   glob.
4. Run `cargo run -p fate-tools -- credits-check`. It runs in the CI lint
   job and fails when:
    - a file under `assets/` (except `assets/source/previews/`) matches no
      CREDITS row and no ORIGINAL glob;
    - a CREDITS path or ORIGINAL glob matches no file (a stale entry);
    - a row with a restricted licence (NC, ND, or unknown provenance) is
      marked `cleared`;
    - a row is malformed (wrong cell count, unknown status, no backticked
      path).

```mermaid
flowchart LR
  file["new file under assets/"] --> q{"made by us?"}
  q -- yes --> orig["assets/ORIGINAL.md<br/>glob"]
  q -- no, or derived --> cred["name.credit.md beside it<br/>row (+ attribution in CREDITS.base.md)"]
  orig & cred --> check["fate-tools credits-check<br/>(CI lint)"]
  cred --> screen["in-game credits screen<br/>(fate_core::credits)"]
```

The in-game credits screen (FATE-38) reads the same file:
`fate_core::credits::parse_credits` returns the rows with their status, and
`parse_original` returns the in-house globs.
