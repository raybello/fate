# Water

FATE-137 gives Fate water: the placed river, its ford on the settlement road, and the wild rivers. Before it, rivers were dry channels carved in the terrain. Water is render only. No sim system reads it, so it moves no golden replay.

The techniques come from the public sources the Plane item names: NVIDIA's *GPU Gems*, chapter 1, "Effective Water Simulation from Physical Models" (Finch, 2004), for the waves, and LearnOpenGL's PBR chapters for the shading. jmermar's Vulkan-Water-Renderer shows how they fit together; it has no licence, so Fate takes the ideas only and copies no code.

| Before (no water) | After |
| --- | --- |
| ![The ford before: a dry mud channel and a bare rock ford](../assets/img/fate-137/ford-before.jpg) | ![The ford after: water in the channel and over the ford](../assets/img/fate-137/ford-after.jpg) |

*`fate-client-native --scene world.ford --hud off`, with and without `--no-water`.*

![The river at the ford, the waves drifting downstream](../assets/img/fate-137/water-ford.gif)

*`fate-client-native --water-capture docs/assets/img/fate-137`.*

??? warning "Differences from Plane (FATE-137)"
    - **No indirect draws and no compute.** The renderer runs at `downlevel_webgl2` limits, so the web's WebGL2 path has neither, and WebGPU has no multi-draw-indirect. Each terrain chunk's mesh job also builds that chunk's water. The water is culled on the CPU like terrain, with one `draw_indexed` per visible water chunk: 35 in the ford view, out of the 222 resident chunks around it that hold water. With the chunks already chosen on the CPU, an indirect path would add code and save nothing.
    - **The environment light is the analytic sky.** Fate has no cubemap: the reflection is `sky_color(reflect(v, n))`, the same sky the scene draws.
    - **Depth tint and foam come from the bed, not the depth buffer.** Each water vertex carries the depth to the bed under it, so no depth copy is needed. Today the depth buffer is multisampled and discarded, and WebGL2 cannot sample multisampled depth.
    - **No refraction.** The water is blended over the scene behind it; refraction would need a copy of the scene colour.
    - **The LOD is the terrain's.** Water follows its chunk's LOD (1, 2 or 4 m spacing), and per-pixel normals keep far chunks fine.
    - **One level for the whole river, so the ford holds 0.35 m.** The surface stands 0.15 m below the uncut ground everywhere. It is continuous from the 3 m channel over the ford, whose 0.5 m cut then holds 0.35 m of water. A separate ford level stood 0.75 m above the river beside it, and the surface stepped at the join.

## Where water stands

The generator knows how deep each river column was cut (`fate_world::worldgen::Generator::column`): the wild rivers' cut, reduced where the town, the settlement pad and the road fill it back, plus the placed river's. The water surface stands a freeboard $b$ below the ground before the cut:

$$
y_\text{water} = (y_\text{bed} + c) - b, \qquad \text{water where } y_\text{water} - y_\text{bed} \ge d_\text{min}
$$

where $c$ is the cut, $b$ = `freeboard_m` and $d_\text{min}$ = `min_depth_m` (`data/water.ron`). The surface is therefore level across a channel, and it follows the river's own slope along it.

**Worked example.** The placed river is cut $c = 3$ m into ground at $y = 100$ m, so the bed is at 97 m. With $b = 0.15$ m, the surface stands at $97 + 3 - 0.15 = 99.85$ m: 2.85 m deep in the middle. On the bank, where the cut fades to 0.5 m, the bed is at 99.5 m and the water there is 0.35 m deep. Where the cut is under 0.2 m, the water would be less than $d_\text{min} = 0.05$ m deep, so the column is dry. The ford is cut 0.5 m into the road, so its water is $0.5 - 0.15 = 0.35$ m deep, at the same level as the river beside it.

## The grid, its chunk and its LOD

```mermaid
flowchart LR
  col["generator columns<br/>(bed, water level, flow)"] --> grid["WaterGrid on the chunk<br/>every 2nd sample: 17 × 17"]
  grid --> job["mesh job (workers)<br/>terrain + water"]
  job --> up["upload_water_mesh"]
  up --> draw["draw_water: CPU-culled,<br/>one draw per chunk"]
  subgraph lod["LOD = the chunk's"]
    l0["LOD 0: 16 m chunk, 1 m spacing"]
    l1["LOD 1: 32 m, 2 m"]
    l2["LOD 2: 64 m, 4 m"]
  end
  grid -.-> lod
```

