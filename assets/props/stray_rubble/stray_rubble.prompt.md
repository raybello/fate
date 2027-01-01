# Rubble and rebar pile (`stray_rubble`)

Made for FATE-128 (world dressing: stray items of the open world) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-31.

## Concept (Codex image generation)

- Prompt: "Square 1024x1024. Game prop concept: a low pile of broken grey concrete rubble chunks with bent rusty rebar rods sticking out, dust and small stones, post-apocalyptic wasteland, stylized, full object, three-quarter view, centered, entire object in frame, plain flat solid saturated blue background, soft even studio lighting, no shadows, clean 3D render, no text."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

- The concept uses a saturated blue background: on the usual light grey, background removal took the grey concrete and stones away with the background.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 3000 --tex 512`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py box stray_rubble --fit 2.4 0 1.0` (length, depth (0: in proportion), height in m): names the node, fits it, a `COL_` box hull over the whole model. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
