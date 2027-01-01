# Nose and cockpit section of a crashed airliner (`lm_plane_nose`)

Made for FATE-128 (world landmarks, `data/landmarks.ron`) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-31.

## Concept (Codex image generation)

- Prompt: "Game prop concept: the broken-off nose and cockpit section of a crashed passenger airliner lying on the ground, torn jagged aluminium at the rear break, shattered cockpit windows, faded white and grey paint, scorched and dented, rusty streaks, stylized post-apocalyptic game prop, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text. Square 1024x1024."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 6000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py box --turn 47 lm_plane_nose` (11 m long): names the node, fits it and no collision (a ground decal mesh). Origin at ground level in the middle of the footprint. No moving parts.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
