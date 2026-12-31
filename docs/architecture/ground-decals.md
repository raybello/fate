# Ground decals

FATE-161 marks up the open world's ground. The roads get faded lane paint, cracks, potholes, oil stains and tyre skid marks. The wrecks, outposts and points of interest get scorch marks. The decals come from the world seed and are drawn as one instanced draw per frame within a budget, fading out with distance. They are presentation only: no sim system reads them, so no golden replay moves.

| | Without | With |
| --- | --- | --- |
| Road (paint, potholes, oil, cracks), 15:30 | ![Road without decals](../assets/img/fate-161/decals-road-off-day.jpg) | ![Road with lane paint, potholes, oil and cracks](../assets/img/fate-161/decals-road-on-day.jpg) |
| Road, 22:30 | ![Road without decals at night](../assets/img/fate-161/decals-road-off-night.jpg) | ![Road with decals at night](../assets/img/fate-161/decals-road-on-night.jpg) |
| Skid marks on a bend | ![Bend without decals](../assets/img/fate-161/decals-skids-off-day.jpg) | ![Bend with skid marks, potholes and cracks](../assets/img/fate-161/decals-skids-on-day.jpg) |
| Scorch at a point of interest | ![Ground without the scorch](../assets/img/fate-161/decals-scorch-off-day.jpg) | ![Scorch mark](../assets/img/fate-161/decals-scorch-on-day.jpg) |

![The road view, the camera orbiting](../assets/img/fate-161/decals-road.gif)

*`fate-client-native --decals-capture docs/assets/img/fate-161` (`world.sandbox`, seed 1, Medium, 1280 × 720).*


## Where it lives

| Part | Where | What |
| --- | --- | --- |
| Data | `data/ground_decals.ron` | the kinds' rates, sizes and strengths; distance and budget per preset (generated as code on wasm32) |
| Layout | `fate_world::ground_decals` | `layout(generator)`: every decal of the world, by 64 m cell, built once per seed and generator version and cached |
| Renderer | `Frame::draw_ground_decals`, `ground_decals.wgsl` | one instanced draw of a quad, alpha-blended over the opaque scene |
| Client | `decal_view.rs` (`fate-client-web`, shared with native) | gathers the cells around the camera, nearest first, within the distance and the budget |
| Capture | `fate-client-native --decals-capture <dir>` | the stills, GIF and cost table on this page |

