# Stack of rusted tyres (`stray_tyres`)

Made for FATE-128 (world dressing: stray items of the open world) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-31.

## Concept (Codex image generation)

- Prompt: "Square 1024x1024 game prop concept. A small stack of exactly three old car tyres lying flat on top of each other, slightly offset, cracked dusty black rubber with distinct worn tread patterns, rusted steel rims on the top and bottom tyres, middle tyre rimless. Post-apocalyptic wasteland aesthetic, stylized clean 3D render. Elevated three-quarter view showing the top rusty wheel face. Centered, entire object in frame with clear margins. Plain flat light grey background, soft even studio lighting, no shadows, no other objects, no scenery, no text or logos."
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 2500 --tex 512`: one joined mesh, JPEG q85 textures.
- `tools/blender/split_yard.py box stray_tyres --fit 0.7 0.7 0.65` (length, depth (0: in proportion), height in m): names the node, fits it, a `COL_` box hull over the whole model. Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
