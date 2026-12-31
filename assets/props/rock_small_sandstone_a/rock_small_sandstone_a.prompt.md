# Small sandstone rock A (`rock_small_sandstone_a`)

Made for FATE-128 (open-world roadside props and small rocks) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (Codex image generation)

- Prompt: "Game prop concept: a small weathered ochre sandstone rock with horizontal layered bands, warm orange and tan, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Square, about 1024 x 1024, from `codex exec` with a prompt file.

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 30000 --tex 1024`: the high mesh.
- `tools/blender/bake_lowpoly.py`: decimating TRELLIS rock shells straight to 600 triangles tears holes, so the high mesh is voxel-remeshed into one closed surface, decimated to 600 triangles, unwrapped, and its colour baked onto a 512 px texture (Cycles, selected to active). One node, no collider (small rocks are scatter only). Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
