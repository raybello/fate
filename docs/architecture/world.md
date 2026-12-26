# world

!!! abstract "Status: skeleton"
    `fate-world` exists as a crate skeleton (FATE-8). It is filled in by Phase 1 items FATE-26 to FATE-29 ([Phase 1 §5–§8](../specs/phase1.md)) and FATE-19 for the floating origin.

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
