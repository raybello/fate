# Tunnel portal (`tunnel_portal`)

Made for FATE-128 (the open world's road tunnels) with the owner's concept → TRELLIS.2 → Blender pipeline (the `asset-3d` skill) on 2026-12-30.

## Concept (Codex image generation)

- Generator: Codex (`codex exec`, image generation), the first choice under the owner's rule.
- Prompt: "Square 1024x1024. Game prop concept: a weathered concrete road tunnel portal facade for a post-collapse world, a wide flat-topped arch opening for a two-lane road, thick cracked concrete headwall with rust streaks, a faded hazard-striped band above the arch, small sodium lamp housings either side, short angled wing walls, moss in the cracks, stylized realistic game art, the whole facade fully in frame, three-quarter view, centered, plain flat light grey background, soft even studio lighting, no shadows, clean 3D render, no text."
- 1254 × 1254 px.

## Model (TRELLIS.2)

`trellis_batch.py` with `--resolution 1024 --faces 200000` and background removal on, 231 s, a 40.5 MB GLB. That file stays out of the repo.

TRELLIS.2 read the facade as a short concrete tunnel section, 17 m deep with the arch running through. That is how it is used: set into the hill at each tunnel mouth, half in the voxel tunnel and half in the open cut.

## Optimised (Blender 5.3)

- `optimize_glb.py --tris 12000 --tex 1024 --height 12`: one joined mesh, base at the origin, JPEG q85 textures. At 12 m tall the arch opening is 9.4 m wide up to 4 m and 7.7 m wide at 6 m (ray probe). That is wider than the 9 m voxel tunnel and the 8 m road.
- `COL_wall_l`, `COL_wall_r` and `COL_roof`: box hulls (8 vertices each) for the walls either side of the opening and the mass above it, matching the pieces in `data/prefabs/tunnel_portal.ron`.
- `fate-tools mesh-opt`: with a LOD chain for each primitive (see asset-check).
- The lamp housings on the front face (128 triangles) have their own material, `lamp_sodium`: the same textures plus an emissive factor of (1.0, 0.55, 0.18), sodium orange at about 2000 K. The lighting work scales it at night. The front is the model's +Z face, and it looks out of the tunnel.
- It is static: nothing moves, so there are no moving parts or anchors.
