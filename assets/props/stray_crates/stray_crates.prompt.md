# Crates and pallets (`stray_crates`)

Made for FATE-128 (world dressing: stray items of the open world) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-31.

## Concept (Codex image generation)

- Prompt: "Square 1024x1024 game prop concept. Exactly two weathered wooden shipping crates stacked vertically one on top of the other on a horizontal wooden pallet, with a second slatted wooden pallet leaning diagonally against their right side. Faded geometric stencil marks without letters or numbers, chipped timber edges, rusty fasteners, sun-bleached wood, post-apocalyptic wasteland aesthetic. Stylized clean 3D render, slightly elevated three-quarter view, centered, entire object in frame with clear margins, plain flat light grey background, soft even studio lighting, no shadows, no scenery, no text."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 2500 --tex 512`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py box stray_crates --fit 1.8 0 2.0` (length, depth (0: in proportion), height in m): names the node, fits it, a `COL_` box hull over the whole model. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
