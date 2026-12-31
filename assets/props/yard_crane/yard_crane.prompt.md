# Scrapyard crane (`yard_crane`)

Made for FATE-62 (the Scrapyard Brawl map) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: a rusted yellow scrapyard crane on a squat tracked base with a small operator cab, a long lattice boom angled up and a heavy round electromagnet hanging from a cable at the boom tip, worn paint and rust, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 62; 1:1, 1 MP.
- GenCraft asset id `74d9134c3365490d` (job `53cf9a02-75b9-4398-ac8e-b94d88d713fe`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 14000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py crane yard_crane --fit 0 0 14 (height only)`: fits its height to 14 m and splits the `boom` (luffing at its foot, -10 to +25 degrees) and the `magnet` (swinging from the boom tip, -15 to +15 degrees), with a `COL_` hull per part and `ANCHOR_boom` / `ANCHOR_magnet`. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
