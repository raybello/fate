# World

!!! info "Source"
    Carried over from the owner's design plan in Plane, page "01a · Architecture and design plan (part 1: tech)", as of 2026-12-26. The text is unchanged; only heading levels and page splits differ. Numbers here are proposals, not measurements.

Use smooth voxel terrain, not Minecraft-style cubes. Every world is a seed plus a list of edits, which keeps saves small and lets anyone join a friend's world by downloading only the edits.

## Why smooth voxels
Cube terrain gives a tire a 1 m step every few metres, which ruins driving physics. A signed distance field (each voxel stores distance to the surface plus a material id) keeps Minecraft's freedom to dig, pile and build, but meshes into smooth slopes. Surface nets meshing is simple and fast, and chunk edits only remesh the chunks they touch ([example write-up](https://jorisar.github.io/portfolio/posts/voxelplanets)).

## Layout
- Voxel size: 0.5 m near the surface, 32 x 32 x 32 voxels per chunk (16 m cubes). Distant chunks use coarser levels of detail, each doubling in size.
- Materials per voxel: dirt, rock, sand, asphalt, concrete, and ore veins (iron, copper, bauxite, silica sand, lithium brine, rare earths). Mining a voxel yields its material.
- Generation: layered noise for continents, mountains and rivers; then biomes; then ruins of the human world placed by rules (towns, highways, factories, dams, chip fabs). Ruins are what you scavenge and what the story rebuilds.
- Structures: buildings and bridges are not voxels. They are prefab objects made of breakable rigid pieces placed on the terrain.

## Edits
- An edit is a small operation: brush shape, size, position, material, add or remove. A bulldozer blade, an excavator bucket and an explosion all produce edits.
- Edits apply to the voxel data, the affected chunks remesh on a worker thread, and their colliders rebuild.
- Colliders: build triangle-mesh colliders only for chunks near a vehicle. Far chunks have no collider. Collider rebuilds were the main source of frame spikes in the write-up above, so budget them per frame.
- Moved material: soil a bulldozer pushes becomes a short-lived pile of particles or small bodies, then settles back into voxels at its resting spot. That gives real pushing and dumping without simulating every grain.

## Saving and syncing worlds

| Piece | Where it lives |
| --- | --- |
| Seed and world settings | SpacetimeDB world row |
| Edit log per chunk | Server-ordered list, compacted into a chunk snapshot every few hundred edits |
| Chunk snapshots | Object storage, compressed |
| Live edits during play | Sent by the world or activity server to everyone nearby, in order |

When you play your own world alone, the client applies edits locally and uploads them in batches. When a friend joins, the world moves to a world server on your infrastructure, which then orders every edit. That keeps two players from carving the same hill differently.
