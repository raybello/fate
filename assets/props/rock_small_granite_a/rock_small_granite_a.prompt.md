# Small granite rock A (`rock_small_granite_a`)

Made for FATE-128 (open-world roadside props and small rocks) through the owner's concept → TRELLIS.2 → Blender
pipeline (the `asset-3d` skill), on 2026-12-30.

## Concept (GenCraft, MiniMax H3)

Codex was out of its image quota for this batch, so the concept came from GenCraft.

- Prompt: "Game prop concept: a small rounded grey granite rock about knee high, speckled weathered surface with a few cracks, stylized, full object, three-quarter view, centered, entire object in frame, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text"
- Seed: 128; 1:1, 1 MP.
- GenCraft asset id `63b68909facd496a` (job `ea3ea630-a841-44f0-9538-723e60eb0960`).

## Model (TRELLIS.2)

`trellis_batch.py` at `--resolution 1024 --faces 200000`, background removal on. The raw output stays out of the repo.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 30000 --tex 1024`: the high mesh.
- `tools/blender/bake_lowpoly.py`: decimating TRELLIS rock shells straight to 600 triangles tears holes, so the high mesh is voxel-remeshed into one closed surface, decimated to 600 triangles, unwrapped, and its colour baked onto a 512 px texture (Cycles, selected to active). One node, no collider (small rocks are scatter only). Origin at ground level in the middle of the footprint.
- `fate-tools mesh-opt`: vertex cache and fetch order, quantised normals and UVs, LOD levels.
