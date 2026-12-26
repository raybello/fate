# world

!!! abstract "Status: mesh type only"
    `fate-world` holds `MeshData` (FATE-17), the indexed triangle mesh the renderer uploads, with builders for cuboids, spheres, cylinders and capsules and `MeshData::from_shape` for physics shapes. FATE-18 added per-chunk SDF sampling (`sdf`: 16 m chunks, 32³ cells, a synthetic noise terrain), naive surface nets (`surface_nets`) and the threading benchmarks (`bench`); see [Threading](threading.md). Terrain is filled in by Phase 1 items FATE-26 to FATE-29 ([Phase 1 §5–§8](../specs/phase1.md)) and FATE-19 for the floating origin; terrain meshing will produce the same `MeshData`.

**Role:** chunked smooth-voxel terrain (signed distance field), meshing, procedural generation, edits, chunk streaming, colliders and the floating origin.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

```mermaid
flowchart LR
  seed["world seed"] --> gen["procedural generation<br/>noise, biomes, ruins"]
  edits[("edit log")] --> apply["apply edits"]
  gen --> voxels["SDF voxels<br/>32³ per 16 m chunk"]
  apply --> voxels
  voxels --> mesh["surface nets meshing<br/>(worker threads)"]
  mesh --> render_mesh["render mesh"]
  mesh --> collider["trimesh collider<br/>only near vehicles, budgeted"]
```
