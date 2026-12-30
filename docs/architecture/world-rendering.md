# World rendering

!!! abstract "Status: FATE-128"
    How the open world reaches the screen: the terrain's chunk and LOD layout, far ground, foliage and grass instancing, wind, cutouts, and the per-tier budgets that hold 60 fps on the web. Lighting (day and night, global illumination) is fate-128-light's and will be added here.

## Chunks and levels of detail

The ground is voxel chunks of 32³ samples. A chunk at LOD *k* covers 16·2ᵏ m with 0.5·2ᵏ m cells. Residency keeps two sets: the **wanted set** the simulation loads (LOD 0 to 2) and the **draw set** the renderer draws, which splits the far ring into LOD 3 ([Residency](world.md#residency)).

```mermaid
flowchart LR
  A["0–96 m<br/>synchronous ring<br/>LOD 0, colliders"] --> B["to 256 m<br/>LOD 0 (0.5 m cells)"]
  B --> C["to 512 m<br/>LOD 1 (1 m)"]
  C --> D["to 704 m<br/>LOD 2 (2 m)"]
  D --> E["to 1,024 m<br/>drawn as LOD 3 (4 m)<br/>simulation keeps LOD 2"]
```

| Ring | Cells | Loaded for | Drawn |
| --- | --- | --- | --- |
| 0 to 96 m | 0.5 m | physics (always, every tick) | yes |
| to 256 m | 0.5 m | rendering, budgeted | yes |
| to 512 m | 1 m | rendering | yes (`far_terrain`) |
| to 704 m | 2 m | rendering | yes |
| to 1,024 m | LOD 2 for the simulation, LOD 3 for drawing | rendering | LOD 3 |

Simulation terrain queries read the authoritative LOD 0 field whatever is loaded ([Sampling](world.md#sampling-and-mined-yield)). So no frame, view or player position changes a simulation result.

## What draws the world

| Layer | How | Where |
| --- | --- | --- |
| Terrain | surface-nets meshes per chunk, triplanar materials, skirts at level seams | [render: Terrain](render.md#terrain) |
| Roads, tunnels | part of the terrain (asphalt and dirt voxels, carved tunnels) | [world: Roads](world.md#roads-and-tunnels-fate-128) |
| Tunnel portals | static prefab models with emissive lamps | [world: Roads](world.md#roads-and-tunnels-fate-128) |
| Trees, rocks, bushes | instanced per species, LOD chains, wind in the vertex shader, per-plant tint | [world: Foliage](world.md#foliage-and-props-fate-128) |
| Grass | instanced procedural tufts near the camera, by biome, off roads | [world: Foliage](world.md#foliage-and-props-fate-128) |
| Cutouts | alpha-tested materials for cards, leaves and fences | [render](render.md) |

## Budgets per tier

The web's default is Medium. Every number is in `data/graphics.ron` and `data/residency.ron`.

| Tier | Far ground | Trees and rocks | Bushes | Grass |
| --- | --- | --- | --- | --- |
| Low | to 1,024 m | 170 m | 50 m, 40 % | off |
| Medium | to 1,024 m | 260 m | 90 m, 70 % | 40 m, 50 % |
| High | to 1,024 m | 400 m | 140 m, 100 % | 75 m, 100 % |

| Measured (web, WebGPU, Medium, median of 3) | Main thread p50 | p99 | Missed vsync |
| --- | --- | --- | --- |
| Mission 1, far ground on (PR 287) | 3.2 ms | 11.5 ms | 1 of 11,910 |
| Sandbox, terrain and roads (PR 296) | 8.0 ms | 11.6 ms | 0 |
| Sandbox, foliage (PR 301) | 7.7 ms | 11.6 ms | 0 |
| Sandbox, foliage and grass (PR 304) | 9.4 ms | 15.9 ms | 1 |
| Sandbox, 19 species (PR 306) | 10.1 ms | 18.1 ms | 1 |

*The frame interval held at 16.7 ms in every run. The sandbox's frames over 16.7 ms of main-thread time are terrain streaming during the drive (`terrain_pre`), a follow-up.*

## Wind, tint and cutouts

`Frame::draw_foliage` draws an instance like any lit mesh, with its tag carrying the wind sway: a vertex *y* m above the base moves sideways by about *s*·(*y*/10)², in two sines phased by the plant's position. A tint multiplies its albedo, so no two plants match. A negative material alpha makes a cutout: texels under the threshold are discarded, with no blending ([render](render.md)).
