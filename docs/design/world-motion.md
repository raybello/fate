# The world in motion (FATE-128)

The open world moves: trees and grass in the wind, grass and bushes bending
under vehicles, dust and mud thrown up behind them (tyre tracks follow
with the weather's ground decals), and clouds drifting across a sky with
stars and a phased moon at night. All
of it is cosmetic. Nothing here reaches the simulation, so no golden replay
moves, and two clients may see a gust at different moments.

## Wind

![Trees beside a plains road in a 16 m/s gale with strong gusts](../assets/img/world/wind-gale.gif)

| No wind | Breeze (the default, 4 m/s) | Gale (16 m/s, gusts 0.8) |
| --- | --- | --- |
| ![](../assets/img/world/wind-calm.gif) | ![](../assets/img/world/wind-breeze.gif) | ![](../assets/img/world/wind-gale.gif) |

| Grass in the breeze | Grass in the gale |
| --- | --- |
| ![](../assets/img/world/wind-grass-breeze.gif) | ![](../assets/img/world/wind-grass-gale.gif) |

**One field.** The renderer holds one wind: the bearing it blows towards,
its mean speed and its gust strength (`fate_render::wind::Wind`). The game
sets it with `Renderer::set_wind`, from the weather state once that lands
(`Wind::along` takes the weather's ground-plane direction); until then
`WindParams::BUILTIN`'s default blows. The wind goes to the shaders in three
`vec4`s, in the scene globals and in each shadow cascade's uniform, so a
tree's shadow sways with the tree.

**Gusts** are patches of value noise `gust_scale_m` across. Each frame the
renderer moves the pattern downwind by the wind speed times
`gust_speed_scale`, so a gust is seen crossing a field and then a wood.
Inside a gust the speed is up to $1 + g$ times the mean, with $g$ the gust
strength.

**Bend.** A vertex $h$ m above the plant's base, in a wind of speed $v$ (gust
included), bends by

$$b = \min\left(s \left(\frac{h}{10}\right)^2 \operatorname{clamp}\left(\left(\frac{v}{v_\text{ref}}\right)^2,\ i,\ 6\right),\ 0.7\,h\right)$$

with $s$ the species' `sway_m` (`data/foliage.ron`), $v_\text{ref}$
`ref_speed_mps` and $i$ `idle`. The square of the height is a cantilever's
shape; the square of the speed is the drag. `idle` keeps a still day
moving a little, the clamp at 6 keeps a gale from folding a tree flat, and
the 70 % cap keeps grass leaning instead of lying down. A share `lean` of
the bend is a steady lean downwind; the rest swings at two frequencies,
with a smaller swing across the wind. The phase comes from where the plant
stands plus a wave that runs downwind, so a field of grass ripples and a
wood does not sway in step. The vertex drops by about $b^2 / 2h$ so a trunk
keeps its length.

**Flutter.** Branches and leaves add a faster motion (`flutter_hz`) that
grows with the vertex's distance from the trunk axis $r$ and its height:
`flutter_m` $\cdot\, r \cdot h/10 \cdot \sqrt{\text{force}}$. A trunk
(near the axis) does not flutter; the crown's tips do. Grass tufts are too
small to flutter; they wave.

**Impostors** (far trees as cards) can call the same `wind_offset` in
`wind.wgsl` with the card vertex's height and no distance from the trunk,
so a far tree sways with the near ones. They are not drawn yet; the LOD
chains work wires them.

### Parameters (`WindParams::BUILTIN`, `crates/render/src/wind.rs`)

A Rust constant rather than a `data/*.ron` file: parsing a table would
put its deserialiser in the web build, which sits at its size budget.

| Field | Value | Meaning |
| --- | --- | --- |
| `default` | 60°, 4 m/s, gust 0.5 | The wind until the weather sets one: bearing towards (0 = −Z, 90 = +X), speed, gust strength |
| `ref_speed_mps` | 6.0 | The speed at which a plant bends by its `sway_m` |
| `idle` | 0.15 | The share of that bend kept with no wind |
| `lean` | 0.45 | The share of the bend that is a steady lean downwind |
| `gust_scale_m` | 45 | Gust patch size, m |
| `gust_speed_scale` | 1.2 | Gusts travel at the wind speed times this |
| `flutter_m` | 0.05 | Flutter 1 m from the trunk at the top of a 10 m tree in the reference wind, m |
| `flutter_hz` | 2.2 | Flutter frequency |
| `max_speed_mps` | 30 | Speeds are clamped to this |

Each species' `sway_m` stays in `data/foliage.ron`, for example young
birch 0.45, birch 0.35, pine 0.25, oak and spruce 0.2, pinyon 0.1, dead tree
0.05, meadow bush 0.25, scrub 0.2, and grass 60 (it is measured at 10 m up,
and a tuft is half a metre tall). Rocks and roadside props are 0: still.

### Cost

The wind is a few dozen more ALU instructions per foliage vertex (noise
for the gust, the bend, the flutter) in the lit and shadow passes, and
three `vec4`s of uniforms. No CPU work beyond moving the gust offset.
Measured as five interleaved pairs, main against the wind, on the same
machine under the same load (an M1 Pro, Medium preset, 1800 frames each);
the difference is the median of the paired differences, since absolute
times on a shared machine are not comparable across days. The night rows
held `world.sandbox` at 22:30 and Brawl was `activity.scrapyard_brawl`
(an empty yard); the profilers' own `night` (midnight) and `brawl` (12
bots) scenes landed on main afterwards.

