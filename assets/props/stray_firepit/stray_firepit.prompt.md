# Camp fire pit (`stray_firepit`)

Made for FATE-128 (world dressing: stray items of the open world) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-31.

## Concept (Codex image generation)

- Prompt: "Square 1024x1024. Game prop concept: a ring of grey stones around a cold fire pit with charred black logs and ash, a dented metal cooking pot on a small iron tripod over it, post-apocalyptic wasteland, stylized, full object, three-quarter view, centered, entire object in frame, plain flat solid saturated blue background, soft even studio lighting, no shadows, clean 3D render, no text."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

- The concept uses a saturated blue background: on the usual light grey, background removal took the grey concrete and stones away with the background.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 3000 --tex 512`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py visual stray_firepit --fit 1.4 0 0.9` (length, depth (0: in proportion), height in m): names the node, fits it, no `COL_` node (a vehicle rolls over or through it; the game gives it no collider). Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
