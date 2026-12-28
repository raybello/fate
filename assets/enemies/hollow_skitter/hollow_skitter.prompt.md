# Hollow Skitter (`hollow_skitter`)

Made for FATE-50 part 2 (the Hollow drones) through the owner's GenCraft → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-27.

## Concept (GenCraft, MiniMax H3)

- Prompt: "Game enemy concept: a corrupted ground crawler drone called a skitter, low armoured round body made of rusted car parts with a sickly green-black glowing core on top and small pincer mandibles at the front, four long jointed spider legs spread wide with clear gaps between the legs and the body, stylized alien tech, full body, three-quarter view from slightly above, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 50; 1:1, 1 MP. GenCraft drew six legs, which the gait uses.
- GenCraft asset id `3d1bf9a536b840e1` (job `6525acb0-6d23-4389-ac79-7c37aaee8365`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on (134 s, 43.3 MB raw;
the raw output is not committed).

## Optimised (Blender, `optimize_glb.py`)

`--tris 12000 --tex 1024 --height 0.9`: one joined mesh, 1024 px JPEG q85 textures.

## Split into moving parts (`tools/blender/split_hollow.py skitter`)

Scaled to 0.75 m tall, the origin at the body's centre 0.6 m above the feet (the drone's sim
position, its ball's centre). The legs are clustered by angle around the body (they join through
the body's skirt, so they are not separate pieces of the mesh); the hip is the top of each leg's
band nearest the body.

| Node | Parent | Pivot (glTF, m) | Swing axis, limits | Lift axis, limits | Triangles |
| --- | --- | --- | --- | --- | --- |
| `body` | – | (0, 0, 0) | fixed | – | 4,708 |
| `leg_l1` | `body` | (−0.273, −0.214, −0.287) | up, ±20° | (−0.725, 0, 0.689), 0–15° | 1,187 |
| `leg_l2` | `body` | (−0.413, −0.186, 0.021) | up, ±20° | (0.052, 0, 0.999), 0–15° | 1,101 |
| `leg_l3` | `body` | (−0.145, −0.182, 0.390) | up, ±20° | (0.937, 0, 0.349), 0–15° | 1,284 |
| `leg_r1` | `body` | (0.268, −0.229, −0.293) | up, ±20° | (−0.738, 0, −0.675), 0–15° | 1,179 |
| `leg_r2` | `body` | (0.403, −0.155, 0.071) | up, ±20° | (0.174, 0, −0.985), 0–15° | 879 |
| `leg_r3` | `body` | (0.198, −0.200, 0.371) | up, ±20° | (0.882, 0, −0.471), 0–15° | 1,662 |

`COL_core` is a 60-vertex hull of the body. Anchors: `ANCHOR_leg_*` at the hips and
`ANCHOR_mandible` at the front. The model faces −z.
