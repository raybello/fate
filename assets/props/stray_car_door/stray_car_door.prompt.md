# Detached car door (`stray_car_door`)

Made for FATE-128 (world dressing: ground cover and stray items of the open world) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-31.

## Concept (Codex image generation)

- Prompt: "Square 1024x1024. Game prop concept: a single detached rusted car door panel standing upright on its bottom edge, seen from the side at three-quarter view, thin sheet metal, faded red paint, empty window frame, dented and rusted, post-apocalyptic wasteland, stylized, full object, three-quarter view, centered, entire object in frame, plain flat solid saturated blue background, soft even studio lighting, no shadows, clean 3D render, no text."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

- The concept uses a saturated blue background so background removal keeps the grey rock and wood.
- Third attempt: a flat-lying concept and a first upright one both meshed as lumps; this thin upright concept meshed as a panel.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 1500 --tex 512`: one joined mesh, JPEG q85 textures.
- `tools/blender/lay_flat.py`: turns the upright door a quarter about x so it lies on its face, base at y = 0.
- `tools/blender/split_yard.py visual stray_car_door --fit 1.1 0 0.2` (length, depth (0: in proportion), height in m): names the node, fits it, no `COL_` node (nothing stops on it; the game gives it no collider). Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
