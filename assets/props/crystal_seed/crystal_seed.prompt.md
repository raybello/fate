# Crystal seed (`crystal_seed`)

Made for FATE-52 (the settlement camp) through the owner's GenCraft → TRELLIS.2 → Blender pipeline
(the `asset-3d` skill), on 2026-12-27.

## Concept (GenCraft, MiniMax H3)

- Prompt: "Game prop concept: an alien resonance crystal seed growing from cracked earth, a cluster of tall faceted glowing cyan and violet crystals with a small ring of rusted metal debris at its base, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 52; 1:1, 1 MP; prompt enhancement off.
- GenCraft asset id `66e60ee4d9f24965` (job `3fbab38d-fd80-44a8-9030-e80a926f404a`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on.

## Optimised (Blender 5.3, `optimize_glb.py`)

`--tris 12000 --tex 1024 --height 2.7`: one joined mesh, the base at the origin, JPEG q85
textures. It is a static prop (nothing moves), drawn over the collision boxes in
`data/prefabs/crystal_seed.ron`.
