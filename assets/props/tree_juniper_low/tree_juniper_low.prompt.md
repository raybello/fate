# tree_juniper_low (`tree_juniper_low`)

Open-world foliage for FATE-128 (scattered by `data/foliage.ron`), made with the owner's concept → TRELLIS.2 → Blender pipeline (the `asset-3d` skill) on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

- Generator: GenCraft. Codex image generation hit its usage limit for this batch, so the owner's rule switches to GenCraft until it resets.
- Prompt: "Game prop concept for a stylized realistic post-collapse open world: a low wide spreading juniper shrub tree, many twisted grey trunks and a flat dusty green canopy, dry country, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- GenCraft asset id `aa2f16d0cc744840`.

## Model (TRELLIS.2)

`trellis_batch.py` with `--resolution 1024 --faces 200000` and background removal on. The raw GLB stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 3500 --tex 512 --height 3`: one joined mesh, base at the origin, JPEG q85 textures. Leafy models keep more triangles than asked: their many separate leaf pieces stop the decimation earlier.
- `COL_` hull: an 8-sided trunk prism at the size of the trunk collider in `data/foliage.ron`.
- `fate-tools mesh-opt`: an LOD chain, listed by `asset-check`.
- It sways in the wind in the vertex shader (`sway_m` in `data/foliage.ron`), so it stays one mesh with no moving parts, as the owner's rule allows for foliage.
