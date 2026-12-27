# Camp tent (`camp_tent`)

Made for FATE-52 (the settlement camp) through the owner's GenCraft → TRELLIS.2 → Blender pipeline
(the `asset-3d` skill), on 2026-12-27.

## Concept (GenCraft, MiniMax H3)

- Prompt: "Game prop concept: a small survivor camp tent made of patched olive canvas and tarps over a bent metal pipe frame, guy ropes and a rolled sleeping mat at the entrance, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 52; 1:1, 1 MP; prompt enhancement off.
- GenCraft asset id `394e7442331e4bf2` (job `9c54e593-93a6-43c0-879a-cdba3435f1de`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on.

## Optimised (Blender 5.3, `optimize_glb.py`)

`--tris 12000 --tex 1024 --height 1.9`: one joined mesh, the base at the origin, JPEG q85
textures. It is a static prop (nothing moves), drawn over the collision boxes in
`data/prefabs/camp_tent.ron`.
