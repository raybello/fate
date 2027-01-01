# Toppled steel water tower (`lm_water_tower`)

Made for FATE-128 (world landmarks, `data/landmarks.ron`) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-31.

## Concept (Codex image generation)

- Prompt: "Square 1024x1024. Game prop concept: a toppled steel water tower lying on its side on the ground, a large dented round rusted tank with its four lattice legs bent and broken, long object lying flat, stylized post-apocalyptic game prop, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text. Compose diagonally with the tank in the left foreground and the mangled cross-braced legs extending toward the upper right, clear margins on all sides."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 6000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py box lm_water_tower` (14 m long): names the node, fits it and adds a `COL_` box hull over the whole model. Origin at ground level in the middle of the footprint. No moving parts.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