- **Which layer keeps it.** A chunk column holds several layers, and a sloped bank can carry its water from one layer into the next. Every layer of the column works out the same layer for it: the one holding the lowest bed among its water samples. Only that layer keeps the grid. It always holds a surface, so it is always meshed, and the water is drawn once.
- **The mesh.** Dry samples next to water take the mean level of their wet neighbours, so the surface reaches just past the waterline and the bank hides its edge. Each vertex carries its depth (negative past the waterline, where the shader fades the edge) and the downhill direction of the uncut ground. The direction comes from the generator's columns on both sides of each sample, so neighbouring chunks agree on their shared edge.
- **Saved worlds.** A chunk built from a saved snapshot keeps no water, so the generator rebuilds its grid (`ChunkSource::water`).
- **Digging.** The level is the generator's. Digging a bank or the bed changes the ground but not the level, and the grid covers only the columns the generator gave water. A bank dug lower does not flood, and a bed dug deeper shows deeper water. A dug channel elsewhere stays dry; Mission 2's channels get their own water in a later FATE-137 PR.
- **Caves.** Cave strength fades to nothing under river columns, and `no_cave_opens_under_water` checks 133 water columns over cave districts on three seeds. None has cave air 0.25 to 2 m under its bed, so no water is ever seen from inside a cave or tunnel.

## Waves

The surface is a sum of sines with fractional Brownian motion (*GPU Gems*, equation 1 onwards). Octave $i$ has amplitude $a\,p^{i}$ and wavelength $\lambda / \ell^{i}$, and its direction is turned $i\theta$ from a steady wind:

$$
h(\mathbf{x}, t) = \sum_{i=0}^{n-1} a\,p^{i} \sin\!\big(k_i(\mathbf{d}_i \cdot \mathbf{x} - c_i t) + \varphi_i\big),
\qquad k_i = \frac{2\pi \ell^{i}}{\lambda},\quad c_i = c\sqrt{\lambda_i / \lambda}
$$

The phase speed falls with the square root of the wavelength, as on deep water, so short ripples are slower than the long swell. The normal comes from the same sum's derivatives:

$$
\mathbf{n} = \operatorname{normalize}\!\left(-\frac{\partial h}{\partial x},\ 1,\ -\frac{\partial h}{\partial z}\right),
\qquad \frac{\partial h}{\partial x} = \sum_i a\,p^{i} k_i d_{i,x} \cos(\cdot)
$$

- The vertex shader displaces the surface by the first `vertex_octaves`; the fragment shader takes the normal from all `octaves`, per pixel.
- An octave shorter than about four pixels fades out (the footprint from `fwidth`), so distant water does not alias into streaks.
- The waves die out over the last 0.6 m towards a bank.
- The flow drifts the pattern downstream as a two-phase flow map. Each phase drifts for 6 s and starts again, and the two cross-fade half a period apart, so the drift never stretches the pattern however long the game runs.

**Worked example.** The river's octaves ($a$ = 0.05 m, $\lambda$ = 7 m, $p$ = 0.62, $\ell$ = 1.85):

| Octave | Amplitude (m) | Wavelength (m) |
| --- | --- | --- |
| 0 | 0.050 | 7.00 |
| 1 | 0.031 | 3.78 |
| 2 | 0.019 | 2.05 |
| 3 | 0.012 | 1.11 |
| 4 | 0.007 | 0.60 |
| 5 | 0.005 | 0.32 |

At most they add up to $\sum a\,p^i = 0.124$ m. The vertex shader moves the surface by the first three, at most 0.100 m. Each octave's peak slope $a k$ grows as its wavelength shrinks: octave 0 gives $0.05 \times 2\pi / 7 = 0.045$, octave 5 gives $0.0046 \times 2\pi / 0.32 = 0.089$. The long octaves give the surface its height; the short ones give it its texture.

```mermaid
xychart-beta
    title "River wave octaves: amplitude (bars, mm) and wavelength (line, dm)"
    x-axis ["0", "1", "2", "3", "4", "5"]
    y-axis "mm / dm" 0 --> 75
    bar [50, 31, 19, 12, 7, 5]
    line [70, 37.8, 20.5, 11.1, 6.0, 3.2]
```

## Shading

The fragment shader works in linear HDR, like the rest of the scene pass:

- **Fresnel:** Schlick, with $F_0 = 0.02$ for water: $F = F_0 + (1 - F_0)(1 - \mathbf{n}\cdot\mathbf{v})^5$.
- **Reflection:** the sky in the mirror direction, $\text{sky}(\operatorname{reflect}(-\mathbf{v}, \mathbf{n}))$, dimmed in shadow. This is the image-based light.
- **Sun:** Cook-Torrance GGX (`ggx_specular`), with roughness 0.06 for the river.
- **Body:** light scattered back out of the water, from shallow to deep over `absorb_m`: $\text{mix}(\text{shallow}, \text{deep}, 1 - e^{-d / d_a})$.
- **Opacity:** $\max(\text{mix}(0.32, 0.96, 1 - e^{-d / d_a}), F)$, so the bed shows through the shallows and deep water is nearly opaque. The edge fades where the surface meets the bank.
- **Foam:** where the water is shallower than `foam_depth_m`, broken up by noise drifting with the flow.
- **Fog:** `apply_fog`, as for everything else.

The water is drawn in the scene pass after the sky and before the particles, alpha blended, tested against depth but not writing it.

## Performance

Water costs about 0.3 ms of GPU time where it fills much of the view, and nothing measurable elsewhere. Its CPU work is the mesh, 0.006 ms per chunk on the mesh job's worker, and its draws.

