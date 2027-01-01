# A long scorched furrow gouged by the crash (`lm_scorch_trench`)

Made for FATE-128 (world landmarks, `data/landmarks.ron`) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-31.

## Concept (Codex image generation)

- Prompt: "Game prop concept: a long shallow furrow of scorched churned earth gouged into the ground, a low raised berm of black burnt soil and dirt clods along both sides, charred debris, seen from above at an angle, flat and long, stylized post-apocalyptic game prop, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text. Square 1024x1024 composition, furrow running diagonally from lower left to upper right."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 2000 --tex 1024`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py visual lm_scorch_trench` (30 by 7 m, 0.6 m high): names the node, fits it and no collision (a ground decal mesh). Origin at ground level in the middle of the footprint. No moving parts.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
