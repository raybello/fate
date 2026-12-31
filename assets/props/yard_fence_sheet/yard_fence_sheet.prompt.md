# Corrugated fence panel (`yard_fence_sheet`)

Made for FATE-62 (the Scrapyard Brawl map) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: one straight section of rusted corrugated metal fence about four metres long, mismatched corrugated sheets bolted to two steel posts and two rails, faded paint and rust streaks, side view slightly angled, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 62; 1:1, 1 MP.
- GenCraft asset id `6ecab03d89ca4cd8` (job `3bbc2aa7-8f35-47cd-867f-89e9a8380ba9`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 6000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py fence yard_fence_sheet --fit 10 0.4 4`: fits it to the 10 m panel with flush ends, adds a box `COL_` and `ANCHOR_end_a` / `ANCHOR_end_b` at the joins. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
