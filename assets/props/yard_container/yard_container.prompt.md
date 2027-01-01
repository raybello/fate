# Shipping container (40 ft) (`yard_container`)

Made for FATE-62 (the Scrapyard Brawl map) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: a battered 40-foot steel shipping container, long corrugated walls with faded teal paint and heavy rust streaks, dents, flat top, the two end cargo doors closed with vertical locking bars and hinges clearly visible, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 62; 1:1, 1 MP.
- GenCraft asset id `5bdf877229de476f` (job `24c3d989-8772-4331-8a89-99200687ef59`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 12000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py container yard_container --fit 12.2 2.44 2.6`: fits it to 12.2 x 2.44 x 2.6 m and splits the two end doors (`door_l`, `door_r`) at their outer hinges, axis up, 0 to 270 degrees, with a box `COL_` over the body, a hull per door and `ANCHOR_door_*`. Origin at ground level in the middle of the footprint.
- `lift_base_colour.py --gain 4.5`: TRELLIS.2 baked the paint far darker than the concept (mean linear luminance 0.039), so in the game it was nearly black. Now 0.151. Normal, roughness and metal maps are unchanged.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
