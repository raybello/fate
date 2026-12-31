# Chain-link fence panel (`yard_fence_chain`)

Made for FATE-62 (the Scrapyard Brawl map) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: one straight section of rusted chain-link fence about four metres long, two galvanised steel posts with a top rail and slightly sagging wire mesh with a strand of barbed wire on top, side view slightly angled, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 62; 1:1, 1 MP.
- GenCraft asset id `a112403985a347d4` (job `a101fc2b-eafd-499a-92bc-6337e11d5311`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 6000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py chainlink yard_fence_chain --fit 10 0.4 4`: TRELLIS made the wire mesh an opaque sheet (and the renderer has no alpha cutout), so only its posts and top rail are kept and the wire is rebuilt as 0.3 m diamond strips, two-sided; then it fits it to the 10 m panel with flush ends, adds a box `COL_` and `ANCHOR_end_a` / `ANCHOR_end_b` at the joins. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
