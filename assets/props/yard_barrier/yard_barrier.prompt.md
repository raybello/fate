# Low barrier (`yard_barrier`)

Made for FATE-62 (the Scrapyard Brawl map) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: a low rusted steel road barrier block, a long heavy riveted steel box about knee high with sloped sides, yellow and black hazard stripes faded and chipped, rust streaks, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 62; 1:1, 1 MP.
- GenCraft asset id `8f1407eca14e4c2c` (job `065b95d3-ce6a-4ee2-ad9c-3ef1842549fb`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 4000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py static yard_barrier --fit 4 0.6 1.0`: names the node, fits it to the footprint and adds one `COL_` convex hull (at most 64 vertices) for cover. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
