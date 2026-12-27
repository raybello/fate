# Camp workbench (`workbench`)

Made for FATE-52 (the settlement camp) through the owner's GenCraft → TRELLIS.2 → Blender pipeline
(the `asset-3d` skill), on 2026-12-27.

## Concept (GenCraft, MiniMax H3)

- Prompt: "Game prop concept: a post-apocalyptic scavenger workbench built from a rusted steel table, a bench vice, hanging hand tools, scrap metal sheets and a small glowing cyan crystal lamp, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 52; 1:1, 1 MP; prompt enhancement off.
- GenCraft asset id `b1895c4d01394bae` (job `e38aaa35-09bb-4f21-8d7c-62ae8f218723`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on.

## Optimised (Blender 5.3, `optimize_glb.py`)

`--tris 12000 --tex 1024 --height 1.4`: one joined mesh, the base at the origin, JPEG q85
textures. It is a static prop (nothing moves), drawn over the collision boxes in
`data/prefabs/workbench.ron`.
