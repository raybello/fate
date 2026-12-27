# Smelter (`smelter`)

Made for FATE-52 (the settlement camp) through the owner's GenCraft → TRELLIS.2 → Blender pipeline
(the `asset-3d` skill), on 2026-12-27.

## Concept (GenCraft, MiniMax H3)

- Prompt: "Game prop concept: a scavenger smelting furnace built from a rusted oil drum and brick, a chimney pipe, a crucible on a stand, bellows and a glowing orange mouth, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 52; 1:1, 1 MP; prompt enhancement off.
- GenCraft asset id `95bc5a78ab814a41` (job `42440d2c-631b-433a-8fb7-91535db05903`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on.

## Optimised (Blender 5.3, `optimize_glb.py`)

`--tris 12000 --tex 1024 --height 2.0`: one joined mesh, the base at the origin, JPEG q85
textures. It is a static prop (nothing moves), drawn over the collision boxes in
`data/prefabs/smelter.ron`.
