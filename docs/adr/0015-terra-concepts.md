# 0015: What Fate takes from terra

- **Status:** Accepted in part (far ground on since the fourth level, FATE-128, 2026-12-30)
- **Date:** 2026-12-29
- **Deciders:** the owner set the direction on 2026-12-27 (concepts only); Tiny, the project lead, decided on `far_terrain` on 2026-12-29 (off until draws and triangles fit) and the condition was met on 2026-12-30 (the fourth level); the rest awaits approval
- **Plane:** FATE-128

## Context

[terra](https://codeberg.org/fintelia/terra) is a Rust and wgpu library that renders a whole planet from a heightmap. The owner asked for its concepts, not its code: Fate's world stays smooth voxels (a signed distance field) that players can dig, blast and build on anywhere ([World](../design/world.md)).

A heightmap holds one height per point. It cannot hold a tunnel, an overhang or the space under a bridge, so it can only ever stand in for ground nobody can touch yet.

## Could the code be used?

No, and we do not need it.

| Question | terra | Fate |
| --- | --- | --- |
| Licence | Apache-2.0. Compatible, with a notice to keep. We copy nothing, so none is needed. | |
| State | The GitHub repository is archived. Work goes on at Codeberg, last commit 2026-12-28, in the middle of a move from GLSL to WESL shaders. | |
| wgpu | 30.0.1 on Codeberg, 0.15.1 in the archived one | 31 |
| Browser | None. It reads tiles over HTTP into a disk cache with tokio's threads. | wasm, WebGPU and WebGL2 |
| GPU features it insists on | BC texture compression, push constants, 16-bit normalised textures, 1,024 array layers, 512 compute invocations | The WebGL2 limits, no compute shaders ([Render](../architecture/render.md#backends)) |
| Ground data | Heights and textures of the real Earth, streamed from its author's server | A seed and a list of edits |

*Read from the source on 2026-12-29: `Cargo.toml` and the shader list on Codeberg; the GPU features from `preview/src/main.rs` in the archived repository.*

## The ideas, one by one

| terra's idea | What Fate has | Verdict |
| --- | --- | --- |
| **Quadtree tiles, finer near the camera** (CDLOD) | Residency does this with chunk columns: LOD 0, 1 and 2 to 256, 512 and 1,024 m | Have it |
| **Morphing**: a tile's vertices slide to the coarser grid over the last 10% of its range, so levels never pop | Skirts hide the cracks, but a chunk changes level in one frame | **Later.** Surface nets has no matching vertex in the coarser level. A short dither between the two meshes gives the same result |
| **Priority cache**: every tile has a priority from distance, and a fixed number of slots goes to the highest | Residency loads nearest first under a cap of 3,000 chunks and evicts the least recently wanted | Have it |
| **Coarse data plus seeded detail**: big shapes are stored, small ones come from a hash of the position | `Generator` makes everything from the seed, and edits replay on top (FATE-47) | Have it, and ours is editable |
| **Generation on the GPU** | Chunks are generated on the CPU, 2 ms or less each | **No.** Physics, the server and golden replays need the same bits on every machine, and WebGL2 has no compute shaders |
| **A cheap far field** from heights alone | Nothing beyond the voxel rings | **Not yet**, see below |
| **Material maps by distance**: albedo and normals baked per tile | Six texture reads per pixel at any distance | **Later**, if the ground's GPU time becomes a problem |

## What a horizon would add

**Missions stop drawing the ground at about 256 m.** Residency loads and meshes all three rings, about 2,400 chunks, but the game's view draws only LOD 0. The other 1,400 chunks were never shown. From a height the ground ends in a disc:

![Mission 2 from a height: the ground ends in a disc](../assets/img/world/fate-128-far-high-off.jpg)

![The same view with every loaded ring drawn: the ground runs on to the hills](../assets/img/world/fate-128-far-high-on.jpg)

*Mission 2, noon, without and with `far_terrain`. From the ground the change is small: [without](../assets/img/world/fate-128-far-ground-off.jpg), [with](../assets/img/world/fate-128-far-ground-on.jpg).*

**Past 1,024 m there is little left to see.** This is how much of a surface's own colour gets through the fog, from the formula in [Sky and fog](../architecture/render.md#sky-and-fog):

| Distance | Low hill, noon | 100 m mountain, noon | Mountain from a 60 m ridge, noon | 100 m mountain, dusk |
| --- | --- | --- | --- | --- |
| 256 m | 50% | 67% | 75% | 58% |
| 512 m | 26% | 46% | 56% | 35% |
| 1,024 m | 7% | 22% | 31% | 13% |
| 1,500 m | 2% | 11% | 18% | 5% |
| 2,000 m | 1% | 5% | 10% | 2% |

*The eye is 4 m up except on the ridge, where it is 60 m up looking level.*

So the ground between 256 m and 1,024 m, already paid for, is worth much more than a new layer behind it. A heightfield ring would add only faint mountain outlines between 1 and 2 km.

**What drawing it costs**, on an M-series Mac with Metal at 1280 × 720 on Medium (`fate-client-native --far-capture <dir>`, medians of 80 frames each way, alternating):

| | Ground view, off | on | From a height, off | on | Target |
| --- | --- | --- | --- | --- | --- |
| GPU time | 6.9 ms | 8.9 ms | 9.4 ms | 12.4 ms | 16.7 ms a frame |
| Draw calls | 1,073 | **1,514** | 1,310 | **1,796** | 1,500 |
| Triangles | 0.73 M | **1.58 M** | 1.27 M | **2.28 M** | 1.5 M |

The frame time holds. Draws and triangles go over their [targets](../architecture/render.md#budgets-and-frame-time-capture): from the ground by 1% and 5%, from a height by 20% and 52%. The first thing to try is a fourth level with 4 m cells from about 700 m, where the 2 m cells of LOD 2 are finer than the view needs. How much it saves is not measured.

## Decision

1. **Adopt no code** from terra, and keep the voxel field as the only ground there is.
2. **Draw the ground past 256 m** (`far_terrain: true` in `data/graphics.ron`), since the fourth level below. Tiny, the project lead, had kept it off on 2026-12-29 until draws and triangles came back under their targets; from the ground they now do, and the browser holds 60 fps ([The fourth level](#the-fourth-level-fate-128)).
3. **Leave the heightfield horizon out for now.** Take it up again if the fog is thinned, or if players get a high viewpoint such as aircraft.

## The fourth level (FATE-128)

The first follow-up, done on 2026-12-30: the far ring is split at 704 m for drawing (`lod3_from_m` in `data/residency.ron`). LOD 2 (2 m cells) is drawn inside it and LOD 3 (4 m cells, 128 m columns) out to 1,024 m. The LOD 3 chunks are extras that only the renderer reads. The simulation still loads and reads LOD 2 to the far ring, so every golden replays as before; the first version replaced the LOD 2 chunks and moved `test_m2_autoplay` from tick 12300, through a spawn-height query that reads whatever is loaded. See [Residency](../architecture/world.md#residency).

**Drawn**, Mission 2 as above (`fate-client-native --far-capture`, M1 Pro, Metal, 1280 × 720, Medium, medians of 80 frames each way, alternating):

| | Ground view: off | on, LOD 2 to 1,024 m | **on, LOD 3 from 704 m** | High view: off | on, LOD 2 | **on, LOD 3** | Target |
| --- | --- | --- | --- | --- | --- | --- | --- |
| GPU time | 2.7 ms | 3.5 ms | **3.3 ms** | 4.8 ms | 6.2 ms | **5.9 ms** | 16.7 ms a frame |
| Draw calls | 1,073 | 1,514 | **1,416** | 1,310 | 1,796 | **1,683** | 1,500 |
| Triangles | 0.71 M | 1.56 M | **1.38 M** | 1.19 M | 2.20 M | **1.99 M** | 1.5 M |
| Chunks wanted (LOD 0 / 1 / 2 / 3) | | 1,021 / 703 / 695 / 0 | 1,021 / 703 / 242 / 139 | | | | |

*The "off" and "LOD 2" columns re-measure the table above on the same day and machine; they are lower than the first capture's GPU times because that machine was busier then.*

From the ground, the view players have, draws and triangles are now under their targets. From a height (the orbit camera 150 m out, not a play view) they are still over, by 12 % and 33 %. Most of what remains is LOD 1, 256 to 512 m: splitting at 576 m instead saves only 30 more draws and 0.08 M triangles there, so 704 m keeps the 2 m cells where a hill's outline still shows.

| Ground view, LOD 2 to 1,024 m | Ground view, LOD 3 from 704 m |
| --- | --- |
| ![Mission 2 from the ground with the far ring all LOD 2](../assets/img/world/fate-128-far-lod2-ground.jpg) | ![The same view with LOD 3 from 704 m: no visible difference](../assets/img/world/fate-128-far-lod3-ground.jpg) |
| ![Mission 2 from a height with the far ring all LOD 2](../assets/img/world/fate-128-far-lod2-high.jpg) | ![The same from a height with LOD 3: the distant hills read the same through the fog](../assets/img/world/fate-128-far-lod3-high.jpg) |

**In a browser** (`scripts/perf-web.mjs`, WebGPU, Medium, headless Chromium on the M1 Pro, Mission 1's autoplay, 11,910 frames, `?far=off` and `?far=on`, median of three runs each):

| | Main-thread p50 | p99 | Frames over 16.7 ms | Interval p99 | Missed vsync |
| --- | --- | --- | --- | --- | --- |
| `far=off` | 2.5 ms | 11.0 ms | 3 | 16.7 ms | 1 |
| `far=on` (LOD 3 from 704 m) | 3.2 ms | 11.5 ms | 4 | 16.7 ms | 1 |

The browser holds 60 fps either way. Drawing the far rings costs about 0.7 ms of main-thread time per frame at the median.

## Consequences

- With the switch on, a mission's ground reaches the hills, at no extra loading, meshing or memory.
- While a chunk changes level, the one it replaces is drawn until the new mesh is ready, so the switch should leave no hole (`standing_in`, with a unit test; not yet watched on a long drive).
- **It went on by default** once the fourth level brought the ground view under the draw and triangle targets and a browser held 60 fps with it ([The fourth level](#the-fourth-level-fate-128)).
- **Browser:** no new shader, texture or GPU feature, so it runs on WebGPU and WebGL2 alike.
- **wasm size:** a few dozen lines of code. With the fourth level the web build is 6.75 MB gzip (CI checks the budget).
- **The simulation is untouched:** only the client's drawing changes.

## Follow-ups

| Item | When |
| --- | --- |
| ~~A fourth level with 4 m cells, from about 700 m~~ | Done (FATE-128): LOD 3 from 704 m, and `far_terrain` is on |
| Draws and triangles from a height still over their targets (1,683 and 1.99 M) | If players get a high viewpoint: a coarser LOD 1, or merging far chunks into fewer draws |
| Dither between two levels when a chunk changes LOD | If the owner sees popping with `far_terrain` on |
| A heightfield ring from 1,024 m, from `Generator::column`, under the voxel ground's edge | If the fog is thinned |
| A far version of placed structures (`fate_game::structure`), so a base shows from afar. Edits need none: far chunks replay them already | With base building |
