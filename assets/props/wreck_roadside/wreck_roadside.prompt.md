# Burnt-out roadside wreck (`wreck_roadside`)

Made for FATE-128 (open-world roadside props and small rocks) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (Codex image generation)

- Prompt: "Game prop concept: a burnt-out abandoned car shell by a road, blackened scorched rusted body with no glass and no wheels sitting on its axles, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 4000 --tex 512`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py box wreck_roadside` (4.5 x 1.8 x 1.4 m): names the node, fits it and adds a `COL_` box hull over the whole model. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
