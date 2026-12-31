# Wooden post-and-rail fence (`fence_wood`)

Made for FATE-128 (a lively open world: roadside and landmark props) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (Codex image generation)

- Prompt: "Square 1024x1024 game prop concept for a stylized realistic post-collapse open world. One straight section of weathered rural wooden post-and-rail fence, about four metres long and one metre tall. Exactly three upright timber posts (left end, middle, right end) and exactly three continuous horizontal rails spanning the full length at evenly spaced heights. Grey sun-bleached wood with a little moss, detailed grain, cracks and worn edges. Clean 3D render, slightly elevated three-quarter view, centered, full object including all post bottoms and rail ends in frame with clear margins. Plain flat light grey background, soft even studio lighting, no shadows, no ground detail, no other objects, no text."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 1500 --tex 512 --height 1.57`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py fence fence_wood`: names the node and adds `ANCHOR_end_a` and `ANCHOR_end_b` at the two flush ends and a `COL_` box hull over the whole panel. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.

It has no moving parts.
