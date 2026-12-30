# Three stacked car shells (`yard_shell_stack3`)

Made for FATE-62 (the Scrapyard Brawl map) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: a tall stack of three crushed rusted car shells from a scrapyard, flattened car bodies with no wheels or glass piled on top of each other, mismatched faded paint with heavy rust and grime, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 62; 1:1, 1 MP.
- GenCraft asset id `9c2d8f209bfa4e0d` (job `1f90f269-e2b5-459b-b0b7-66185d70be1a`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 12000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py static yard_shell_stack3 --fit 5.0 2.2 3.2`: names the node, fits it to the footprint and adds one `COL_` convex hull (at most 64 vertices) for cover. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
