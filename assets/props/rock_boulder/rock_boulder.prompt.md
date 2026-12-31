# rock_boulder (`rock_boulder`)

Open-world foliage for FATE-128 (scattered by `data/foliage.ron`), made with the owner's concept → TRELLIS.2 → Blender pipeline (the `asset-3d` skill) on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

- Generator: GenCraft. Codex image generation hit its usage limit for this batch, so the owner's rule switches to GenCraft until it resets.
- Prompt: "Game prop concept for a stylized realistic post-collapse open world: a large weathered granite boulder, rounded and cracked, grey with lichen patches and moss at the base, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- GenCraft asset id `076fb226261d49eb`.

## Model (TRELLIS.2)

`trellis_batch.py` with `--resolution 1024 --faces 200000` and background removal on. The raw GLB stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 1500 --tex 512 --height 2.5`: one joined mesh, base at the origin, JPEG q85 textures. Leafy models keep more triangles than asked: their many separate leaf pieces stop the decimation earlier.
- `COL_` hull: the convex hull of the mesh, at most 60 vertices.
- `fate-tools mesh-opt`: an LOD chain, listed by `asset-check`.
- It is still: no moving parts.
