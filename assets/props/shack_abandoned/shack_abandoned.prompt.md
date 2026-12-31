# Abandoned roadside shack (`shack_abandoned`)

Made for FATE-128 (a lively open world: roadside and landmark props) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (Codex image generation)

- Prompt: "Game prop concept for a stylized realistic post-collapse open world: a small abandoned roadside shack, weathered wooden plank walls, a rusted corrugated metal lean-to roof, one boarded window and a closed plank door, a few scrap barrels against one wall, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text. Square 1024x1024."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 6000 --tex 512 --height 5.0`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py box shack_abandoned`: names the node, fits it and adds a `COL_` box hull over the whole model. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.

It has no moving parts.
