# Two stacked car shells (`yard_shell_stack2`)

Made for FATE-62 (the Scrapyard Brawl map) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: a stack of two crushed rusted car shells from a scrapyard, flattened car bodies with no wheels or glass piled one on top of the other slightly offset, faded red and green paint with heavy rust, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 62; 1:1, 1 MP.
- GenCraft asset id `39cf7ab61ded4265` (job `d8261325-61e4-42a7-8159-5a15d6a043cc`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 10000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py static yard_shell_stack2 --fit 5.0 2.2 2.1`: names the node, fits it to the footprint and adds one `COL_` convex hull (at most 64 vertices) for cover. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
