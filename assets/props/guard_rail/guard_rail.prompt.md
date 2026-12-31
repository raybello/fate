# Guard rail segment (`guard_rail`)

Made for FATE-128 (open-world roadside props and small rocks) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (Codex image generation)

- Prompt: "Game prop concept: a straight four metre section of galvanised steel W-beam highway guard rail on two short steel posts, slightly rusted and dented, side view slightly angled, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 4000 --tex 512`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py fence guard_rail` (4 x 0.35 x 0.8 m): fits it to the 4 m segment with flush ends, adds a `COL_` box hull and `ANCHOR_end_a` / `ANCHOR_end_b` where segments join. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
