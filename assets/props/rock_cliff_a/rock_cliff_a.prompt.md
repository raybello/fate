# Cliff face (`rock_cliff_a`)

Made for FATE-128 (world dressing: ground cover and stray items of the open world) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-31.

## Concept (Codex image generation)

- Prompt: "Square 1024x1024. Game prop concept: a tall weathered rock cliff face section, a slab of layered sandstone and grey rock about twice as wide as it is deep, flat back, cracked ledges and overhangs on the front, with dry moss in the cracks, post-apocalyptic wasteland, stylized, full object, three-quarter view, centered, entire object in frame, plain flat solid saturated blue background, soft even studio lighting, no shadows, clean 3D render, no text."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

- The concept uses a saturated blue background so background removal keeps the grey rock and wood.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 4000 --tex 512`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py box rock_cliff_a --fit 8.0 0 6.0` (length, depth (0: in proportion), height in m): names the node, fits it, a `COL_` box hull over the whole model. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
