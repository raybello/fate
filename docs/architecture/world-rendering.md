# World rendering

## Day and night

The world sandbox starts a local lighting clock. Missions keep their authored
lighting in solo play unless a capture or play session opts into the cycle.
Use `--time cycle` on desktop or `?time=cycle` on web. A decimal hour such
as `--time 4.5` or `?time=4.5` freezes the cycle for a capture. Desktop
`--time-speed` can also accelerate a recording. In local play, pause to
scrub the hour or change the playback rate. Zero speed holds the current hour.

Online, the activity server's existing time-sync message supplies the tick.
A late joiner samples the same timeline as other clients using its estimated
server tick. Launch options and the local controls have no effect in a match.
The clock starts at the same epoch for each activity.

```mermaid
flowchart LR
    Solo["Local hour and playback speed"] --> Sample["Sample the lighting cycle"]
    Online["Activity server tick · time sync"] --> Sample
    Sample --> Scene["Sun and moon · sky and fog · night headlight"]
    Sample --> Post["Exposure and colour grade · ACES"]
```

The clock advances by $24 s \Delta t / D$ hours, where $s$ is the
playback multiplier, $D$ is the real-time length of a full day, and
$\Delta t$ is elapsed seconds. For example, 60 seconds at 5× advances a
1,200-second day by six hours. The hour wraps at midnight. Keyframe values
blend with smoothstep, including the segment across midnight. The sun rises in
the east and follows a tilted path toward the north. The moon follows the same orbit twelve hours later. Only
the sun casts cascaded shadows. A negative altitude places it below the horizon.

```mermaid
xychart-beta
    title "Solar altitude over a local day"
    x-axis "Hour" [0, 3, 6, 9, 12, 15, 18, 21, 24]
    y-axis "Degrees above the horizon" -70 --> 70
    line [-62.0, -38.6, 0.0, 38.6, 62.0, 38.6, 0.0, -38.6, -62.0]
```

| Local hour | Sky and fog key | Colour grade (linear RGB) |
| --- | --- | --- |
| 00:00 | Midnight | 0.90, 0.97, 1.08 |
| 06:30 | Dawn | 1.04, 1.00, 0.95 |
| 12:00 | Noon | 1.00, 1.00, 1.00 |
| 17:30 | Dusk | 1.06, 0.99, 0.94 |

[Cycle parameters](https://github.com/raybello/fate/blob/main/data/day_night.ron)
control the clock, keyframe hours, grades, orbits and headlight beam.
[Lighting presets](render.md#sky-and-fog) supply radiance, gradient, fog and
exposure. The forward lighting pass projects a single unshadowed beam from the
focused vehicle. Tunnel portal sodium lamps ramp from 0.20× daytime emission
to 2.30× at night. Existing emissive materials and
[objective cues](../design/objective-cues.md) continue to emit into the HDR scene.

!!! note "Differences from Plane"
    The online clock reuses the existing time-sync tick as its authoritative
    input. The activity protocol carries no separate lighting field.

### Captures

The Metal captures use the Medium preset and default scene seeds. Stills
freeze the clock and show the same scripted tick for each scene. GIFs run the
clock at 120× from midnight through one full day.

| Scene | Midnight | Dawn | Noon | Dusk |
| --- | --- | --- | --- | --- |
| Mission 1 | ![Mission 1 at midnight](../assets/img/fate-128-light/m1-0.jpg) | ![Mission 1 after sunrise](../assets/img/fate-128-light/m1-6.5.jpg) | ![Mission 1 at noon](../assets/img/fate-128-light/m1-12.jpg) | ![Mission 1 before sunset](../assets/img/fate-128-light/m1-17.5.jpg) |
| World sandbox | ![Sandbox at midnight](../assets/img/fate-128-light/world-0.jpg) | ![Sandbox after sunrise](../assets/img/fate-128-light/world-6.5.jpg) | ![Sandbox at noon](../assets/img/fate-128-light/world-12.jpg) | ![Sandbox before sunset](../assets/img/fate-128-light/world-17.5.jpg) |

![Full day in Mission 1](../assets/img/fate-128-light/m1-day.gif)

![Full day in the world sandbox](../assets/img/fate-128-light/world-day.gif)

A windowed Metal capture at 1280 × 720 used 720 frames per case with vsync
disabled. The native development build shows the cost of sampling the cycle
on the same renderer. It exceeded the 16.7 ms frame budget in both lighting
modes on this run.

| Scene | Static noon median interval / GPU (ms) | Cycle noon median interval / GPU (ms) | Static / cycle mean interval (ms) |
| --- | ---: | ---: | ---: |
| Mission 1 | 8.93 / 4.90 | 8.48 / 3.82 | 20.16 / 19.84 |
| World sandbox | 10.23 / 5.13 | 9.09 / 4.87 | 42.18 / 38.78 |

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
