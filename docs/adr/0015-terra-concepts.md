# 0015: What Fate takes from terra

- **Status:** Proposed
- **Date:** 2026-12-29
- **Deciders:** the owner set the direction on 2026-12-27 (concepts only); Tiny, the project lead, decided on `far_terrain` on 2026-12-29; the rest awaits approval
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
2. **Keep drawing the ground past 256 m off** (`far_terrain: false` in `data/graphics.ron`). Decided by Tiny, the project lead, on 2026-12-29: it goes over the draw and triangle targets for little visible gain through the fog. The code stays, so it can go on once it fits the targets.
3. **Leave the heightfield horizon out for now.** Take it up again if the fog is thinned, or if players get a high viewpoint such as aircraft.

## Consequences

- With the switch on, a mission's ground reaches the hills, at no extra loading, meshing or memory.
- While a chunk changes level, the one it replaces is drawn until the new mesh is ready, so the switch should leave no hole (`standing_in`, with a unit test; not yet watched on a long drive).
- **Before it goes on by default**, draws and triangles should come back under their targets, with the fourth level above or otherwise. It also needs a frame-time check in a browser, which has not been done.
- **Browser:** no new shader, texture or GPU feature, so it runs on WebGPU and WebGL2 alike.
- **wasm size:** a few dozen lines of code. Not measured; CI checks the 6.8 MB budget.
- **The simulation is untouched:** only the client's drawing changes.

## Follow-ups

| Item | When |
| --- | --- |
| A fourth level with 4 m cells, from about 700 m, or another cut in draws and triangles | Before `far_terrain` goes on by default |
| Dither between two levels when a chunk changes LOD | If the owner sees popping with `far_terrain` on |
| A heightfield ring from 1,024 m, from `Generator::column`, under the voxel ground's edge | If the fog is thinned |
| A far version of placed structures (`fate_game::structure`), so a base shows from afar. Edits need none: far chunks replay them already | With base building |