**Desktop** (`fate-client-native --perf-capture`, 1920 × 1080, Metal):

| Scene | GPU p50 main → wind | GPU p99 | Paired Δ GPU p50 | Paired Δ CPU p50 |
| --- | --- | --- | --- | --- |
| World sandbox, day | 6.62 → 6.72 ms | 10.59 → 10.94 ms | +0.09 ms | +0.14 ms (noise: no CPU change) |
| World sandbox, night | 5.16 → 4.55 ms | 9.92 → 9.45 ms | −0.60 ms (noise) | +0.02 ms |
| Scrapyard Brawl | 2.89 → 3.93 ms | 7.27 → 7.75 ms | +0.12 ms | −0.08 ms |

**Web** (`scripts/perf-web.mjs`, WebGPU in headless Chromium, 1920 × 1080):

| Scene | Main-thread p50 main → wind | p99 | Frame interval p99 | Missed vsyncs (of 1,680) |
| --- | --- | --- | --- | --- |
| World sandbox, day | 10.6 → 10.8 ms | 13.9 → 14.0 ms | 16.7 → 16.7 ms | 1 → 1 |
| World sandbox, night | 9.7 → 9.7 ms | 13.4 → 13.2 ms | 16.7 → 16.7 ms | 1 → 1 |
| Scrapyard Brawl | 4.7 → 4.6 ms | 6.5 → 6.5 ms | 16.7 → 16.7 ms | 0 → 0 |

About 0.1 ms of GPU time where the trees and grass are (the sandbox by
day), inside the 16.7 ms frame on both clients; Brawl has no foliage and
moves only within noise. The wasm grows by 0.003 MB gzip (7.006 of 7.2).

### Capturing

```sh
fate-client-native --wind-capture docs/assets/img/world
```

writes the GIFs and stills above, headless in `world.sandbox` at the High
preset: the plains roadside with the most trees, in no wind, the breeze and
the gale, and the grass beside it. It then drives the pickup through the
grass for the press GIF and stills below and writes `press-gpu.json`, then
the dust and mud drives (`trail-*.gif`, `trail-gpu.json`).

## Vehicles in the grass

![The pickup drives through a bush and the grass: the bush flattens under it and stands back up behind](../assets/img/world/press-drive.gif)

| The same frame, pressing off | Pressing on |
| --- | --- |
| ![](../assets/img/world/press-off.jpg) | ![](../assets/img/world/press-on.jpg) |

**Circles.** Every frame the client hands the renderer the circles its
vehicles press (`Renderer::press_foliage`): one per wheel, of its rolling
radius times `wheel_scale`, and one for the body between the wheels, of half
the track times `body_scale`. The renderer remembers each wheel's circle
every `sample_s` (a parked wheel refreshes its circle instead of stacking
copies), and a remembered circle fades over `recover_s` with a smoothstep,
so the plants behind a vehicle stand back up, quickly at first, then
settling. The body presses only while it is there. The nearest 48 circles
within `reach_m` of the camera go to the lit shader in the scene globals,
with the box around them.

