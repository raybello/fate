# Fallen road sign (`stray_sign_fallen`)

Made for FATE-128 (world dressing: stray items of the open world) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-31.

## Concept (Codex image generation)

- Prompt: "Game prop concept: a bent rectangular steel road sign fallen over on its snapped post, lying almost flat, faded green panel with blank surface, rust and bullet dents, post-apocalyptic wasteland, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text. Square 1024x1024."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 1500 --tex 512`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py visual stray_sign_fallen --fit 2.2 0 0.35` (length, depth (0: in proportion), height in m): names the node, fits it, no `COL_` node (a vehicle rolls over or through it; the game gives it no collider). Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
