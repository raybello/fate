# Open-world props: impostors, small rocks and roadside props

FATE-128. These assets dress the open world: impostor cards for the far
trees, small scatter rocks, and the props along its roads. The scatter,
instancing and impostor drawing belong to the foliage systems
([World: foliage and props](../architecture/world.md#foliage-and-props-fate-128)).
This page covers the assets themselves.

## Tree impostors

Far trees are drawn as cards that show one of eight views of the tree.
`tools/blender/bake_impostor.py` renders the views in Blender from the
tree's committed glb and writes three files beside it in
`assets/props/<id>/`:

| File | What it holds |
| --- | --- |
| `<id>.impostor.png` | the colour atlas: 8 views of 512 px in a 4 × 2 grid (2048 × 1024), RGBA. The colour is the unlit base colour (no baked sun or shadow), so the game lights the card like the tree. Alpha is the silhouette, for the cutout. |
| `<id>.impostor_normal.png` | the normal atlas, laid out the same way: each pixel's normal in its view's camera frame (x right, y up, z toward the camera), stored as $(\mathbf n + 1)/2$ |
| `<id>.impostor.ron` | `fate_game::impostor::ImpostorDef`: views, grid, pixels and metres per view, where the trunk base is (`base_v`), the tree's height and reach |

View $k$ looks at the tree from yaw $\psi_k = 2\pi k / 8$ about +Y, starting
at the front (+Z) and turning counter-clockwise seen from above. Each view
is an orthographic square of `view_m` metres, centred on the trunk. The
client picks the nearest view for a camera at yaw $\psi$:

$$
k = \left\lfloor \frac{8\,(\psi \bmod 2\pi)}{2\pi} + \tfrac12 \right\rfloor \bmod 8
$$

`ImpostorDef::view_for` computes this, and `ImpostorDef::cell` gives the
view's place in the atlas. **Worked example:** a camera 100° round from the
front gives $8 \cdot 100/360 + 0.5 = 2.72$, so view 2 (90°), the third cell
of the top row.

![The pine's colour atlas: eight views around it](../assets/img/world/fate-128-impostor-pine.jpg)

| Tree | Height | View | Base |
| --- | --- | --- | --- |
| `tree_birch` | 10.99 m | 11.43 m | 0.019 |
| `tree_pine` | 13.71 m | 14.26 m | 0.014 |
| `tree_willow` | 9.96 m | 10.46 m | 0.024 |
| `tree_dead` | 7.98 m | 8.30 m | 0.019 |
| `tree_juniper` | 4.96 m | 5.16 m | 0.019 |
| `tree_birch_young` | 6.77 m | 7.04 m | 0.016 |
| `tree_juniper_low` | 2.70 m | 8.47 m | 0.311 |
| `tree_oak` | 11.99 m | 13.97 m | 0.071 |
| `tree_pinyon` | 5.89 m | 6.32 m | 0.017 |
| `tree_spruce` | 15.44 m | 16.06 m | 0.015 |

A view is square, so a low, wide tree (`tree_juniper_low`) sits low in a
cell with sky above it (`base_v` says where its base is).

The renderer has no alpha cutout yet; the foliage work adds it for
impostors and grass. Trees that land later get their atlases from the same
script:

```text
Blender -b --factory-startup --python tools/blender/bake_impostor.py -- \
    assets/props/<id>/<id>.glb assets/props/<id> <id>
```

## Small rocks

These are two rocks per biome, 0.4 to 0.8 m across, 600 triangles each, with
no collider. They are scatter only. Decimating a TRELLIS rock shell straight
to 600 triangles tears holes in it, so `tools/blender/bake_lowpoly.py`
works from a 30,000-triangle mesh instead:

1. It voxel-remeshes that mesh into one closed surface.
2. It decimates the closed surface to 600 triangles and unwraps it.
3. It bakes the original's colour onto a 512 px texture.

| Id | Biome | Largest side |
| --- | --- | --- |
| `rock_small_granite_a`, `rock_small_granite_b` | rocky hills (grey granite) | 0.7 m, 0.55 m |
| `rock_small_mossy_a`, `rock_small_mossy_b` | plains (mossy) | 0.65 m, 0.8 m |
| `rock_small_sandstone_a`, `rock_small_sandstone_b` | mesa (ochre sandstone) | 0.75 m, 0.5 m |

## Roadside props

Each roadside prop is static: one render node with a `COL_` box hull, up to
4,000 triangles, 512 px textures and a mesh-opt LOD chain. Its origin is at
ground level in the middle of its footprint.

| Id | What | Size (m) | Notes |
| --- | --- | --- | --- |
| `road_sign` | a rusted triangular warning sign on a post | 2.5 tall | |
| `guard_rail` | a galvanised W-beam guard rail segment on two posts | 4 × 0.35 × 0.8 | ends flush, `ANCHOR_end_a` and `ANCHOR_end_b` at x = ∓2 m where segments join |
| `concrete_barrier` | a Jersey barrier | 2 × 0.6 × 0.81 | |
| `wreck_roadside` | a burnt-out car shell, one node, not breakable | 4.5 × 1.8 × 1.4 | |
| `power_pylon` | a lattice transmission pylon | 18 tall, 10.6 across the arms | |

![The small rocks and roadside props](../assets/img/world/fate-128-roadside-props.jpg)

## Outposts and fences (FATE-128)

The outposts at the open world's points of interest and the fences along its
plains roads ([Roadside props](../architecture/world.md#roadside-props-and-ambient-life-fate-128)
places them). They are static like the roadside props, with 512 px textures
and mesh-opt LOD chains, and none has a moving part.

| Id | What | Size (m) | Triangles | LODs (triangles, deviation mm) | GLB |
| --- | --- | --- | --- | --- | --- |
| `shack_abandoned` | a plank shack with a rusted lean-to roof, a boarded window and barrels | 6.8 × 6.4 × 5 | 5,998 | 4734 (20), 3233 (113), 1806 (120) | 488 KB |
| `outpost_tower` | a rusted steel lookout tower with a plank platform, a roof and a ladder | 3.1 × 3.1 × 7 | 5,000 | 3768 (20), 2607 (49), 1520 (95) | 419 KB |
| `fence_wood` | a weathered post-and-rail fence segment, `ANCHOR_end_a` and `ANCHOR_end_b` at x = ∓2 m | 4 × 0.26 × 1.57 | 1,499 | 749 (13), 323 (32), 158 (83) | 153 KB |

![The shack, the lookout tower and the fence](../assets/img/world/fate-128-alive-models.jpg)

Codex made the three concepts. `tools/blender/split_yard.py box` (the shack
and the tower) and `fence` (the fence) added the `COL_` boxes and anchors.

## How they were made

The rocks and props come from the owner's concept → TRELLIS.2 → Blender
pipeline (the asset-3d skill). Codex made nine of the eleven concepts. The
first two granite rocks came from GenCraft while Codex was out of its image
quota. Each asset's `*.prompt.md` records which generator made it, the
prompt and the settings. `tools/blender/split_yard.py` fitted the props to
their sizes and added the collision boxes and anchors, then
`fate-tools mesh-opt` built every LOD chain.
