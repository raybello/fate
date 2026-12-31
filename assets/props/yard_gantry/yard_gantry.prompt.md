# Hold-zone gantry (`yard_gantry`)

Made for FATE-62 (the Scrapyard Brawl map) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: a rusted steel scrapyard gantry, two tall square box-section legs far apart joined by a long horizontal truss beam across the top, faded yellow paint with rust, hazard stripes on the legs, a hanging chain hoist on the beam, wide front view slightly angled, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 62; 1:1, 1 MP.
- GenCraft asset id `40c38bb9a8a04669` (job `81736a72-2f50-424c-becd-d5136c252346`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 8000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py gantry yard_gantry --fit 19 1.2 7`: fits it to 19 x 1.2 x 7 m and adds three box hulls (`COL_leg_a`, `COL_leg_b`, `COL_beam`) so the 5.5 m under the beam stays clear. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
