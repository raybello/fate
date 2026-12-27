# Grid pylon (`grid_pylon`)

Made for FATE-52 (the settlement camp) through the owner's GenCraft → TRELLIS.2 → Blender pipeline
(the `asset-3d` skill), on 2026-12-27.

## Concept (GenCraft, MiniMax H3)

- Prompt: "Game prop concept: a small improvised power grid pylon for a survivor settlement, a rusted steel lattice post about three metres tall with salvaged insulators, cable spools and a boxy charging terminal with a cyan status light at its base, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 52; 1:1, 1 MP; prompt enhancement off.
- GenCraft asset id `5acae0a7d3a740ce` (job `8687a453-4ed2-4aa0-88e4-be589143885a`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on.

## Optimised (Blender 5.3, `optimize_glb.py`)

`--tris 12000 --tex 1024 --height 3.2`: one joined mesh, the base at the origin, JPEG q85
textures. It is a static prop (nothing moves), drawn over the collision boxes in
`data/prefabs/grid_pylon.ron`.
