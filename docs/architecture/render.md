# render

!!! abstract "Status: Phase 1 renderer features (FATE-30)"
    `fate-render` is an HDR forward renderer on wgpu 31. It runs natively
    (Metal, Vulkan, DX12) and in the browser (WebGPU, with a WebGL2 fallback).
    It draws cascaded shadows, metallic/roughness PBR-lite, triplanar
    two-material terrain, and vehicle parts that are instanced and LOD-merged.
    It also has projected decals, GPU particles (CPU-fed on WebGL2), a
    gradient sky with distance and height fog, bloom, a post-process slot,
    ACES tone mapping, FXAA and a debug overlay. Graphics presets come from
    [`data/graphics.ron`](#presets).

**Role:** the hand-rolled wgpu renderer for WebGPU, WebGL2, Vulkan, Metal and DX12.

**Depends on:** `fate-core` (maths, and the render data schemas in
`fate_core::visual`) and `fate-world` (for `MeshData` and the voxel
materials). See the [dependency rules](overview.md#dependency-rules).

??? warning "Differences from Plane (spec 06b §9, FATE-30)"
    - **Decals** are evaluated in the forward lit and terrain shaders, not
      drawn as deferred boxes. Each fragment tests the live decal boxes, up to
      64, so decals work with MSAA and on WebGL2 without reading depth back.
      The patterns (dirt, scorch, scratch) are procedural.
    - **GPU particles** need no compute shaders. A particle is written once,
      when it is emitted, and the vertex shader moves it in closed form. This
      works within the WebGL2 downlevel limits that every backend shares.
      WebGL2 (and native GL) still uses the spec's CPU-fed path.
    - **Terrain textures** are generated at start-up from the debug colours
      in `data/materials.ron`: one tileable 512² layer per voxel material, in
      a 16-layer array. No texture files ship yet.
    - **glTF part textures** are decoded by `fate-render` (`GlbModel`): PNG
      (the vehicle pack) and JPEG (the GenCraft + TRELLIS.2 props, FATE-52,
      through the pure-Rust `zune-jpeg`, on native and on the web). They are
      drawn double-sided as the glb asks.
    - **Presets** add a *High* tier (4 cascades, 220 m) and set MSAA, FXAA,
      bloom, decal slots and the part-LOD distance per preset. *Medium* is
      the spec's budget target.
    - **The schemas** for `data/graphics.ron` and `data/lighting.ron` live in
      `fate_core::visual`. `fate-tools docs-gen` renders the tables below
      from them, and it may never link the renderer.
    - **The renderer API** follows the spec: `set_sun`, `add_decal`,
      `emit_particles` and `set_preset`. It also adds `update(dt)` (the
      particle clock), `upload_terrain_mesh`, `upload_texture`, `upload_glb`,
      `register_part_group` with `Frame::draw_parts`, `register_post_effect`
      with `Frame::post_effect`, `Renderer::headless` and `Renderer::stats`.

## Screenshots

`render.showcase` stands in the Dead Town at the spawn (FATE-28), in front of
the gas station, and puts every feature in one frame:

- the town's roads, lots and placeholder buildings and wrecks, with triplanar terrain blending under three shadow cascades;
- the textured art pickup with mud, scorch and scratch decals;
- dust behind the wheels (alpha particles) and spark bursts (additive);
- glowing resonance crystals pushed through bloom;
- a convoy of pickups down the street, going past the 60 m LOD distance, where they draw merged;
- the sky with distance and height fog.

=== "Native noon (Metal)"

    ![Showcase at noon, Metal, Medium](../assets/img/render/showcase-noon.jpg)

    `fate-client-native --scene render.showcase --time noon --screenshot noon.png --frames 150`

=== "Native dusk (Metal)"

    ![Showcase at dusk, Metal, Medium](../assets/img/render/showcase-dusk.jpg)

    `--time dusk`. The sun is 7° up in the west and fog is thicker. The
    shadows are long.

=== "WebGPU noon"

    ![Showcase on WebGPU](../assets/img/render/showcase-webgpu.jpg)

    `http://127.0.0.1:8080/?scene=render.showcase` in Chromium (Orca's
    browser pane). The overlay's GPU time comes from WebGPU timestamp queries.

=== "WebGL2 dusk"

    ![Showcase on WebGL2](../assets/img/render/showcase-webgl2.jpg)

    `?scene=render.showcase&backend=webgl2&time=dusk`. WebGL2 has 2 cascades,
    CPU-fed particles and no MSAA.

=== "Presets"

    | Low | High |
    | --- | --- |
    | ![Low](../assets/img/render/showcase-low.jpg) | ![High](../assets/img/render/showcase-high.jpg) |

    Low has one 1024² cascade out to 60 m, no bloom (the crystals stop
    glowing), no FXAA and no MSAA. High has four 2048² cascades out to 220 m.

=== "Post slot"

    ![Post slot flash](../assets/img/render/showcase-flash.jpg)

    `--flash` runs the showcase's sample post effect: a white flash with a
    chromatic split and vignette. FATE-105 plugs the library's impact frames
    into the same slot.

=== "Art pickup in the sim"

    ![smoke.pickup_art](../assets/img/render/showcase-art.jpg)

    `smoke.pickup_art`: the FATE-95 pickup assembled and driven by the sim.
    The parts draw from their textured glb meshes as one part group.

## Frame

```mermaid
flowchart LR
  subgraph cpu["CPU (end_frame)"]
    groups["part groups:<br/>per part, or merged<br/>beyond LOD distance"] --> lod["model LOD<br/>per draw, by size on screen,<br/>cross-faded"] --> cull["frustum cull<br/>(main + each cascade)"]
    cull --> batch["sort by pipeline, texture, mesh, LOD<br/>one instanced draw per run"]
    batch --> up["upload instances, globals,<br/>decals, particles"]
  end
  up --> sh["shadow cascades<br/>depth only, 1–4 × 2048²"]
  sh --> scene["scene (HDR, 4× MSAA)<br/>terrain · meshes · sky · particles"]
  scene --> bloom["bloom<br/>prefilter, 13-tap down ×n,<br/>tent up ×n"]
  bloom --> tone["tone map<br/>exposure, ACES, sRGB"]
  tone --> post["post slot<br/>registered effects,<br/>LDR ping-pong"]
  post --> present["present<br/>FXAA + overlay"]
```

Every scene shader includes `shaders/common.wgsl`, which holds the globals,
the shadow lookup, fog, decals and the shading model. The unit tests parse
and validate every shader with naga, then translate each one to GLSL ES 3.00
(the WebGL2 path). CI has no GPU, but shader errors still fail it.

| Pass | Target | Draws |
| --- | --- | --- |
| Shadow cascade *i* | `Depth32Float` array layer *i* | instanced terrain chunks and meshes inside the cascade's light frustum |
| Scene | `Rgba16Float` (MSAA), resolved | terrain, lit meshes (single- and double-sided), sky triangle, alpha particles, additive particles, ported VFX draws ([VFX](vfx.md)) |
| Impact frame (FATE-105) | second `Rgba16Float` image | the library's impact-frame pass over the scene, when one is running; bloom and tone mapping then read it |
| Bloom | half-resolution `Rgba16Float` chain, up to 6 levels | full-screen triangles |
| Tone map | `Rgba8Unorm` (sRGB-encoded, luma in alpha) | full-screen triangle |
| Post slot | `Rgba8Unorm` ping-pong | one per registered effect this frame |
| Present | swapchain | FXAA or copy, then the overlay |

## API

```rust
let mut r = Renderer::new(target, RenderConfig::new(w, h)).await?;  // or Renderer::headless(cfg)
r.set_preset(PresetId::Low);
r.lighting = Lighting::preset("dusk").unwrap();          // data/lighting.ron
r.set_sun(dir, radiance);

// Meshes and materials
let tex = r.upload_texture(&TextureData::from_png(bytes)?);
let mat = r.upload_material(&MaterialDesc { texture: Some(tex), emissive: [0.0; 3], ..MaterialDesc::solid([1.0; 3]) });
let chunk = r.upload_terrain_mesh(&mesh_with_blend);    // FATE-27 MeshData::blend
let draws = r.upload_glb(&GlbModel::parse(glb_bytes)?);  // node name -> [(mesh, material)]
let pickup = r.register_part_group(&[(mesh, &mesh_data, mat, rest_pose), ...]);
let flash = r.register_post_effect("flash", wgsl);      // defines fn post_effect(uv) -> vec4

// Effects
let d = r.add_decal(Decal::on_surface(point, normal, size, DecalKind::Scorch));
r.set_decal_transform(d, part_pose * local);            // decals on moving parts
r.emit_particles(&ParticleBurst { origin, count: 40, blend: Blend::Additive, shape: ParticleShape::Spark, .. });

// Each frame
r.update(dt);                                            // particle clock
let mut f = r.begin_frame(&camera);
f.draw_terrain(chunk, Mat4::from_translation(o));
f.draw_parts(pickup, root, &part_poses);                // per part near, merged far
f.draw(mesh, mat, transform);                           // instanced by (mesh, texture)
f.post_effect(flash, [k, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
f.text(12.0, 12.0, 2.0, "HELLO");
r.end_frame(f);                                          // or r.capture(f) -> Image, natively
r.stats();                                               // draws, triangles, culled, merged, particles, GPU ms
```

## Presets

--8<-- "reference/generated/render-presets.md"

Switch presets with `Renderer::set_preset`, `--preset` on the native client,
`?preset=` on the web client, or the keys `1` `2` `3` in the native client.
The settings menu (FATE-38) will call the same function. The renderer
applies the backend's caps on top of the preset.

## Shadows

Cascades split the view depth from the near plane to the preset's shadow
distance \(f\) with the practical scheme, a blend of logarithmic and uniform
splits:

$$
d_i = \lambda\, n \left(\frac{f}{n}\right)^{i/N} + (1-\lambda)\left(n + (f-n)\,\frac{i}{N}\right), \qquad i = 0..N
$$

**Worked example (Medium).** With \(n = 0.1\) m, \(f = 150\) m, \(N = 3\) and
\(\lambda = 0.8\), the splits fall at 0.1, 10.9, 30.5 and 150 m. The nearest
cascade spends its 2048 texels on the first 11 m, which works out to about
1.2 cm per texel.

--8<-- "reference/generated/render-cascades-chart.md"

Each cascade fits an orthographic light frustum around the bounding sphere
of its slice of the camera frustum. The sphere does not depend on the
camera's rotation, and its centre snaps to whole texels in light space. A
unit test checks this, so the shadow edges do not shimmer as the camera
moves. The light frustum extends 120 m towards the sun so that tall casters
outside the view still cast shadows. The lookup does four bilinear hardware
comparisons 0.75 texel apart (each filters 2 × 2 texels, so together about
the 3 × 3 that nine point taps covered), with a normal offset that grows with
the cascade's texel size. It fades out over the last 10% of the shadow
distance.

**The far cascade (FATE-128 noon perf).** With two or more cascades, the
farthest holds about 90 % of the shadow triangles (terrain out to the shadow
distance), so it is cheaper three ways, set in `data/graphics.ron`:

- it draws into `shadow_far_scale` (0.5) of the map's side, a viewport in
  its layer, with texels snapped to its own larger size; the lookup scales its
  coordinates by the cascade's share (`Globals::shadow_scale`);
- it is reused for up to `shadow_far_every` (4) frames, while the sun has not
  moved (dot over 0.99999) and the refitted cascade still has the same radius
  and a centre within 4 % of it (`Cascade::covers`). Meanwhile the next map is
  drawn into a spare layer of the shadow array, half its casters a frame over
  the last two frames, and then the two layers swap (`cascades::far_step`,
  `Globals::shadow_layers`), so no one frame pays for the whole map;
- casters smaller than `shadow_small_m` (0.6 m bounding radius: grass,
  small bushes and stones) cast into the first cascade only, and a draw
  marked as casting none (`params.z` below 0, an impostor card) into none.

![World sandbox at noon, every cascade drawn every frame](../assets/img/fate-128-noon/sandbox-noon-shadows-every-frame.jpg)
![The same frame with the far cascade at half size and cached](../assets/img/fate-128-noon/sandbox-noon-shadows-far-cached.jpg)

The two frames differ only in the far tree's shadow, a little softer. The
cost per frame: [round 5](../perf/round-5.md).

## Shading

Lambert plus GGX for the sun (shadowed), hemisphere ambient, a sky-coloured
specular ambient, and emission. The output is linear HDR. With unit vectors
\(n\), \(v\) and \(l\), roughness \(r\), \(\alpha = r^2\), albedo \(c\),
metallic \(m\), \(F_0 = \operatorname{mix}(0.04, c, m)\) and shadow factor \(s\):

$$
L = \Big((1-m)\frac{c}{\pi} + \frac{D\,G\,F}{4\,(n\cdot l)(n\cdot v)}\Big)E_{\text{sun}}\,(n\cdot l)\,s
  + \operatorname{mix}\!\big(A_{\text{ground}}, A_{\text{sky}}, \tfrac{1+n_y}{2}\big)\,c\,(1-m)
  + \operatorname{sky}(\operatorname{reflect}(-v, n))\,F_r\,(1-0.7r) + E
$$

\(D\), \(G\) and \(F\) are the GGX distribution, Smith–Schlick geometry and
Schlick Fresnel terms from Phase 0. \(F_r\) is the roughness-aware Schlick
term for the ambient reflection. Tone mapping multiplies by the exposure,
adds bloom, applies the ACES fit \(\frac{x(2.51x+0.03)}{x(2.43x+0.59)+0.14}\),
and encodes to sRGB.

## Terrain

Terrain chunks are uploaded with `upload_terrain_mesh`. Each vertex carries
FATE-27's blend entry `[a, b, w, 0]`: the triangle's two dominant materials
and the weight of `b`. The fragment shader samples layers `a` and `b` of the
terrain texture array with triplanar projection, using weights
\(w_{x,y,z} \propto |n_{x,y,z}|^4\), at most six fetches. It blends the
two materials by \(\operatorname{smoothstep}(0.2 + k, 0.8 - k, w)\), which
keeps the patches crisp.

**Fewer fetches (FATE-128 noon perf).** A plane whose weight is under 2 % of
the sum is not sampled (on open ground that leaves one of three), and a
material whose blend share is 0 is not sampled. The derivatives are taken
once, outside those branches, and the samples use them
(`textureSampleGrad`). The blend band narrows with distance,
\(k = 0.29\,\operatorname{smoothstep}(64, 128, d)\), so past 128 m nearly every
fragment samples one material. Past `terrain_coarse_m` (128 m) a LOD 0 chunk
draws a coarser level of its own mesh, in the view and the shadows: its
vertices clustered on twice the voxel size, per material pair, with those
within a voxel of the chunk's faces kept so neighbours still meet
(`mesh_queue::coarse_level`); the simulation's chunks do not change. Chunks are drawn front to back, so the depth
test rejects hidden ground before it is shaded. Tile sizes and roughness come per material (asphalt 3 m,
grass 4 m, rock 6 m). Each layer is generated from the material's colour
with tone noise, grain, and a per-material detail: pebbles, grass streaks,
speckle, strata or ripples. The layers tile seamlessly, and a unit test
checks it.

**On the web the detail is built after the first frame** (FATE-124).
Generating the 16 layers at 512² with their mips took 2.4 s on the wasm main
thread before the first terrain draw. The web build starts each layer as its
material's flat colour. `Renderer::pump_terrain_detail` then builds the
detail a band of rows per frame within a time budget (the client uses 4 ms):
first a layer's rows, then each of its mip levels. It writes a finished
layer one level a step (FATE-65), into a second array that nothing draws from yet,
and swaps that array in after the last layer. The pixels are the same as the
native path's: `terrain_layer_rows` and `mip_rows` are the loops
`terrain_layer` and `mip_chain` use, and unit tests compare them byte for
byte. Natively the layers are still built at once.

**How far the ground is drawn.** Missions draw every loaded ring, out to
1,024 m: `far_terrain` in `data/graphics.ron` (FATE-128), on since the fourth
terrain level (LOD 3, 4 m cells, from 704 m) brought the ground view under
the draw and triangle targets. With it off, only the LOD 0 chunks draw, out
to about 256 m. The rings are loaded and meshed either way. The web client
takes `?far=off` (or `far=on`) to compare. [ADR 0015](../adr/0015-terra-concepts.md)
has the pictures and the cost.

Placed structures (the camp, garage, pump stations, tunnel portals, large
props) match it: past the preset's `structure_far_m` they draw a far
version from the import flow, and they stop, dithered out, at its
`structure_draw_m`, where the far ground ends
([far versions](../specs/mesh-optimisation.md#far-versions-of-placed-structures)).

## Sky and fog

The sky is a full-screen triangle drawn at the far plane after the opaque
meshes. Its gradient runs from the horizon colour to the zenith colour, with
a sun glow, and adds a 0.6° sun disc bright enough to bloom. Fog blends
towards the same sky colour in the view direction, so distant hills fade
into the sky. Its amount combines distance fog with height fog integrated in
closed form along the ray from the eye \(e\) to the point \(p\). The height
fog has density \(\rho(y) = \rho_h\,e^{-(y-y_0)/H}\):

$$
\tau = \rho_d\,d + \rho_h\,e^{-(e_y-y_0)/H}\,d\,\frac{1-e^{-k}}{k},\quad k = \frac{p_y-e_y}{H},\qquad \text{fog} = 1-e^{-\tau}
$$

**Worked example (noon, 200 m, level ray 2 m above the base).** Here
\(\tau = 0.0011 \cdot 200 + 0.0035\,e^{-2/14} \cdot 200 = 0.22 + 0.61 =
0.83\), so fog covers \(1 - e^{-0.83} = 56\%\). Looking down from higher up
gives less fog. Valleys collect it.

```vegalite
{
 "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
 "description": "Fog fraction along a level ray from 2 m above the base",
 "width": "container",
 "height": 220,
 "data": {
  "values": [
   {
    "preset": "noon",
    "d": 0,
    "fog": 0.0
   },
   {
    "preset": "noon",
    "d": 25,
    "fog": 0.098
   },
   {
    "preset": "noon",
    "d": 50,
    "fog": 0.187
   },
   {
    "preset": "noon",
    "d": 75,
    "fog": 0.267
   },
   {
    "preset": "noon",
    "d": 100,
    "fog": 0.339
   },
   {
    "preset": "noon",
    "d": 125,
    "fog": 0.404
   },
   {
    "preset": "noon",
    "d": 150,
    "fog": 0.462
   },
   {
    "preset": "noon",
    "d": 175,
    "fog": 0.515
   },
   {
    "preset": "noon",
    "d": 200,
    "fog": 0.563
   },
   {
    "preset": "noon",
    "d": 225,
    "fog": 0.606
   },
   {
    "preset": "noon",
    "d": 250,
    "fog": 0.644
   },
   {
    "preset": "noon",
    "d": 275,
    "fog": 0.679
   },
   {
    "preset": "noon",
    "d": 300,
    "fog": 0.711
   },
   {
    "preset": "noon",
    "d": 325,
    "fog": 0.739
   },
   {
    "preset": "noon",
    "d": 350,
    "fog": 0.765
   },
   {
    "preset": "noon",
    "d": 375,
    "fog": 0.788
   },
   {
    "preset": "noon",
    "d": 400,
    "fog": 0.809
   },
   {
    "preset": "noon",
    "d": 425,
    "fog": 0.827
   },
   {
    "preset": "noon",
    "d": 450,
    "fog": 0.844
   },
   {
    "preset": "noon",
    "d": 475,
    "fog": 0.86
   },
   {
    "preset": "noon",
    "d": 500,
    "fog": 0.873
   },
   {
    "preset": "dusk",
    "d": 0,
    "fog": 0.0
   },
   {
    "preset": "dusk",
    "d": 25,
    "fog": 0.15
   },
   {
    "preset": "dusk",
    "d": 50,
    "fog": 0.278
   },
   {
    "preset": "dusk",
    "d": 75,
    "fog": 0.386
   },
   {
    "preset": "dusk",
    "d": 100,
    "fog": 0.479
   },
   {
    "preset": "dusk",
    "d": 125,
    "fog": 0.557
   },
   {
    "preset": "dusk",
    "d": 150,
    "fog": 0.624
   },
   {
    "preset": "dusk",
    "d": 175,
    "fog": 0.68
   },
   {
    "preset": "dusk",
    "d": 200,
    "fog": 0.728
   },
   {
    "preset": "dusk",
    "d": 225,
    "fog": 0.769
   },
   {
    "preset": "dusk",
    "d": 250,
    "fog": 0.804
   },
   {
    "preset": "dusk",
    "d": 275,
    "fog": 0.833
   },
   {
    "preset": "dusk",
    "d": 300,
    "fog": 0.858
   },
   {
    "preset": "dusk",
    "d": 325,
    "fog": 0.88
   },
   {
    "preset": "dusk",
    "d": 350,
    "fog": 0.898
   },
   {
    "preset": "dusk",
    "d": 375,
    "fog": 0.913
   },
   {
    "preset": "dusk",
    "d": 400,
    "fog": 0.926
   },
   {
    "preset": "dusk",
    "d": 425,
    "fog": 0.937
   },
   {
    "preset": "dusk",
    "d": 450,
    "fog": 0.947
   },
   {
    "preset": "dusk",
    "d": 475,
    "fog": 0.955
   },
   {
    "preset": "dusk",
    "d": 500,
    "fog": 0.961
   }
  ]
 },
 "mark": {
  "type": "line",
  "point": true
 },
 "encoding": {
  "x": {
   "field": "d",
   "type": "quantitative",
   "title": "distance (m)"
  },
  "y": {
   "field": "fog",
   "type": "quantitative",
   "title": "fog fraction",
   "scale": {
    "domain": [
     0,
     1
    ]
   }
  },
  "color": {
   "field": "preset",
   "type": "nominal"
  }
 }
}
```

--8<-- "reference/generated/render-lighting.md"

## Instancing and LOD

Each frame, draws are sorted by pipeline (single- or double-sided), texture,
mesh and LOD. Every run becomes one `draw_indexed` call with that many
instances, so the parts of every vehicle that share a mesh and texture draw
together. Each mesh has a bounding sphere, and every instance is tested
against the main frustum and each cascade's light frustum.

`register_part_group` takes a vehicle's parts with their rest poses and
builds a merged mesh per texture. Each part's albedo is baked into the vertex
colour. `Frame::draw_parts` draws the parts one by one when the vehicle is
near. Beyond the preset's `part_lod_distance`, it draws the merged meshes at
the vehicle root instead. A vehicle that has lost a part keeps drawing per
part, so the lost part never reappears. The art pickup's 16 drawable nodes
become 2 merged draws: the body texture and the hub texture.

Imported models also carry up to three **coarser levels** per mesh (FATE-127):
index lists over the same vertices, kept behind the full mesh in its index
buffer. Every draw of such a mesh picks its level by its size on screen: the
switch distances of `data/model_lods.ron` for its asset class, written for a
1080-pixel, 60° view, move with the view's pixels per metre (0.5 to 2 times)
and the preset's `lod_distance_scale`. A level never draws while its measured
deviation covers more than a pixel, and going back to a finer one takes 10 %
less distance, so switches neither show nor flicker. A switch cross-fades over
`fade_s` (0.25 s): both levels draw on complementary pixels of the same
screen-door dither as a structure's far switch, so every pixel draws once.
Each part picks on its own and keeps its pose, so moving parts move the same
at every level. Merged meshes have levels too, and the shadow passes draw the
level going out. `Renderer::set_model_lods(false)` turns them off to compare
(`--no-model-lods` with `--perf-capture`, `?lods=off` on the web).
[LOD chains](../specs/mesh-optimisation.md#lod-chains) has the method, the
numbers and the charts.

**Foliage (FATE-128).** `Frame::draw_foliage(mesh, material, transform, sway_m)` draws a mesh like `draw`, instanced the same way, but its instance tag (`params.w`, a dent slot when positive) carries minus the wind sway. The lit vertex shader then moves a vertex $y$ m above the model's base sideways by about $s\,(y/10)^2$, in two sines phased by the instance's position, so neighbouring trees do not sway in step. The shadow pass leaves them still. The open world's trees and bushes use it ([Foliage and props](world.md#foliage-and-props-fate-128)), with `foliage_distance_m`, `bush_distance_m` and `bush_density` per preset in `data/graphics.ron`.

**Alpha-tested cutouts (FATE-128).** A material whose base alpha is negative is a cutout: the lit fragment shader samples its texture's alpha and discards texels under the threshold (minus that alpha), and the rest draw opaque. There is no blending or sorting, so cutouts cost the same as opaque materials and work on WebGL2. `MaterialDesc::cutout(cutoff)` makes one, and glTF `alphaMode: MASK` loads as one, with its `alphaCutoff` (0.5 by default). They are for leaves, impostor cards and chain-link fences. The shadow pass does not test alpha yet, so a cutout casts the shadow of its whole mesh; for an impostor card past the shadow distance that does not show.

## Decals

`add_decal` takes a box: a world transform of the unit cube, with local −Y
as the projection direction. It also takes a kind (`Dirt`, `Scorch` or
`Scratch`), a tint and a seed. When every preset slot is in use, the new
decal replaces the oldest, and a stale `DecalId` is ignored. In the lit and
terrain shaders, each fragment is moved into each live box. Fragments
outside the box, or facing away from the projection, are skipped. The rest
fade at the box edges and draw the kind's procedural pattern, which changes
the albedo, roughness and metallic. Dirt is a noisy splatter, scorch a ragged
radial burn, and scratch thin streaks of bare metal.

## Dents

FATE-31 gives every damaged part a `DentMap`: 8 slots of a part-local
centre and a depth, up to 0.08 m. The lit vertex shader pushes the panel in
around each one, so a crash leaves visible dents with no mesh rebuild on the
CPU.

![The art pickup with dents set on the hood and the right fender, the camera circling](../assets/img/render/dents.gif)

*`fate-client-native --dent-capture <dir>`: the parked art pickup; at 2 s,
dents at FATE-31's deepest are set on the hood, the passenger door and the
right fender.*

![Without and with the dent pass, the same frame](../assets/img/render/dents-crop.jpg)

*Left: `Demo::dents` off. Right: on. Full frames:
[without](../assets/img/render/dents-off.jpg),
[with](../assets/img/render/dents-on.jpg).*

```mermaid
flowchart LR
    C[contact point] --> S["damage: project onto the<br/>part's skin (FATE-122)"]
    S --> D[DentMap on a part<br/>8 × part-local centre, depth]
    D --> W[to world space<br/>with the part's pose]
    W --> F["Frame::dents → tag<br/>(slot + 1)"]
    F --> U[dent uniform<br/>group 2: header + 64 × 8]
    T[tag in instance params.w] --> V
    U --> V[lit vs_main:<br/>push, tilt, occlusion]
    F --> T
    M[part's dent mesh<br/>edges ≤ dent_edge_m] --> V
```

**Push.** A vertex at world position $\mathbf p$ with unit normal
$\mathbf n$, near dents $i$ with centre $\mathbf c_i$ and depth $h_i$, moves
to

$$
\mathbf p' = \mathbf p - \mathbf n\, s \sum_i h_i \bigl(1 - \operatorname{smoothstep}(0, R, \lVert \mathbf p - \mathbf c_i \rVert)\bigr),
\qquad
\operatorname{smoothstep}(0, R, d) = t^2 (3 - 2t),\ t = \operatorname{clamp}(d / R, 0, 1)
$$

where $R$ is `dent_radius_m` and $s$ scales the summed push down to at most
`dent_max_m` where dents overlap.

**Normal.** The push $P(\mathbf p)$ has the gradient
$\nabla P = -\sum_i h_i \frac{6 t_i (1 - t_i)}{R} \frac{\mathbf p - \mathbf c_i}{\lVert \mathbf p - \mathbf c_i \rVert}$.
The shaded normal leans along its part tangent to the surface, so a dent's
walls face its centre and catch the light:

$$
\mathbf n' = \operatorname{normalize}\bigl(\mathbf n + s\,(\nabla P - \mathbf n (\nabla P \cdot \mathbf n))\bigr)
$$

**Occlusion.** A dent's floor sees less sky. The albedo is multiplied by
$1 - k \min(sP / P_{\max}, 1)$, with $k$ = `dent_occlusion` and
$P_{\max}$ = `dent_max_m`. On white paint under a high sun, the tilt alone
changed the shading by at most 4 of 255 levels; the occlusion is what makes
a dent read.

!!! example "Worked example: one full-depth dent"
    $h = 0.08$ m, $R = 0.25$ m, a vertex $d = 0.10$ m from the centre:

    - $t = 0.10 / 0.25 = 0.4$, and $\operatorname{smoothstep} = 0.16 \times (3 - 0.8) = 0.352$;
    - push $= 0.08 \times (1 - 0.352) = 0.0518$ m, so the vertex sinks 5.2 cm;
    - slope $= 0.08 \times 6 \times 0.4 \times 0.6 / 0.25 = 0.461$, a normal tilted $\arctan 0.461 = 24.7°$ towards the centre;
    - occlusion $= 0.5 \times 0.0518 / 0.12 = 0.216$, so the albedo is 21.6 % darker.

    Two full-depth dents at the same point sum to 0.16 m; $s = 0.12 / 0.16 = 0.75$
    brings the push back to `dent_max_m`.

The profile and the settings, from `data/graphics.ron`:

--8<-- "reference/generated/render-dents.md"

**Dent meshes.** The shader can only move vertices, and a glb panel has few:
the art pickup's hood has 36 vertices, so a dent half a metre across falls
between them. `register_part_group` also builds each part a copy with no
edge longer than `dent_edge_m` (`fate_render::dent::subdivide`). Whether an
edge splits depends only on its two end positions, so the triangles on
either side agree and the dented surface has no cracks; UV-seam duplicates
sit at the same positions and move together. The copy draws only while its
part is dented. Undented parts and the merged far mesh draw exactly as
before, so no golden image or hash changes. Vehicles drawn from the same
model share the copies (counted per source mesh, freed with the last group).
For the art pickup, the hood goes from 42 to 2,820 triangles, and all 16
parts from 3,219 to 56,813, uploaded once per model.

**Contact points.** A contact can lie off the panel: a hit spread from
elsewhere lands up to about a metre away. Since FATE-122 the damage code
records each dent at the nearest point of the struck part's render surface
(`fate_game::damage::project_to_surface`, part-local; for art parts the
glb's own triangle mesh), so the client draws the `DentMap` as it is. A
panel that breaks off keeps its part entity and its `DentMap` on the debris,
and the debris draws its dents too. See
[game: dents on the skin](game.md#dents-on-the-skin).

**Cost.** In the capture, 3 dented parts draw 4,416 triangles instead of
193, and every vertex of a dented part loops over its 8 slots. The frame
took 1.3 to 3.2 ms at 1280 × 720 with and without dents, and the difference
over five runs (−0.6 to +0.06 ms) is within run-to-run noise. The uniform is
8.2 KB, written once per frame. Parts beyond the first 64 dented in a frame
draw undented.

??? warning "Differences from Plane (FATE-31 dent pass)"
    - **Dent meshes:** the vertex shader needs vertices to push, so each part
      also gets a subdivided copy (above). The task only asked for a vertex
      pass.
    - **Occlusion:** dents also darken the albedo (`dent_occlusion`). The
      push and tilt alone were nearly invisible on light paint.
    - **Contact points were snapped in the client** at first; FATE-122 moved
      the projection into the damage code (above).
    - **Only glb part groups dent.** Vehicles drawn from render shapes (boxes
      and hulls with a handful of vertices) and the merged far mesh draw
      without dents.
    - **The docs media use hand-set dents** on a parked pickup. In the
      80 km/h crash scenes the struck panels break off and fly out of frame.

## Treads (FATE-135)

`Frame::draw_tread(mesh, material, transform, Tread)` draws a tread mesh as a belt of track shoes
moving around its loop. `Tread` holds:

- `scroll_m`: the distance the track has run;
- `pitch_m` and `groove`: the shoe spacing and how strongly the shoes' joints and grouser ridges show;
- `flatten` and `plate`: how far the texture gives way to plain links, and their grey;
- an optional `axis`.

Tread draws go through their own pipeline, `lit_tread`. It uses the lit shader's `vs_tread` and
`fs_tread` entry points, which share the lit vertex and fragment code (dents, decals, shading).
Its instance stream adds three vec4s to the lit instance:

- (scroll, pitch, groove, flatten);
- (axis, half run, end radius, link grey);
- the loop's centre.

Every other lit instance stays at seven vec4s. In the shadow passes a tread is an ordinary lit
mesh.

```mermaid
flowchart LR
  D["Frame::draw_tread"] --> E["end of frame: mesh bounds →<br/>axis, half run L, end radius r, centre"]
  E --> M["main pass: lit_tread pipeline<br/>tread instance stream"]
  E --> S["shadow passes: plain lit instance"]
  M --> F["fs_tread: loop coordinate s,<br/>a shoe per pitch at fract((s + d)/p'),<br/>texture at u + d/P"]
```

The loop is derived from the mesh's object-space bounds at frame build: the longer horizontal
axis, an end radius of half the height, and straight runs for the rest. `fs_tread` works out each
fragment's place along the loop and draws one track shoe per pitch: a dark joint gap, a light
grouser ridge and its shadow, with their edges softened by a pixel's worth of \(s\). The pattern fades
out where a pitch is under two pixels. The texture is sampled at \(u + d/P\), so a belt whose `u`
runs around the loop (`tools/blender/repair_treads.py`) slides with the shoes. The formula and a
worked example are in
[the excavator's design](../design/excavator.md#treads-fate-135).

The running gear inside each loop (road wheels, idler, sprocket and top rollers, data's
`treads.wheels`) are plain lit draws. The client turns each about its node's x axis by
\(-d/\rho\), with \(\rho\) its mesh's largest radius about that axis, so they keep pace with the shoes.

**Cost.** Two treads add two instanced draws, 1,920 triangles in all. Close on the excavator's
treads while it turns (`--tread-capture`, Metal, M1 Pro, median of three alternating 60-frame
blocks, each run's figure the median of its blocks):

| Run | Scene pass, treads drawn | Scene pass, treads left out (as on main) |
| --- | --- | --- |
| 1 | 0.806 ms | 0.841 ms |
| 2 | 0.811 ms | 0.847 ms |
| 3 | 0.808 ms | 0.848 ms |
| **Median** | **0.808 ms** | **0.847 ms** |

*Drawing the treads is 0.04 ms cheaper: the opaque belts hide the undercarriage and ground behind
them, which saves more fragment work than the tread shader adds.*

## Particles

`emit_particles` writes a burst into a ring pool, one pool per blend mode
(additive for sparks and glow, alpha for dust and smoke). When a pool is
full, the oldest particles are replaced. Motion has gravity \(g\) and linear
drag \(k \ge 0.01\), in closed form:

$$
v(t) = \tfrac{G}{k} + \big(v_0 - \tfrac{G}{k}\big)e^{-kt},\qquad
p(t) = p_0 + \tfrac{G}{k}\,t + \big(v_0 - \tfrac{G}{k}\big)\frac{1-e^{-kt}}{k},\qquad G = (0, -g, 0)
$$

On WebGPU and the native backends, a particle's start state is uploaded once
and the vertex shader evaluates \(p(t)\). On WebGL2, the CPU evaluates the
same formula, compacts the live particles and uploads them every frame.
Sparks stretch along their screen-space velocity. Soft particles spin, and
alpha particles are lit by the sun and sky.

## Post-process slot

`register_post_effect(label, wgsl)` compiles a full-screen pass. The WGSL
defines `fn post_effect(uv: vec2<f32>) -> vec4<f32>` and can read `src` (the
tone-mapped image), `post.p[0..1]` (the 8 parameters passed to
`Frame::post_effect`) and `post.p[2]` (time, texel size, aspect). Effects run
after tone mapping, before FXAA, in the order the frame adds them. FATE-105
puts the VFX library's impact frames here.

## Backends

| Platform | Picked | MSAA | HDR target | Particles | Cascades |
| --- | --- | --- | --- | --- | --- |
| macOS | Metal | 4× | `Rgba16Float` | GPU | preset |
| Linux | Vulkan, else GL | 4× (GL: 1×) | `Rgba16Float` | GPU (GL: CPU) | preset (GL: ≤ 2) |
| Windows | DX12 or Vulkan, else GL | 4× (GL: 1×) | `Rgba16Float` | GPU (GL: CPU) | preset (GL: ≤ 2) |
| Browser with WebGPU | WebGPU | 4× | `Rgba16Float` | GPU | preset |
| Browser without WebGPU, or `?backend=webgl2` | WebGL2 | off | `Rgba16Float` (`Rgba8Unorm` without `EXT_color_buffer_float`) | CPU | ≤ 2 |

The device always asks for the WebGL2 downlevel limits, raised to the
adapter's texture size. Nothing uses compute shaders or storage buffers, so
code that works on one backend works on all of them. Timestamp queries are
requested when the adapter has them (Metal, Vulkan, DX12 and most WebGPU
browsers), and `RenderStats::gpu_frame_ms` reports the GPU span of the
frame.

## Budgets and frame-time capture

The capture command was `fate-client-native --scene render.showcase --frames 600 --stats --no-vsync --size 1920x1080 --preset <p>`.
It prints one JSON line per frame (CPU ms, GPU ms, draws, triangles, culled
instances, merged groups, particles) and a summary. The first 30 frames are
skipped. These figures are from an M1 Pro on Metal:

| Preset | GPU median | GPU p95 | Draw calls (shadow) | Triangles (main pass) |
| --- | --- | --- | --- | --- |
| Low | 4.73 ms | 5.85 ms | 479 (189) | 466 k |
| Medium | 9.67 ms | 11.42 ms | 828 (527) | 465 k |
| High | 9.33 ms | 11.28 ms | 1,082 (783) | 465 k |

```vegalite
{
 "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
 "description": "GPU frame time per preset",
 "width": "container",
 "height": 160,
 "data": {
  "values": [
   {
    "preset": "Low",
    "ms": 4.73,
    "stat": "median"
   },
   {
    "preset": "Low",
    "ms": 5.85,
    "stat": "p95"
   },
   {
    "preset": "Medium",
    "ms": 9.67,
    "stat": "median"
   },
   {
    "preset": "Medium",
    "ms": 11.42,
    "stat": "p95"
   },
   {
    "preset": "High",
    "ms": 9.33,
    "stat": "median"
   },
   {
    "preset": "High",
    "ms": 11.28,
    "stat": "p95"
   }
  ]
 },
 "mark": "bar",
 "encoding": {
  "y": {
   "field": "preset",
   "type": "nominal",
   "sort": [
    "Low",
    "Medium",
    "High"
   ],
   "title": null
  },
  "yOffset": {
   "field": "stat"
  },
  "x": {
   "field": "ms",
   "type": "quantitative",
   "title": "GPU ms per frame (M1 Pro, 1920x1080, render.showcase)"
  },
  "color": {
   "field": "stat",
   "type": "nominal"
  }
 }
}
```

| Budget (spec 06b §9) | Target | Measured |
| --- | --- | --- |
| Frame rate at Medium, 1080p | 60 fps on an M1, Chrome WebGPU | Native Metal (M1 Pro): 9.7 ms GPU in the Dead Town. In the browser, WebGPU in Orca's Chromium pane at 1280×720: 60 fps (the pane's cap), 7.4 ms GPU from timestamps. Not yet measured in desktop Chrome, which is not on the dev machine. |
| Draw calls | ≤ 1,500 | 828 at Medium, 1,082 at High, in the Dead Town showcase (terrain rings 128/256/512 m, the town's prefabs, 9 pickups) |
| Triangles | ≤ 1.5 M | 465 k |
| WebGL2 at Low | ≥ 45 fps | 60 fps (the pane's cap) at Medium and Low |
| client-web wasm | ≤ 8 MB gzip in `perf-budgets.toml`, under the spec's 20 MB ceiling | 6.68 MB gzip, `wasm-release`, no wasm-opt; the vehicle glbs and the title backdrop stream in ([clients](clients.md#vehicle-models)) |

Apple GPUs overlap passes, so per-pass timestamps can add up to more than
the frame. The overlay and the capture report the span from the first pass's
start to the last pass's end.

## Tests

- `fate-render`:
    - every shader validates and translates to GLSL ES 3.00 for WebGL2, and the post-slot prelude accepts an effect;
    - cascade splits run from near to far, every slice corner lands inside its cascade, and small camera moves shift shadows by whole texels;
    - frustum culling keeps visible spheres and drops hidden ones;
    - particle motion matches ballistics and terminal velocity, bursts are deterministic, the ring is bounded, dirty runs wrap, and CPU mode moves particles and drops the dead;
    - decal sets replace the oldest, stale ids do nothing, the inverse maps the box to the unit cube, and shrinking keeps the newest;
    - merged LOD meshes group by texture, and the merged mesh is used only far away and when the vehicle is whole;
    - model LODs switch at their distance and return inside the hysteresis band, wait for their deviation to fit a pixel, are remembered per draw, cross-fade over `fade_s` (backwards when a switch turns back), follow the size on screen, and a merged mesh joins its parts' levels;
    - terrain layers tile seamlessly and average to the material colour, mip chains end at 1 texel, and sRGB round-trips;
    - the pickup glb loads with its textures and without its hulls;
    - dent meshes keep every edge under the limit, keep the surface's area and facing, split shared edges the same way (no cracks) and respect the triangle cap.
- `fate-core`: `data/graphics.ron` and `data/lighting.ron` parse, presets get more expensive from Low to High, unknown fields are rejected, and the sun direction follows azimuth and elevation.
- `fate-tools`: docs-gen renders a column per preset, the lighting table and the dent profile.
- The GPU path is checked by the screenshots and the capture above.

## Debug overlay

`Frame::text(x, y, scale, s)` draws a dark panel, then one rectangle per lit
pixel of a built-in 5×7 bitmap font. The client overlay shows the backend,
frame time, MSAA, preset, draw calls, triangles, live particles and GPU time.
Overlay colours are sRGB, decoded when the target is an sRGB format.