**Bend.** Only grass and bushes are pressed (`Frame::draw_pressable_foliage`);
trees and props are not, so a trunk beside a pickup does not kink. A vertex
outside the box, or above `max_height_m`, costs one test. Inside it, each
circle presses fully within 70 % of its radius and fades to nothing half
the vertex's height beyond it, so a tall bush leans away before the wheel
reaches it. The vertex goes down by `flatten` times its height and out from
the circles by `push` times its height, and a pressed plant keeps only a
fifth of its wind motion. Shadows are not pressed (a flattened tuft's
shadow stays where it was, under the vehicle's own).

### Parameters (`MotionParams::BUILTIN.press`, `crates/render/src/press.rs`)

| Field | Value | Meaning |
| --- | --- | --- |
| `wheel_scale` | 2.0 | A wheel presses a circle of its rolling radius times this |
| `body_scale` | 1.25 | The body presses a circle of half its track times this |
| `sample_s` | 0.2 | How often each wheel's circle is remembered, s |
| `recover_s` | 4.0 | How long a remembered circle takes to fade, s |
| `reach_m` | 60 | Only circles this close to the camera count, m |
| `flatten` | 0.85 | How far a fully pressed vertex goes down, times its height |
| `push` | 0.8 | How far it goes out from the circles, times its height |
| `max_height_m` | 2.5 | Vertices above this are not pressed |

### Cost

The press is a CPU walk over the vehicles' wheels and a sort of at most
512 remembered circles, and in the vertex shader a box test per pressable
vertex and a loop over the circles inside it. Measured against the wind
branch, as for the wind:

**Worst case** (`--wind-capture`, the pickup driving through grass with
its trail in view, High preset, 1280 × 720, Metal): pressing on and off in
alternating blocks of ten frames, 420 frames: GPU p50 **7.53 ms on, 7.50 ms
off** (+0.03 ms), p99 12.5 and 14.1 ms.

**Desktop** (`--perf-capture`, 1920 × 1080, Metal, five interleaved pairs;
night ten, the machine's load average was 14 to 27):

| Scene | GPU p50 before → after | Paired Δ GPU p50 | Paired Δ CPU p50 |
| --- | --- | --- | --- |
| World sandbox, day | 6.62 → 6.63 ms | +0.04 ms | −0.01 ms |
| World sandbox, night | 5.37 → 5.50 ms | +0.18 ms | +0.19 ms (noise; −0.03 ms over the second five) |
| Brawl (12 bots) | 3.51 → 3.59 ms | +0.00 ms | +0.02 ms |

**Web** (`perf-web.mjs`, WebGPU, headless Chromium, 1920 × 1080, five
interleaved pairs):

| Scene | Main-thread p50 | p99 | Interval p99 | Missed vsyncs (of 1,680) |
| --- | --- | --- | --- | --- |
| World sandbox, day | 10.3 → 10.2 ms | 13.5 → 13.9 ms | 16.7 → 16.7 ms | 0 → 0 |
| World sandbox, night | 9.3 → 9.3 ms | 12.5 → 13.1 ms | 16.7 → 16.7 ms | 0 → 0 |
| Brawl (12 bots) | 4.4 → 4.3 ms | 5.9 → 6.0 ms | 16.7 → 16.7 ms | 0 → 0 |

The tuning is a Rust constant, like the wind's, so the web build gains no
RON parse; the shader loop and the CPU walk are all it adds to the wasm.

## Wheel trails

| Dust behind the pickup in the grass | The same drive on wet ground |
| --- | --- |
| ![](../assets/img/world/trail-dust.gif) | ![](../assets/img/world/trail-mud.gif) |

**Per wheel.** Every frame the client (`trail_view.rs`) looks at each wheel
on the ground within `reach_m` of the camera: its ground speed (from where
it was last frame), its slip ($|\kappa| + |\tan\alpha|$, at most 2) and the
surface its tyre reports. On dirt (which covers grass), sand and rock it
sheds dust at

$$\text{rate} = (v - v_\min)\ \text{per\_mps}\ (1 + \text{slip\_boost}\cdot\text{slip})$$

particles a second, in bursts every `burst_s`. A puff starts at the contact
patch, goes up at `lift_mps`, back against the wheel's motion and along the
wind, grows from its birth size to its death size and
fades; sizes scale from a third at a standstill to full at
`full_speed_mps`. The colour is the surface's: brown on dirt, pale on sand,
a faint grey on rock. Asphalt raises none.

**Wet ground.** On mud, and on all soft ground once the weather state's
soak passes a half (`TrailView::wet`, set from the weather state in a later slice; the
capture sets it to 1), the wheels throw dark clods up and back instead,
which fall under gravity.

**Budget.** The total across every wheel is capped at `max_per_s` times the
preset's VFX density (so Low makes 40 %); over it, all wheels thin out
together. The particles live in the renderer's existing alpha pool (2,048
to 16,384 by preset, 4,096 on WebGL2). Trails run in the open world.

The ambient dust (`data/ambient.ron`) now drifts along the same wind as the
trees.

**Tyre tracks** on soft ground (a fading ring buffer of decals) come in a
later slice, drawn through the weather work's instanced ground-decal pass
(PR 343).

### Parameters (`TrailParams::BUILTIN`, `crates/render/src/trails.rs`)

| Field | Value | Meaning |
| --- | --- | --- |
| `reach_m` | 120 | Only wheels this close to the camera leave trails |
| `burst_s` | 0.05 | Seconds between bursts |
| `max_per_s` | 360 | Most particles a second in all (times the preset's VFX density) |
| `full_speed_mps` | 18 | Puffs reach full size at this speed |
| `dust.min_speed_mps`, `per_mps`, `slip_boost` | 2.5, 2.2, 2.5 | The rate above |
| `dust.size_m`, `life_s` | 0.7 → 3.2 m, 1.4–3.0 s | Puff size at birth and death, lifetime |
| `dust.rise`, `drag`, `lift_mps`, `behind`, `wind` | −0.08, 0.9, 0.8, 0.18, 0.5 | Motion: rise, drag, start up, back, with the wind |
| `dust.dirt`, `sand`, `rock` | RGBA | Colour and opacity per surface |
| `mud.min_speed_mps`, `per_mps`, `slip_boost` | 1.5, 6.0, 4.0 | The rate on wet ground |
| `mud.size_m`, `life_s`, `lift_mps`, `behind`, `color` | 0.16 → 0.10 m, 0.5–0.9 s, 2.8, 0.35 | Clods |

### Cost

The CPU side is a walk over the vehicles' wheels and a few bursts a frame.
The profilers' reference scenes have no vehicle moving on open-world dirt,
so trails cost nothing there. At their worst, the pickup at full throttle
through the grass (`--wind-capture`, High, 1280 × 720, Metal, trails on
and off in alternating one-second blocks, each measured once its particles
have built up): GPU p50 **8.47 ms on, 8.46 ms off**, with about 240 live
dust particles.

## Sky

| Dawn | Noon |
| --- | --- |
| ![](../assets/img/world/sky-dawn.jpg) | ![](../assets/img/world/sky-noon.jpg) |
| **Dusk** | **Night** |
| ![](../assets/img/world/sky-dusk.jpg) | ![](../assets/img/world/sky-night.jpg) |

![Clouds drifting over the road in a 30 m/s wind, looking up](../assets/img/world/sky-drift.gif)

The sky's colours are not this page's: the zenith, horizon, haze and fog
come from the lighting and the world look (`data/lighting.ron`,
`data/world_look.ron`), and the sky pass only adds to them.

**Clouds** are one 2.5D layer `base_m` above the camera. For each sky pixel
the view ray meets the layer at a point; three octaves of value noise there,
drifting along the wind at its speed times `drift`, cut by the cover, give
the cloud's density. Two more octaves a step towards the light say how much
thinner the cloud is that way, which lights it: bright on the side facing
the sun, grey in its body, with a silver edge where thin cloud lies in front
of the sun. At night the moon lights it instead, dimmer and bluer. The layer
fades into the horizon colour with distance and covers the sun, the moon and
the stars. Cover comes from `SkyParams::BUILTIN.cover` in the open world (the weather
state's once it lands, `Renderer::set_cloud_cover`); missions keep a clear
sky.

**Cloud shadows.** Each frame the CPU fills a 24 × 24 grid of 250 m cells
around the camera with the sunlight left past the clouds, using the same
noise as the shader (`fate_render::sky::cloud_density`), where the ray from
the ground to the sun meets the layer. The lit and terrain vertex shaders
look it up bilinearly (`cloud_shadow` in `common.wgsl`) and the fragment
multiplies the sunlight by it, with `shadow` the most a thick cloud blocks;
water looks it up per pixel. The volumetric pass (PR 337) can multiply its
sun term by the same `cloud_shadow(world)` for shafts through the gaps. In
today's hazy look the shadows are soft and kilometres across, so they read
as whole fields dimming rather than edges:

| Noon, clouds and their shadows | The same frame, a clear sky |
| --- | --- |
| ![](../assets/img/world/sky-shadow-on.jpg) | ![](../assets/img/world/sky-shadow-off.jpg) |

**Stars** fill at most one cell in a longitude and latitude grid of about
0.35°; `density` of the cells hold one, brighter ones rarer, in a blue-white
to warm tint, twinkling a little and thinning into the horizon haze. They
show only where the sky itself has gone dark (so dusk has none) and fade as
the sun rises.

**The moon** is a lit sphere: each point of the disc is shaded by the sun's
direction, so its phase follows the angle between them, with a little dark
noise for the maria.

### Parameters (`fate_render::sky::SkyParams::BUILTIN`)

| Field | Value | Meaning |
| --- | --- | --- |
| `cover` | 0.45 | Cloud cover in the open world until the weather sets it (0 clear, 1 overcast) |
| `base_m` | 1400 | The layer's height above the camera, m |
| `scale_m` | 2400 | The largest cloud features, m |
| `drift` | 2.5 | Clouds drift along the wind at its speed times this |
| `opacity` | 0.95 | The thickest cloud's opacity |
| `shadow` | 0.6 | The sunlight a thick cloud blocks on the ground |
| `stars` | 1.0 | Star brightness on a clear night |
| `density` | 0.035 | Share of sky cells with a star |

### Cost

The sky pass is the full-screen sky, drawn only where nothing else wrote
depth: five octaves of noise per sky pixel. The cloud shadows are a 576-cell
grid on the CPU and one bilinear lookup per vertex.

**Worst case** (`--sky-capture`, 1920 × 1080, Metal, the road with much of
the view sky, clouds on and off in alternating blocks): GPU p50 **9.82 ms
on, 9.57 ms off (+0.25 ms)** at noon; **+0.10 ms** at night, when there are
no cloud shadows. Earlier versions cost +0.80 ms (cloud shadows from noise
per pixel) and +0.52 ms (noise per vertex): hence the grid.

**Desktop** (`--perf-capture`, 1920 × 1080, Metal, five interleaved pairs,
before = the trails branch):

| Scene | GPU p50 before → after | Paired Δ GPU p50 | Paired Δ CPU p50 |
| --- | --- | --- | --- |
| World sandbox, day | 6.60 → 6.86 ms | +0.16 ms | +0.01 ms |
| World sandbox, night | 5.57 → 5.28 ms | +0.06 ms | +0.30 ms (noise: no CPU work at night beyond the grid) |
| Brawl (12 bots, no clouds) | 3.88 → 3.23 ms | +0.10 ms (noise) | +0.09 ms |

**Web** (`perf-web.mjs`, WebGPU, headless Chromium, 1920 × 1080, five
interleaved pairs; the browser gives no GPU timer, so the desktop GPU rows
above stand in for the 0.3 ms web budget on the same M1 Pro):

| Scene | Main-thread p50 | p99 | Interval p99 | Missed vsyncs (of 1,680) |
| --- | --- | --- | --- | --- |
| World sandbox, day | 10.2 → 10.3 ms | 13.4 → 13.5 ms | 16.7 → 16.7 ms | 0 → 0 |
| World sandbox, night | 9.2 → 9.3 ms | 12.8 → 12.9 ms | 16.7 → 16.7 ms | 0 → 0 |
| Brawl | 4.3 → 4.3 ms | 6.0 → 5.8 ms | 16.7 → 16.7 ms | 0 → 0 |

The sky adds no table parse to the web build (its tuning is a Rust const,
like the wind's), so the wasm grows only by the sky code; CI's size check
reports it against the 7.2 MB budget.

### Capturing

```sh
fate-client-native --sky-capture docs/assets/img/world
```

writes the four hours, the drift GIF, the shadow pair and `sky-gpu.json`.
