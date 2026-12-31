# Scrap pile, large (`yard_pile_large`)

Made for FATE-62 (the Scrapyard Brawl map) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: a large mountain of scrap metal twice a person's height, crushed car panels, rusted beams, engine blocks, pipes and wheel rims piled in a broad mound, rust and grime, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 62; 1:1, 1 MP.
- GenCraft asset id `b87d88a6b7b84351` (job `5d5b350b-b8c1-4e85-8239-16a3cfad4188`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 14000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py static yard_pile_large --fit 9 9 4`: names the node, fits it to the footprint and adds one `COL_` convex hull (at most 64 vertices) for cover. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
