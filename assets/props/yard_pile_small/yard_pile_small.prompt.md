# Scrap pile, small (`yard_pile_small`)

Made for FATE-62 (the Scrapyard Brawl map) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: a small heap of scrap metal, rusted pipes, bent sheet metal, a hubcap and car parts in a low mound about knee high, rust and grime, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 62; 1:1, 1 MP.
- GenCraft asset id `18ee6dc3fded45ee` (job `f4fd405d-93c6-4b78-8269-112dece7d721`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 6000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py static yard_pile_small --fit 3 3 1.3`: names the node, fits it to the footprint and adds one `COL_` convex hull (at most 64 vertices) for cover. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