**GPU.** `fate-client-native --water-gpu` renders the ford view with and without water on one build, alternating every frame so load on a shared machine falls on both alike. At 1280 × 720 on an M-series Mac it reads 0.17 to 0.50 ms over three runs, median 0.32 ms, of a 5.1 to 5.8 ms frame. Two savings keep it down:

- The octave loop stops at the first octave shorter than two pixels, since every later octave is shorter still and would fade to nothing.
- The flow map takes a single sample near either end of its cross-fade. The phase depends on time only, so every pixel takes the same branch.

**Frame time against main.** These are medians over runs of the FATE-131 profilers, before (main at 6ec1f76, the last commit without water) and after, on an M-series Mac shared with three other builds. Load on that machine moves frame times more than water does, so the runs interleave before and after, and the table says which window each comes from.

Native, m1 and m2, five pairs back to back in the quietest window of the day (load average 4 to 13 on 10 cores), ms:

| Scene | p50 before | p50 after | p99 before | p99 after | Frames over 16.7 ms, before | after | GPU p50 before | after |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| m1 | 6.37 | 6.15 | 12.62 | 12.69 | 17 | 14 | 6.23 | 6.05 |
| m2 | 5.49 | 5.99 | 11.46 | 11.91 | 15 | 15 | 5.46 | 5.95 |

m2 costs 0.5 ms more at p50, all of it GPU: its drive keeps the river in view. Every other scene is unchanged within the noise.

Web, WebGPU, median of three runs each, ms (the page's main-thread time; a missed vsync is an interval over 25 ms):

| Scene | p50 before | p50 after | p99 before | p99 after | Missed vsyncs before | after |
| --- | --- | --- | --- | --- | --- | --- |
| m1 | 2.7 | 2.7 | 18.7 | 18.3 | 50 | 44 |
| m2 | 2.5 | 2.5 | 17.2 | 17.1 | 49 | 53 |
| camp | 2.7 | 3.1 | 27.0 | 27.4 | 77 | 59 |
| fleet | 8.6 | 8.4 | 97.9 | 96.7 | 85 | 89 |
| drones | 1.4 | 1.4 | 5.5 | 5.4 | 4 | 4 |
| dig | 1.9 | 2.1 | 14.1 | 14.0 | 4 | 5 |
| ford | 1.0 | 1.2 | 9.1 | 9.3 | 5 | 4 |

Web, WebGL2: camp in five pairs and m2 in three, back to back. The load average was 10 to 35, so both sides are slow. After is no slower than before:

| Scene | p50 before | p50 after | p99 before | p99 after |
| --- | --- | --- | --- | --- |
| camp | 15.7 | 7.4 | 46.9 | 47.5 |
| m2 | 17.7 | 10.9 | 38.0 | 31.4 |
| ford (three runs each, load 15 to 30) | 2.3 | 2.5 | 19.2 | 17.5 |

```mermaid
xychart-beta
    title "Native p50 frame time, quietest window, ms (before, after)"
    x-axis ["m1 before", "m1 after", "m2 before", "m2 after"]
    y-axis "ms" 0 --> 8
    bar [6.37, 6.15, 5.49, 5.99]
```

**Budgets** (`perf-budgets.toml`):

| Budget | Where | Value | Measured | Enforced |
| --- | --- | --- | --- | --- |
| `world.water_mesh_ms` | perf job (`water_bench`) | 0.05 ms | 0.006 ms | yes |
| `world.water_resident_chunks` | perf job (`water_bench`) | 300 | 222 | yes |
| `gpu.water_draws` | visual job (`--water-gpu`, lavapipe) | 60 | 35 | yes |
| `gpu.water_ratio_lavapipe` | visual job (`--water-gpu`, lavapipe) | 1.2 | — | no: lavapipe rasterises on the CPU, and water is within its noise |
| `gpu.water_ms_metal` | macOS job (`--water-gpu`, 1280 × 720) | 1.0 ms | 0.32 ms | yes, on main and nightly |

`world.water_resident_chunks` counts the chunks with water that the residency manager keeps around the ford, so it bounds a frame's water draws without a GPU. `gpu.water_ms_metal` has room for the larger frame and the runner's virtual GPU. If it fails, main's macOS badge goes red, and the PR that caused it gets a fix. `--water-gpu` records `timing`: a runner without timestamp queries would read 0, so check it if the number looks too good.

## Parameters

--8<-- "reference/generated/water.md"

## Tests

- `cargo test -p fate-world water`:
  - the data file parses;
  - only the layer of the lowest bed keeps the grid;
  - the mesh is flat, reaches past the waterline and runs edge to edge.
- `cargo test -p fate-world worldgen`:
  - `the_ford_and_the_river_hold_water`, on four seeds: the ford holds its 0.35 m; the river is about 2.85 m deep and level across, to within 0.5 m; the surface steps by less than 0.25 m from the ford into the river.
  - `no_cave_opens_under_water`.
- `cargo test -p fate-render every_shader`: `water.wgsl` validates and translates to WebGL2's GLSL.
- `cargo test -p fate-tools water`: the generated parameter table.
- The visual check renders `world.ford` as `ford.png` (`tests/visual/`).
