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
The clock starts at the same epoch for each activity. Until the first time
sync arrives the client keeps the scene's lighting rather than guess an hour.
The `every_client_in_a_match_sees_the_same_sun` test in
`crates/server-activity/tests/netplay.rs` plays a host and a player who joins
600 ticks later on loopback. Every frame, both estimates of the server tick
stay within 8 ticks of the server and their suns within 0.05°. The late
player's hour is the match's hour, not the start hour.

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

[Cycle parameters](https://github.com/raybello/fate/blob/main/crates/render/src/day_night.rs)
control the clock, keyframe hours, grades, orbits and headlight beam.
[Lighting presets](render.md#sky-and-fog) supply radiance, gradient, fog and
exposure. The forward lighting pass projects a single unshadowed beam from the
focused vehicle. The beam is a low beam: pitched 3° down, flat to mid range and
fading to zero at 70 m, so at 50 km/h the road reads about 25 to 30 m ahead. Tunnel portal sodium lamps ramp from 0.20× daytime emission
to 2.30× at night. Existing emissive materials and
[objective cues](../design/objective-cues.md) continue to emit into the HDR scene.

!!! note "Differences from Plane"
    The online clock reuses the existing time-sync tick as its authoritative
    input. The activity protocol carries no separate lighting field.

### Night readability

At midnight the moon, the low beam and the emitters keep the scene readable.
The objective cues (the camp ring, the waypoint markers), the crane's marker,
the spark and the tunnel lamps all emit into the HDR scene and are not dimmed
by the night exposure. The pairs below share a tick and a camera; only the
hour differs.

| View | Noon | Midnight |
| --- | --- | --- |
| Mission 1, the road to the settlement site | ![Mission 1 road at noon](../assets/img/fate-128-light/m1-road-noon.jpg) | ![Mission 1 road at midnight](../assets/img/fate-128-light/m1-road-midnight.jpg) |
| Mission 1, the camp ring and the workbench | ![Mission 1 camp at noon](../assets/img/fate-128-light/m1-camp-noon.jpg) | ![Mission 1 camp at midnight](../assets/img/fate-128-light/m1-camp-midnight.jpg) |
| World sandbox, the valley | ![Sandbox valley at noon](../assets/img/fate-128-light/world-valley-noon.jpg) | ![Sandbox valley at midnight](../assets/img/fate-128-light/world-valley-midnight.jpg) |

Captured with `fate-client-native --scene <scene> --time <hour> --frames <tick>
--screenshot`, `test.m1.autoplay` at ticks 7,000 and 13,000 and
`world.sandbox` at tick 600. The [VFX catalogue](../reference/vfx.md#world-daynight-lighting)
has a midnight drive and the beam before and after.

The low beam changes only the beam's shader term and data, so it costs
nothing measurable. Both builds ran at midnight (`--time 0`, `?time=0`),
before and after alternating, three runs each; the tables give the median
of the three. Web: `scripts/perf-web.mjs`, WebGPU in headless Chromium at
1920 × 1080, 60 s per scene, first 60 frames dropped. Native: release build,
Metal, Medium, 1280 × 720, vsync off, 1,800 frames. Apple M1 Pro, shared
with other builds.

| Scene | Web median / P95 interval, before → after | Web frames over 17.5 ms | Web median CPU |
| --- | ---: | ---: | ---: |
| Mission 1 | 16.7 / 16.7 → 16.7 / 16.7 ms | 0 % → 0 % | 3.2 → 3.2 ms |
| World sandbox | 16.7 / 16.7 → 16.7 / 16.7 ms | 0 % → 0 % | 9.0 → 9.0 ms |

| Scene | Native mean frame, before → after | Native median CPU | Native median GPU |
| --- | ---: | ---: | ---: |
| Mission 1 | 6.84 → 6.66 ms | 6.19 → 6.13 ms | 3.52 → 3.54 ms |
| World sandbox | 8.23 → 7.80 ms | 6.19 → 6.17 ms | 3.66 → 3.57 ms |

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

## Probe lighting

Pass `--gi low` or `--gi high` on desktop, or `?gi=low` and `?gi=high` on
the web. The client samples a camera-local grid of 125 probes in absolute
world space. Each probe estimates visible sky and diffuse bounce using
read-only rays against static terrain and world geometry. The grid retains
samples as it scrolls and refreshes a capped number of probes each frame.
That refresh picks up collider changes when digging or building, including
when the camera is still. Emitters, headlights and direct sunlight keep
their own lighting terms.

```mermaid
flowchart LR
    C["Camera and floating origin"] --> P["Scroll and refresh probe cells"]
    W["Read-only static terrain and prop ray queries"] --> P
    P --> T["500 B RGBA8 volume"]
    T --> L["Forward shading · trilinear sky and diffuse bounce"]
```

| Tier | Spacing | Trace length | Probes per frame | Maximum static rays per frame |
| --- | ---: | ---: | ---: | ---: |
| Off | — | — | 0 | 0 |
| Low | 8 m | 24 m | 2 | 10 |
| High | 5 m | 32 m | 4 | 36 |

The sandbox defaults to Low on the measured WebGPU and Metal backends.
Other scenes and backends default to Off. Tier settings live in
`CONFIG` in `crates/render/src/irradiance.rs`. [ADR 0019](../adr/0019-irradiance-probes.md) explains
the alternatives and the rollout.

### Probe captures and timings

The sandbox uses its default seed. The tunnel pair uses the same tick in
`test.roads.drive`, at midnight with the pickup headlight on. The roof and
walls receive less skylight inside the tunnel. The headlight still defines
the road ahead. The terrain branch supplies the tunnel. The under-tree
comparison awaits the foliage assets.

| View | Off | High |
| --- | --- | --- |
| Sandbox valley at noon | ![Valley, probes off](../assets/img/fate-128-irradiance/valley-off.jpg) | ![Valley, high probes](../assets/img/fate-128-irradiance/valley-high.jpg) |
| Tunnel at midnight | ![Tunnel, probes off](../assets/img/fate-128-irradiance/tunnel-off.jpg) | ![Tunnel, high probes](../assets/img/fate-128-irradiance/tunnel-high.jpg) |
| Sandbox at dusk | ![Dusk, probes off](../assets/img/fate-128-irradiance/dusk-off.jpg) | ![Dusk, high probes](../assets/img/fate-128-irradiance/dusk-high.jpg) |

Optimized native development build on an Apple M1 Pro with Metal, Medium,
1920 × 1080, frozen at 17:30 and vsync disabled. Each case ran for 480
frames. The table reports whole-frame intervals and renderer GPU medians.

| Scene | Tier | Median interval | P95 interval | Mean interval | Median GPU |
| --- | --- | ---: | ---: | ---: | ---: |
| Mission 1 | Off | 8.16 ms | 13.90 ms | 14.80 ms | 6.37 ms |
| Mission 1 | Low | 6.52 ms | 10.82 ms | 8.58 ms | 5.14 ms |
| Mission 1 | High | 6.28 ms | 11.47 ms | 8.72 ms | 5.25 ms |
| World sandbox | Off | 6.66 ms | 13.75 ms | 11.62 ms | 5.45 ms |
| World sandbox | Low | 6.68 ms | 11.40 ms | 10.34 ms | 5.42 ms |
| World sandbox | High | 7.37 ms | 12.19 ms | 10.58 ms | 5.55 ms |

With probes Off, a separate 480-frame run with the legacy static dusk preset
averaged 12.47 ms in Mission 1 and 10.84 ms in the sandbox. The sampled cycle
at 17:30 averaged 14.80 ms and 11.62 ms respectively in the table above.

At the same approach tick, the portal's sodium housing glows at midnight
and emits less at noon. Both renders use Off to isolate the day/night change.

| Noon | Midnight |
| --- | --- |
| ![Tunnel portal in daylight](../assets/img/fate-128-irradiance/portal-12.jpg) | ![Tunnel portal with its night lamp and the pickup headlight](../assets/img/fate-128-irradiance/portal-0.jpg) |

### Browser measurements

The release integration build includes the roads and probe changes. On Apple
M1 Pro WebGPU at 1920 × 1080, `scripts/perf-web.mjs` captured three 12-second
runs per scene and tier. The table takes the median of the three per-run
statistics after excluding the first 60 frames of each run. The static
baseline uses the legacy dusk preset. Probe runs freeze the cycle at 17:30.

| Scene | Lighting | Median interval | P95 interval | Median main-thread time |
| --- | --- | ---: | ---: | ---: |
| Mission 1 | Static dusk | 16.7 ms | 16.7 ms | 8.3 ms |
| Mission 1 | Off | 16.7 ms | 16.7 ms | 8.1 ms |
| Mission 1 | Low | 16.7 ms | 16.7 ms | 8.4 ms |
| Mission 1 | High | 16.7 ms | 16.7 ms | 8.4 ms |
| World sandbox | Static dusk | 16.7 ms | 16.7 ms | 7.8 ms |
| World sandbox | Off | 16.7 ms | 16.7 ms | 7.6 ms |
| World sandbox | Low | 16.7 ms | 16.7 ms | 7.7 ms |
| World sandbox | High | 16.7 ms | 16.7 ms | 7.9 ms |

Both Low sandbox measurements fit the budget on the measured backends.
The High sandbox recorded 660 frames on one browser run and 720 on the
other two. Low recorded 720 in all three sandbox runs.

A release build with the Low sandbox default and no `gi` override also
recorded 720 frames in 12 seconds, with 16.7 ms median and P95 frame intervals.
Measured as CI does (the `wasm-bindgen` output, no `wasm-opt`), the web
module is 6.852 MB gzip on main before the lighting, 6.863 MB with the day
and night cycle and 6.873 MB with the probes, against the 7.0 MB budget.