Decals appear in the open-world scenes (`world.sandbox`, `test.roads.drive` and the others that build the world's foliage). `--no-decals` on the native client and `?decals=off` on the web turn them off.

## Placement

Every road is walked along its points ($s$ is the distance along it). The asphalt is `width_m` = 8 m across, and level across: the road's profile gives the height $h(s)$ and the grade along it.

| Kind | Where | Size | Count |
| --- | --- | --- | --- |
| Centre line (white, or yellow on half the roads) | a 3 m dash every 9 m, on the centre line | 3 × 0.14 m | 20 % worn away |
| Edge lines (white) | 0.35 m in from each edge, a piece per road step (8 m) | 8 × 0.12 m | 30 % worn away |
| Cracks | anywhere on the asphalt, any direction | 1.2 to 3.6 m | 110 per km |
| Potholes | anywhere on the asphalt | 0.6 to 1.7 m | 22 per km |
| Oil stains | near the middle of a lane | 0.8 to 2.4 m | 36 per km |
| Skid marks (a pair of tracks) | in a lane, along the road, in pieces of at most 4 m | 6 to 16 m long, 1.7 m across | 5 per km straight, up to 25 per km on bends |
| Scorch | at 90 % of the wrecks, half the outpost shacks and towers, and 6 within 30 m of each point of interest | 2 to 7 m | |

Paint keeps 25 to 70 % of its strength (edge lines 80 % of that). A skid's first and last pieces are drawn at 60 % strength, so the tracks fade in and out.

**Skids on bends.** Tries come at `per_km` × `bend_boost` = 25 per km. A try at a point whose road turns by $\theta$ radians over the next step is kept with probability $\min(1, 1/5 + \theta / 0.2)$. **Worked example:** on a straight road ($\theta = 0$), one try in five is kept, which gives 5 per km. On a bend turning 0.1 rad per step, $0.2 + 0.5 = 0.7$ of them are kept, which gives 17.5 per km.

**The surface under a decal.** Each decal is a flat rectangle on a plane through its centre. The plane rises by `grade` per metre along the decal and `cross` per metre across it. On the road the plane is the road's own, and a decal turned by $\varphi$ from the road gets
$$
\text{grade} = g\cos\varphi, \qquad \text{cross} = -g\,\sin\varphi
$$
from the road's grade $g$ (the road is level across). Scorch marks off the road take their plane from the generated ground: central differences of the column height over 40 % of the decal's size. Each quad sits `lift_m` = 3 cm above its plane and is drawn with a small depth bias, so it shows over the surface it lies on and stays hidden behind anything that stands on it.

A seed-1 world holds about 3,900 decals in 169 cells, at most 65 in one cell. Most are edge pieces (about 1,800) and dashes (about 1,200).

## Drawing

The client builds one `GroundDecalDraw` per decal it keeps: the unit quad's transform, whose x column is the length along the plane, z the width across, and y the plane's normal, plus kind, seed and strength. All of them go into one instance buffer and one `draw(0..6, 0..n)`, with no vertex buffer: the vertex shader makes the quad's corners from the vertex index. The pass runs after every opaque draw and before the sky, alpha-blended and depth-tested, and it writes no depth.

The fragment shader draws each kind procedurally in world metres, so every decal of a kind shares one scale:

| Kind | Pattern | Albedo | Roughness |
| --- | --- | --- | --- |
| Paint | soft-edged rectangle, worn away in patches by noise | white (0.62, 0.62, 0.58), yellow (0.62, 0.45, 0.08) | 0.65 |
| Crack | two layers of thin lines where noise crosses 0.5, thinning to the edge | near black | 0.95 |
| Pothole | a ragged hole darkening to its bottom, a broken grey rim | dark to near black | 0.9 |
| Oil | an irregular stain | near black | 0.72 in the middle, 0.88 at the edge (a glossier one caught the sky as a pale blob) |
| Skid | two tracks at ±62 % of the half width, streaked along their length | near black | 0.7 |
| Scorch | soot densest at the middle, a ragged edge | brown-black | 0.97 |

The decal is then lit like the ground under it: the scene's `shade()`, with shadows, ambient and fog. Its opacity is its pattern times its strength times the distance fade, which goes from 1 at three quarters of the draw distance to 0 at the distance.

## Budget

| Preset | Draw distance | Most drawn |
| --- | --- | --- |
| Low | 70 m | 600 |
| Medium | 140 m | 2,000 |
| High | 220 m | 4,000 |

The client gathers the cells whose nearest point lies within the draw distance, nearest first, and stops at the budget, so the farthest decals are the ones dropped. Whatever the count, it is one draw call. Each decal costs two triangles, and the fragment shader runs only on the pixels the decal covers. Pixels outside its pattern are discarded.

## Cost

Frame times on an Apple M1 Pro (Medium, 1280 × 720) with other workers building on the same Mac, so read the differences, not the absolute numbers.

**Desktop (Metal)**: `fate-client-native --decals-capture <dir> --frames 60` turns the decals off and on every other frame on one build. The numbers are medians of 60 frames each way ([`decals-cost.json`](../assets/img/fate-161/decals-cost.json)). The CPU times include reading each frame back for the capture.

| View | Decals drawn | GPU off | GPU on | (22:30) GPU off | GPU on |
| --- | --- | --- | --- | --- | --- |
| Road | 219 | 6.70 ms | 6.78 ms | 5.87 ms | 5.90 ms |
| Bend with skid marks | 168 | 6.85 ms | 6.74 ms | 5.87 ms | 5.89 ms |
| Scorch | 6 | 6.68 ms | 6.46 ms | 6.20 ms | 5.77 ms |

The differences are within the run's noise. However many decals there are, they take one draw call.

**Web (WebGPU, headless Chromium)**: `scripts/perf-web.mjs --scenes sandbox --seconds 20 --query "decals=<off|on>&time=<h>"`, three rounds interleaved, each value the median of the rounds. The sandbox's spawn is at a point of interest off the asphalt, so these runs see its scorch marks and a few road decals in the distance. The road views above carry the heavy load. *Missed* counts frames whose interval passed 17.5 ms.

| Scene | Hour | Decals | Median cost | p99 cost | p99 interval | Missed (of 1,080, per round) |
| --- | --- | --- | --- | --- | --- | --- |
| `world.sandbox` | 15:30 | off | 10.8 ms | 16.3 ms | 16.7 ms | 0, 1, 0 |
| `world.sandbox` | 15:30 | on | 10.7 ms | 15.7 ms | 16.7 ms | 0, 0, 0 |
| `world.sandbox` | 22:30 | off | 9.4 ms | 15.7 ms | 16.7 ms | 0, 0, 0 |
| `world.sandbox` | 22:30 | on | 9.5 ms | 16.4 ms | 16.7 ms | 0, 1, 1 |
| `activity.scrapyard_brawl` | — | (none) | 4.6 ms | 9.7 ms | 16.7 ms | 0, 0, 0 |

Brawl has no decals; its row shows the build holds 60 fps there.

![Decals on WebGPU at the sandbox spawn](../assets/img/fate-161/decals-web-webgpu.jpg)

*`?scene=world.sandbox&time=15.5` on WebGPU: scorch marks around the spawn point (the overlay shows the first seconds after load).*


## Known limits

- **Dug ground keeps its decals in place.** A decal stays at the generated surface's height. Where the terrain is dug or blasted, the decal no longer lies on the ground. The depth test hides a decal inside a raised mound, but over a crater the decal floats above it. Roads are rarely dug in play; a later step can drop the decals of edited cells.
- **Decals are flat rectangles.** A scorch mark on rough ground can float or sink a little at its edges. They are laid only where the ground is smooth: near roads, wrecks and outposts.

## Tuning

Every number on this page is in `data/ground_decals.ron`. After editing it, run `cargo test -p fate-world ground_decals`: the test checks that the generated wasm32 copy matches the file.
