# VFX runtime

!!! abstract "Status: Phase 1 VFX runtime and first effect set (FATE-105)"
    `fate_render::vfx` runs effects ported from the
    [00GameDevs VFX Library](https://github.com/00vchannel/00GameDevs-VFX-Library)
    (MIT), the library the owner chose. The effects that ship: smoke-puff,
    smoke-column, steam-jet, energy-burst, fire-explosion, shockwave,
    dust-devil, astral-gate, energy-vortex, soul-siphon, meteor-strike,
    impact-frame, astral-convergence and ground-fog (FATE-37),
    plasma-bolt (FATE-49, the tracer) and crimson-slash-hit (FATE-130, the
    Storm Host strike). Each is recoloured to Fate's alien-tech palette and has a
    catalogue entry: [VFX catalogue](../reference/vfx.md).

??? warning "Differences from Plane (FATE-105, page 09)"
    - **Shaders are translated, not hand-written.** `tools/vfx-port` dumps
      each library draw (Three.js `ShaderMaterial`: GLSL, geometry, blend
      state and starting uniforms) by running the library in Node. It rewrites
      the GLSL as GLSL 4.50 and translates it to WGSL with naga. The shaders
      are the library's own maths, with its MIT and Three.js notices.
      Geometry the library builds in JavaScript is exported into
      `assets/vfx/<id>.vfxgeo`, which streams like the vehicle models
      (FATE-132, [clients, Wasm diet](clients.md#wasm-diet-fate-132)). The library's lifecycle code is ported to Rust
      by hand ([`LegacyEffect`](#lifecycle)), as are meteor-strike's
      choreography and textures and impact-frame's sequence.
    - **No CPU particle fallback is needed.** The library computes every
      particle in its vertex shader from a per-instance seed and the time.
      The same pipelines run on WebGPU, Metal, Vulkan, DX12 and WebGL2, with
      no per-particle CPU work. The renderer's own particle pools (FATE-30)
      keep their WebGL2 CPU path.
    - **Colour.** The library is authored for `SRGBColorSpace` and
      `NoToneMapping`. Fate draws into its linear HDR target, then applies
      bloom and ACES, so glows read slightly differently (compare the
      side-by-sides). Draws that skip three.js's `colorspace_fragment` wrote
      display values, so their output is decoded from sRGB. meteor-strike's
      shaders are the only ones that do this.
    - **impact-frame** runs on the HDR scene before bloom, like the library's
      pass before `OutputPass`. Its subject mask (`setSubjects`) is not ported:
      without one, the library falls back to the luminance threshold, and so
      does this port.
    - **meteor-strike** is scaled to 0.3 m per library unit for the Mission 1
      spark fall. Its warm palette is hue-rotated to cyan. Its textures are
      redrawn at 1024² by a small rasterizer instead of a 2D canvas (the
      library draws the crater at 2048²). Its scene darkening
      (`envDarkness`) is computed but not yet applied to the scene lights.
    - **Density** scales each instanced draw's default count by
      `density / 0.5`, instead of re-running the library's allocation weights.
    - **GPU cost** is measured on the dev machine, not in CI: see
      [budgets](#budgets).
    - **Machine gun hits use ported effects, not crimson-slash-hit**
      (FATE-49, Tiny's decision on 2026-12-27). Page 09 maps machine gun
      tracers and impacts to plasma-bolt, crimson-slash-hit, impact-frame,
      energy-burst, smoke-puff and steam-jet. crimson-slash-hit runs on its
      own 3,819-line runtime and reads as a red melee slash, so it is
      reserved for a later melee or alien ability hit. Bullet hits are
      energy-burst sparks, with impact-frame on heavy hits; see
      [weapons](#weapons-fate-49).
    - **crimson-slash-hit is the Storm Host strike** (FATE-130). Page 09 has
      no other row for it. Conduit has no melee or ram ability, so it went to
      the one single-target ability hit; see
      [the Storm Host strike](#the-storm-host-strike-fate-130).

## How a ported effect runs

```mermaid
flowchart LR
  subgraph port["tools/vfx-port (offline)"]
    lib["library effect<br/>(Three.js in Node)"] --> dump["dump.mjs<br/>draws, geometry,<br/>uniforms"]
    dump --> glsl["GLSL 4.50<br/>(std140 block,<br/>locations)"] --> naga["naga"] --> wgsl["ported/&lt;id&gt;/*.wgsl"]
    dump --> geo["assets/vfx/&lt;id&gt;.vfxgeo"]
  end
  subgraph runtime["fate_render::vfx (every frame)"]
    ev["VfxEvent<br/>(game, FixedPostUpdate)"] --> mgr["VfxManager<br/>pools, spawn, stop"]
    mgr --> life["LegacyEffect<br/>phase and life uniforms"]
    life --> cmds["VfxDrawCmd per draw:<br/>uniform block, instances,<br/>per-instance data"]
    cmds --> pass["scene pass (HDR, MSAA)<br/>after particles,<br/>library blend modes"]
  end
  wgsl --> pass
  geo -->|"streamed (FATE-132):<br/>fetch on the web,<br/>read from assets/ natively"| mgr
```

Each draw is one pipeline: the library's blend mode (normal, additive or
custom), face culling and depth state, with one vertex buffer per
attribute. The uniform blocks of all draws in a frame go into one buffer at
512-byte strides and are bound with dynamic offsets. Draws are sorted the way
three.js sorts transparent objects: by render order, then back to front.

## Lifecycle

`Vfx` mirrors the library API: `update(dt)`, `finished`, `hit`, `stop`,
`reset`, `set_endpoints` and `set_direction`. `LegacyEffect` ports the
shared `legacy.js` lifecycle (`syncLifecycle`, `stop`, `update`, `reset`).

```mermaid
stateDiagram-v2
  [*] --> Starting
  Starting --> Active: t ≥ start
  Active --> Ending: stop() (loops), or t ≥ duration − end (bursts)
  Starting --> Ending: stop()
  Ending --> Finished: fade done (loops), or t ≥ duration (bursts)
  Finished --> Starting: reset()
```

The shaders read the phase through life uniforms. For a loop stopped at
\(t_s\), with \(t_e\) the time since the stop:

$$
\text{uLifeStart} = \begin{cases}\min(1, t/\text{start}) & \text{before the stop}\\ \min(1, t_s/\text{start}) & \text{after}\end{cases}
\qquad
\text{uLifeEnd} = \min\!\left(1, \frac{t_e}{\text{end}}\right)
$$

For a burst of length \(D\), the fade runs over its last `end` seconds:
\(\text{uLifeEnd} = \operatorname{clamp}\!\big((t - (D - \text{end}))/\text{end}, 0, 1\big)\).

**Worked example.** energy-burst has \(D = 2.8\) s and end \(= 1.26\) s.
At \(t = 2.0\) s, \(\text{uLifeEnd} = (2.0 - 1.54)/1.26 = 0.365\), so the
arcs are a third of the way through their fade. A unit test checks this
value and a stopped smoke-column against the library's own values.

```vegalite
{
 "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
 "width": "container",
 "height": 180,
 "data": {
  "values": [
   {
    "t": 0.0,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 0.0
   },
   {
    "t": 0.0,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.0,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 0.0
   },
   {
    "t": 0.0,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.1,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 0.357
   },
   {
    "t": 0.1,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.1,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 0.2
   },
   {
    "t": 0.1,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.2,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 0.714
   },
   {
    "t": 0.2,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.2,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 0.4
   },
   {
    "t": 0.2,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.3,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.3,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.3,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 0.6
   },
   {
    "t": 0.3,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.4,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.4,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.4,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 0.8
   },
   {
    "t": 0.4,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.5,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.5,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.5,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.5,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.6,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.6,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.6,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.6,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.7,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.7,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.7,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.7,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.8,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.8,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.8,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.8,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.9,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.9,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 0.9,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 0.9,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.0,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.0,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.0,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.0,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.1,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.1,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.1,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.1,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.2,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.2,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.2,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.2,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.3,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.3,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.3,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.3,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.4,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.4,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.4,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.4,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.5,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.5,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.5,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.5,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.6,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.6,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.048
   },
   {
    "t": 1.6,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.6,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.7,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.7,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.127
   },
   {
    "t": 1.7,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.7,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.8,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.8,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.206
   },
   {
    "t": 1.8,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.8,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 1.9,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.9,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.286
   },
   {
    "t": 1.9,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 1.9,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 2.0,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.0,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.365
   },
   {
    "t": 2.0,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.0,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 2.1,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.1,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.444
   },
   {
    "t": 2.1,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.1,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 2.2,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.2,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.524
   },
   {
    "t": 2.2,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.2,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 2.3,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.3,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.603
   },
   {
    "t": 2.3,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.3,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 2.4,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.4,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.683
   },
   {
    "t": 2.4,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.4,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0
   },
   {
    "t": 2.5,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.5,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.762
   },
   {
    "t": 2.5,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 2.5,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.0
   },
   {
    "t": 2.6,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.6,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.841
   },
   {
    "t": 2.6,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 2.6,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.083
   },
   {
    "t": 2.7,
    "effect": "energy-burst",
    "u": "uLifeStart",
    "v": 1
   },
   {
    "t": 2.7,
    "effect": "energy-burst",
    "u": "uLifeEnd",
    "v": 0.921
   },
   {
    "t": 2.7,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 2.7,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.167
   },
   {
    "t": 2.8,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 2.8,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.25
   },
   {
    "t": 2.9,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 2.9,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.333
   },
   {
    "t": 3.0,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 3.0,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.417
   },
   {
    "t": 3.1,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 3.1,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.5
   },
   {
    "t": 3.2,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 3.2,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.583
   },
   {
    "t": 3.3,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 3.3,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.667
   },
   {
    "t": 3.4,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 3.4,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.75
   },
   {
    "t": 3.5,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 3.5,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.833
   },
   {
    "t": 3.6,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 3.6,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 0.917
   },
   {
    "t": 3.7,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeStart",
    "v": 1.0
   },
   {
    "t": 3.7,
    "effect": "smoke-column (stop at 2.5 s)",
    "u": "uLifeEnd",
    "v": 1
   }
  ]
 },
 "mark": "line",
 "encoding": {
  "x": {
   "field": "t",
   "type": "quantitative",
   "title": "effect time (s)"
  },
  "y": {
   "field": "v",
   "type": "quantitative",
   "title": "value"
  },
  "color": {
   "field": "u",
   "type": "nominal",
   "title": "uniform"
  },
  "strokeDash": {
   "field": "effect",
   "type": "nominal",
   "title": "effect"
  }
 }
}
```

## Weapons (FATE-49)

The machine gun effects, as page 09 maps them after Tiny's decision on
crimson-slash-hit:

| What happens | From the game (`fate_game::weapons`) | Effect |
| --- | --- | --- |
| A round leaves the muzzle | `VfxEvent` `MuzzleFlash` (one per mount per tick that fires) | [`muzzle-flash`](../reference/vfx.md#muzzle-flash): energy-burst recoloured hot orange, cut to 1 s at double speed, no ground ring |
| A tracer round in flight (one in three) | the `Projectiles` resource, rounds with `tracer` | [`plasma-bolt`](../reference/vfx.md#plasma-bolt), drawn by the client on the round each frame |
| A round hits a vehicle | `VfxEvent` `Sparks` (intensity = damage / 40) | [`energy-burst`](../reference/vfx.md#energy-burst) |
| A heavy hit (intensity 0.95 and up, damage 38 and up; no machine gun) | `Sparks`, via the table's `heavy` | [`impact-frame`](../reference/vfx.md#impact-frame) over the screen at the hit |
| A round hits the ground | `VfxEvent` `ImpactDust` | [`smoke-puff`](../reference/vfx.md#smoke-puff) |
| The gun overheats | the mount's `lock_left` (the client watches it) | [`steam-jet`](../reference/vfx.md#steam-jet) from the gun while the lock lasts |
| *(reserved)* | — | crimson-slash-hit: a later melee or alien ability hit |

![The heavy hood gun firing at the parked pickup: muzzle flash, tracer streaks, sparks on the hits, and the HUD's rounds and heat](../assets/img/fate-49/mg-fire.gif)

*`fate-client-native --weapons-capture docs/assets/img/fate-49` in `test.weapons.mg`.*

**Tracers.** A round flies 15 m a tick (900 m/s), so on a 25 m range it lives
about two ticks. The client keeps a pool of plasma-bolt instances, one per
tracer round. Each frame it places a dart at the round's position between
ticks, `pos − vel·dt·(1 − α)`, stretched along its velocity over the last
tick's path. With the dart's length at its preset scale $L = 1.2$ m:

$$
\text{stretch} = \max\!\left(1,\ \frac{|v|\,\Delta t}{L}\right) = \frac{900 \times \tfrac{1}{60}}{1.2} = 12.5
$$

A streak 15 m long reads as a tracer. When its round lands, the dart fades
where it was; the sim's sparks mark the hit. Instances stay in the pool
because plasma-bolt fades in over 0.35 s: new ones skip the fade-in, and
spare ones are parked at zero scale.

**Post-process effects from events.** impact-frame is a screen pass, not an
instance. An event row that names it (Explosion, a heavy Sparks) now queues
it (`VfxManager::take_post`), and the client projects the event's point to
the screen and runs the pass there. Before this, the Explosion row's
impact-frame was silently dropped.

**Turrets.** The hood gun's `yoke` and `gun` nodes turn with the mount's live
`yaw` and `pitch` (`Armaments`). The yoke turns about the vertical through
the gun's hinge, and the gun also pitches about the hinge
(`pitch_pivot_m`), as the sim aims. At distance, the vehicle's merged LOD
mesh draws the turret at rest.

plasma-bolt is the first library projectile (kind 0) in the port, so
`LegacyEffect` has the projectile parts of the library's lifecycle:

- `set_travel(dir, speed)` is the library's `setDirection(vector, speed)`.
- `hit(point, normal)` ends the flight and shows the impact draws.
- A preset's `hide_draws` leaves library draws out, by name or as
  `#<index>` for unnamed ones. The tracer drops the dart's lightning, and
  the muzzle flash drops energy-burst's ground ring (`#5`).

## Events from the game

Sim and game code write [`fate_core::vfx::VfxEvent`](core.md) messages in
`FixedPostUpdate`: what happened (`VfxKind`), where, the surface normal, an
intensity from 0 to 1, and optionally the part entity to follow. Nothing in
the fixed step reads them, so they never change the state hash or golden
replays. Runs that never drain them cap the unread queue at 4,096 events, and a
server leaves them out ([Servers](servers.md#no-presentation-on-a-server)). Each frame the
client drains them into its `VfxManager`, which looks the kind up in
`data/vfx_events.ron`. `VfxKind` is `#[non_exhaustive]`, so later items
(possession, weapons) can add kinds.

--8<-- "reference/generated/vfx-events.md"

Looping kinds follow their part (`VfxManager::follow`) and stop on
`VfxKind::Stop` with the same entity, or when the entity despawns
(`stop_orphans`).

## Pools

Each effect id has at most 8 live instances. Spawning past that replaces the
oldest. A finished instance stops drawing and keeps its slot, so the next
spawn of the same effect resets and reuses it instead of allocating.
GPU resources (pipelines, geometry buffers) are built once per effect and
shared by all its instances. Particle memory is fixed by the library's seed
buffers: at most 1,024 particles for any one draw.

## Catalogue captures

`fate-tools vfx-capture <id>` (or `--all`) runs
`fate-client-native --vfx-capture <id>` headless and writes
`docs/assets/vfx/<id>.gif` (480 × 270 at 20 fps, the whole lifecycle),
`<id>.png` (a 960 × 540 still mid-loop) and `<id>.json` (GPU cost). It then
stamps the JSON with a hash of the preset, the effect's ported shaders and
its geometry. `fate-tools docs-gen` renders the
[catalogue](../reference/vfx.md) from `data/vfx/*.ron`. It fails, and with
it the CI docs check, when any capture is missing or its hash is stale. The
library-preview images (`<id>-library.png`) come from the library itself,
rendered with three.js at the same time and camera as the still.

## Mission 1 additions

Two more library effects are ported the same way for Mission 1 (FATE-37), through `tools/vfx-port` (`dump.mjs` knows their files), with presets in `data/vfx/`:

| Effect | Library | For | Fate colour |
| --- | --- | --- | --- |
| `astral-convergence` | Astral Ring Detonation | The seed's impact (`SparkImpact`), in place of the astral-gate and energy-vortex stand-in | `#7fe6ff`, the possession cyan |
| `ground-fog` | Ground-Hugging Mist | Low mist in the valley and at the crash site (`GroundFog`) | `#9fb4bc`, a cool grey that sits with the dusk light |

The mission's `VfxKind` rows in `data/vfx_events.ron` switch to them when FATE-37 merges.

## The Storm Host strike (FATE-130)

Each Storm Host strike on a drone (`StormStrike`) shows `crimson-slash-hit`
with the impact flash, in place of FATE-51's energy-burst stand-in. Conduit's
other abilities do not hit one target: the EMP is an area, the dash a
velocity change. The library authors it as a red and gold anime slash; Fate
dumps it with the resonance colours, so the library derives its core, ink
and smoke from them.

| Library option | Library | Fate |
| --- | --- | --- |
| `colorCrimson` | `#d8161a` | `#7a3cff` (resonance violet) |
| `colorGold` | `#ffb426` | `#33e8ff` (resonance cyan) |
| `outputColorSpace` | `auto` (sRGB) | `linear` (Fate's HDR target, then bloom and ACES) |
| `originHeight` | 1.55 (a character's chest) | 0 (the hit point) |
| Scale | 1 unit = 1 m | 0.4 m per unit, × 0.7 to 1.0 by the strike's damage |

```mermaid
flowchart LR
  ev["StormStrike<br/>(drone position,<br/>damage / 35)"] --> mgr[VfxManager]
  mgr --> life["LegacyEffect<br/>0.9 s burst"]
  life --> tl["crimson::Timeline<br/>(ported evaluate)"]
  tl -->|"visible, uVis*, uProg*,<br/>uScale*, uArcSpin"| draws["6 draws<br/>(WGSL from the library)"]
  atlas["crimson::atlas<br/>256 × 128 noise"] --> draws
  mgr --> post["impact-frame<br/>(post pass)"]
```

The library's runtime is 3,819 lines. The draws (16 layers batched into 7
draws) come from `tools/vfx-port` like every other effect, and two parts of
its JavaScript are ported to Rust by hand in `fate_render::vfx::crimson`:

- **The atlas** (`getSharedRelinkHitAtlas`): four tileable value-noise
  fields in RGBA. The port matches the library byte for byte (a test checks
  three texels).
- **The timeline** (`evaluate`): each layer runs for its own window
  \(D_\ell\) after the hit and has a progress
  \(p_\ell = \operatorname{clamp}(t / D_\ell, 0, 1)\). Its scale eases out:

$$
s_\ell(p) = a_\ell + b_\ell\,\bigl(1 - (1 - p)^{k_\ell}\bigr)
$$

!!! example "Worked example: the pressure ripple at 0.1 s"
    The ripple has \(D = 0.21\) s, \(a = 0.5\), \(b = 1.06\), \(k = 2.4\).
    At \(t = 0.1\) s, \(p = 0.476\), \((1 - p)^{2.4} = 0.524^{2.4} = 0.212\),
    so \(s = 0.5 + 1.06 \times 0.788 = 1.335\): the ring has grown to 1.34
    times its base radius. The library's own value is 1.3354; a unit test
    checks this and four other layers against it.

```vegalite
{
 "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
 "width": "container",
 "height": 260,
 "title": "crimson-slash-hit layer windows (s after the hit)",
 "data": {"values": [
  {"layer": "white-hot core", "draw": "front core and spikes", "from": 0, "to": 0.095},
  {"layer": "star spikes", "draw": "front core and spikes", "from": 0, "to": 0.175},
  {"layer": "cross needle", "draw": "hero cut and crackle", "from": 0, "to": 0.165},
  {"layer": "fracture crackle", "draw": "hero cut and crackle", "from": 0, "to": 0.28},
  {"layer": "cut fissure", "draw": "hero cut and crackle", "from": 0, "to": 0.42},
  {"layer": "pressure ripple", "draw": "splash and ink", "from": 0, "to": 0.21},
  {"layer": "splash ribbons", "draw": "splash and ink", "from": 0, "to": 0.46},
  {"layer": "ink splatter", "draw": "splash and ink", "from": 0, "to": 0.5},
  {"layer": "shock sickles", "draw": "rotating arcs", "from": 0, "to": 0.56},
  {"layer": "energy wash", "draw": "back atmosphere", "from": 0, "to": 0.38},
  {"layer": "shock smoke", "draw": "back atmosphere", "from": 0.008, "to": 0.76},
  {"layer": "rays, sparks, shards, embers", "draw": "GPU particles", "from": 0, "to": 0.9}
 ]},
 "mark": "bar",
 "encoding": {
  "y": {"field": "layer", "type": "nominal", "sort": null, "title": null},
  "x": {"field": "from", "type": "quantitative", "title": "seconds after the hit", "scale": {"domain": [0, 0.9]}},
  "x2": {"field": "to"},
  "color": {"field": "draw", "type": "nominal", "title": "draw"}
 }
}
```

A draw is skipped while none of its layers runs, as in the library.

??? warning "Differences from Plane and the library (FATE-130)"
    - **Dropped from the runtime:** the hit schedule and hitboxes
      (`getHitSchedule`, `getActiveHitboxes`, `testSphereHit`; the game owns
      hits), its pool (`createCrimsonSlashHitPool`; the manager pools),
      `cancel`, `seek`, the `onHit` and `onComplete` callbacks, its own
      selective-glow `render` (Fate's bloom does this), and its prewarm
      (Fate's prewarm builds it). Its colour, hue and saturation options are
      applied when it is dumped, not at run time.
    - **Dropped layer:** the floor light bounce (`batchGroundBounce`,
      `hide_draws` in the preset). Drones fly, so there is no floor under
      the hit. The other 15 layers read at the chase camera's distance.
    - **Fixed shape:** the cut length (4.4), impact radius (1.55), cut angle
      (−26°) and pitch (8°) stay at the library's defaults; the size scales
      the whole effect.
    - **Colour:** violet and cyan, not crimson and gold (owner's alien-tech
      look); the name stays the library's.

## First-use prewarm

The Phase 1 web playtest found that the first meteor-strike in Mission 1
froze one frame for about 1.08 s of wasm (FATE-37). `queue_vfx` built an
effect's GPU side the first time it was drawn, and for meteor-strike that
meant painting its rune and crater textures (1024² each, 1.33 s of the
1.36 s build natively; the rune was even painted twice, once per draw that
samples it), then 21 shader pairs and pipelines.

```mermaid
flowchart LR
    F1[first frame] --> P[preload_events:<br/>parse every effect<br/>the event table can start]
    P --> W["prewarm_vfx each frame,<br/>≤ vfx_prewarm_ms"]
    A["assets/vfx/meteor-*.png<br/>(streamed, FATE-119)"] -->|provide_vfx_texture| W
    W --> D[decode 64 rows] --> M[mips, 4 rows] --> C[(texture cache)]
    W --> B["one draw's shaders<br/>and pipeline (web)"]
    C --> B
    Q[queue_vfx: effects drawn<br/>this frame] -->|"finish what is left"| B
```

- **Baked textures.** The two textures are baked into
  `assets/vfx/meteor-rune.png` and `meteor-crater.png` (1.17 MB together,
  so they stream with the vehicle models rather than growing the wasm).
  `rune_texture` and `crater_texture` stay the source; the test
  `baked_textures_match_the_generator` checks the files against them, and
  `FATE_BLESS=1` rewrites them. Each texture is made once and shared by every
  draw that samples it.
- **Slices.** After the first frame, `Demo::frame` loads every effect the
  event table can start and calls `Renderer::prewarm_vfx` with the client's
  clock and `vfx_prewarm_ms` (4 ms, `data/graphics.ron`). It works in slices:
  64 rows of a PNG decode (about 0.8 ms in wasm), 4 rows of a mip level (an
  sRGB row of the 512² level is about 0.34 ms in wasm), or one draw's shader
  modules and pipeline (about 0.1 ms in the browser, which compiles them off
  the main thread). It stops before a slice that would overrun the budget,
  judging by the last one.
- **Native.** A pipeline compiles synchronously on native backends (Metal:
  up to 150 ms for some effects), so native prewarms only the textures and
  builds pipelines on first use as before.
- **First use before the prewarm finishes.** `queue_vfx` now builds only
  effects drawn this frame, and finishes from where the prewarm left off.
  With no baked PNG it falls back to painting.

The frame budget per prewarm frame, with $s_k$ the slices run in a frame and
$\hat s$ the last slice's time:

$$
\sum_k s_k \le B \quad\text{unless}\quad \sum_{k<n} s_k + \hat s > B \text{ stops it first},
\qquad B = \texttt{vfx\_prewarm\_ms} = 4\ \text{ms}
$$

!!! example "Worked example: the meteor-strike's textures in the browser"
    Rune: 1,024 rows decoded at 64 rows a slice is 16 slices of about
    0.8 ms; its mip chain is 512 + 256 + … + 1 ≈ 1,023 rows at 4 rows a
    slice, the first level's slices about 1.4 ms. Five slices fit a 4 ms
    frame early on, so at 60 fps the textures and all 59 draws of the 13
    effects are in within about 1.5 s; the meteor first fires 4.2 s into the scene (frame 252).

![Main-thread time per frame around the first meteor-strike, before and after](../assets/img/fate-37-vfx/frames.svg)

| Measure | Before | After |
| --- | --- | --- |
| Worst frame, web (Mission 1, Orca's pane) | 1,033.7 ms (frame 53, the first meteor-strike; median 14.4 ms over 300 frames) | 61.4 ms (frame 4, start-up; median 15.6 ms over 420 frames); the prewarm's own longest frame 5.0 ms |
| First meteor-strike's frame, native (fixed step, `--frame-capture`) | 662 ms | 134 ms (native pipeline compiles) |
| Prewarm cost, native, frames 1–60 | — | about +8 ms a frame over the 57 ms scene start-up; identical after frame 60 |

The web numbers come from the canvas's `data-frame-log` (the last 3,600
frames' interval and main-thread time), `data-vfx-warm-ms` and
`data-vfx-warm-max-ms`. Orca's pane throttles Mission 1 to a few frames a
second, so its frame intervals say little; the main-thread times are what
the budget bounds.

??? warning "Differences from the task"
    - **Native prewarms textures only**, for the reason above.
    - **The prewarm's longest web frame is 5.0 ms**, not 4.0: a slice can run
      longer than the last one predicted.
    - **The textures became baked assets**, so a change to `meteor.rs`'s
      painters needs `FATE_BLESS=1` (the test says so).

### The Storm Host strike's first use (FATE-130)

crimson-slash-hit is in the event table, so the prewarm parses it and
compiles its six pipelines on the job pool from the first frames, like every
other effect. `fate-client-native --features perf --perf-capture <dir>
--perf-scenes storm` plays `test.abilities.storm_host` (Storm Host cast at
0.5 s on four Skitters; the first strike lands on frame 30), M1, Metal,
1920 × 1080, Medium:

| Run | First strike's frame | Scene median | Scene's worst other frame |
| --- | --- | --- | --- |
| Warm Metal shader cache (any launch after the first) | 10.4 ms (8.8 ms of it encode and submit) | 3.2 ms | 10.2 ms |
| Cold Metal shader cache (first launch of a new binary) | 3,389.7 ms | 3.1 ms | 8.7 ms |

```vegalite
{"$schema":"https://vega.github.io/schema/vega-lite/v5.json","width":"container","height":200,"title":"test.abilities.storm_host: main-thread ms per frame (first strike at frame 30)","data":{"values":[{"frame":20,"run":"warm","ms":1.16},{"frame":21,"run":"warm","ms":1.06},{"frame":22,"run":"warm","ms":1.03},{"frame":23,"run":"warm","ms":0.91},{"frame":24,"run":"warm","ms":0.94},{"frame":25,"run":"warm","ms":0.78},{"frame":26,"run":"warm","ms":0.81},{"frame":27,"run":"warm","ms":0.74},{"frame":28,"run":"warm","ms":0.76},{"frame":29,"run":"warm","ms":0.77},{"frame":30,"run":"warm","ms":10.41},{"frame":31,"run":"warm","ms":0.97},{"frame":32,"run":"warm","ms":0.88},{"frame":33,"run":"warm","ms":1.11},{"frame":34,"run":"warm","ms":0.91},{"frame":35,"run":"warm","ms":1.1},{"frame":36,"run":"warm","ms":0.97},{"frame":37,"run":"warm","ms":0.93},{"frame":38,"run":"warm","ms":1.04},{"frame":39,"run":"warm","ms":0.98},{"frame":40,"run":"warm","ms":1.22},{"frame":41,"run":"warm","ms":1.07},{"frame":42,"run":"warm","ms":1.14},{"frame":43,"run":"warm","ms":1.1},{"frame":44,"run":"warm","ms":1.27},{"frame":45,"run":"warm","ms":1.23},{"frame":46,"run":"warm","ms":1.4},{"frame":47,"run":"warm","ms":1.38},{"frame":48,"run":"warm","ms":1.69},{"frame":49,"run":"warm","ms":1.57},{"frame":50,"run":"warm","ms":1.59},{"frame":51,"run":"warm","ms":1.86},{"frame":52,"run":"warm","ms":1.95},{"frame":53,"run":"warm","ms":1.76},{"frame":54,"run":"warm","ms":2.2},{"frame":55,"run":"warm","ms":2.12},{"frame":56,"run":"warm","ms":2.15},{"frame":57,"run":"warm","ms":2.1},{"frame":58,"run":"warm","ms":2.1},{"frame":59,"run":"warm","ms":2.11},{"frame":60,"run":"warm","ms":2.33},{"frame":20,"run":"cold","ms":1.27},{"frame":21,"run":"cold","ms":1.1},{"frame":22,"run":"cold","ms":1.13},{"frame":23,"run":"cold","ms":1.05},{"frame":24,"run":"cold","ms":1.18},{"frame":25,"run":"cold","ms":1.11},{"frame":26,"run":"cold","ms":1.12},{"frame":27,"run":"cold","ms":1.02},{"frame":28,"run":"cold","ms":1.1},{"frame":29,"run":"cold","ms":0.98},{"frame":30,"run":"cold","ms":3389.7},{"frame":31,"run":"cold","ms":1.13},{"frame":32,"run":"cold","ms":1.0},{"frame":33,"run":"cold","ms":0.97},{"frame":34,"run":"cold","ms":0.89},{"frame":35,"run":"cold","ms":0.89},{"frame":36,"run":"cold","ms":0.92},{"frame":37,"run":"cold","ms":0.88},{"frame":38,"run":"cold","ms":0.94},{"frame":39,"run":"cold","ms":0.94},{"frame":40,"run":"cold","ms":0.94},{"frame":41,"run":"cold","ms":0.99},{"frame":42,"run":"cold","ms":1.1},{"frame":43,"run":"cold","ms":1.21},{"frame":44,"run":"cold","ms":1.3},{"frame":45,"run":"cold","ms":1.26},{"frame":46,"run":"cold","ms":1.37},{"frame":47,"run":"cold","ms":1.37},{"frame":48,"run":"cold","ms":1.72},{"frame":49,"run":"cold","ms":1.7},{"frame":50,"run":"cold","ms":1.97},{"frame":51,"run":"cold","ms":1.92},{"frame":52,"run":"cold","ms":1.9},{"frame":53,"run":"cold","ms":2.14},{"frame":54,"run":"cold","ms":2.13},{"frame":55,"run":"cold","ms":2.15},{"frame":56,"run":"cold","ms":2.11},{"frame":57,"run":"cold","ms":2.07},{"frame":58,"run":"cold","ms":2.59},{"frame":59,"run":"cold","ms":2.07},{"frame":60,"run":"cold","ms":1.98}]},"mark":{"type":"line","point":true},"encoding":{"x":{"field":"frame","type":"quantitative"},"y":{"field":"ms","type":"quantitative","scale":{"type":"log"},"title":"ms (log)"},"color":{"field":"run","type":"nominal","title":"Metal shader cache"}}}
```

Warm, the first strike's frame is about the scene's ordinary worst frame
(10.4 ms against 10.2 ms), well inside 16.7 ms. Cold, Metal compiles every effect's shaders from scratch: 17.8 s of
job-thread time for every effect in the event table, about 3.4 s of wall
time on eight threads. A strike in that window waits for its job. The test casts at
0.5 s with a full meter; in play the Super meter fills from 1,000 points of
damage and objectives, so the first real strike comes long after the
prewarm is done. Metal keeps the compiled shaders per executable, so only
the first launch after an install or update is cold.

## Budgets

| Budget (FATE-105 / FATE-115) | Target | Measured |
| --- | --- | --- |
| GPU per instance | ≤ 0.5 ms at 1080p on an M1 | See the [catalogue chart](../reference/vfx.md#gpu-cost). At catalogue framing (Medium preset, full 1920 × 1080 resolution on a shared M1 Pro), all 14 effects are at or under 0.5 ms (0.00 ms to 0.45 ms median). astral-convergence and ground-fog, ported later for Mission 1, measure 0.03 ms (p95 0.10 ms) and 0.19 ms. |
| Particle memory | bounded by pool size | at most 8 instances per effect, each with fixed seed buffers |
| wasm size increase | ≤ 1 MB gzip | +0.64 MB gzip: 3.40 MB before, 4.04 MB after (`wasm-release`, no wasm-opt). The effect geometry is 354 KB gzip of that. |

## Optimisation

FATE-115 brought all six over-budget effects (`energy-burst`, `energy-vortex`,
`meteor-strike`, `smoke-column`, `dust-devil` and `impact-frame`) under the
0.5 ms per-instance GPU budget on the Medium preset at full 1080p resolution
without visible regression or resolution loss, keeping both WebGPU and WebGL2
paths working:

- **Full-resolution rendering preserved.** A half-resolution offscreen VFX pass
  was benchmarked and rejected: on Apple Silicon TBDR, storing the 4× MSAA
  scene depth buffer for downsampling and compositing back onto HDR added more
  memory-bandwidth overhead than it saved, while softening thin lightning arcs
  and cel-shaded outlines. All 14 effects stay at full native scene resolution.
- **Shader simplification and overdraw reduction.** Removed dead overwritten
  computations (including unused `fwidth` calls that forced helper-lane
  execution), hoisted repeated trigonometry, replaced `sin`-based 2D hashes
  with ALU-only hashes in hot vertex and fragment shaders, added early
  `discard` checks before noise and lighting maths (including `dust-devil`'s
  volume puffs and `energy-vortex`/`dust-devil` particle billboards), cut
  redundant 3D noise octaves in `meteor-strike` (3 → 2) and guarded
  `cloudInstanced` dissolve noise behind `dissolve > 0.01`, simplified
  `smokeOptics` to a single `exp`, and halved the brush raymarch step count
  (16 → 8) in `impact-frame`'s `clean` and `terminal` passes.
- **Preset density scaling.** Added `vfx_density` to `data/graphics.ron`
  (Low 40%, Medium 65%, High 100%) and wired it through `Renderer::queue_vfx`
  and `VfxManager::draws_scaled` to scale instanced particle counts per quality
  preset. For `meteor-strike`, dense instanced pools use uniform Bresenham
  decimation so every ring and plume in its choreography stays evenly populated.
- **Draw culling and state batching.** Added time-window culling for
  `energy-burst`'s core flash (invisible after 0.52 s) and ground shockwave
  ring (invisible after 0.80 s), and cached the bound `(effect, draw)`
  pipeline, texture bind group and vertex/index buffers in `Renderer::vfx_draw`
  so batched instances only update the dynamic uniform offset.

| Effect | Before (ms) | After (ms) | Delta |
| --- | ---: | ---: | ---: |
| `energy-burst` | 1.175 | 0.269 | −0.906 |
| `energy-vortex` | 0.870 | 0.350 | −0.520 |
| `meteor-strike` | 0.719 | 0.262 | −0.457 |
| `smoke-column` | 0.629 | 0.000 | −0.629 |
| `dust-devil` | 0.622 | 0.447 | −0.175 |
| `impact-frame` | 0.540 | 0.169 | −0.371 |
| `fire-explosion` | 0.288 | 0.312 | +0.024 |
| `shockwave` | 0.257 | 0.194 | −0.063 |
| `smoke-puff` | 0.296 | 0.004 | −0.292 |
| `astral-gate` | 0.126 | 0.002 | −0.124 |
| `steam-jet` | 0.053 | 0.000 | −0.053 |
| `soul-siphon` | 0.010 | 0.000 | −0.010 |

Measured on the shared Apple M1 Pro (Metal, full 1080p Medium) with
`fate-tools vfx-capture` under heavy host load (1-minute load averages
107–123).

## Browsers

Every effect, in `?scene=vfx.<id>`, in Orca's Chromium pane, at about 2.5 s
into the scene. No console errors appeared on either backend.

=== "WebGPU"

    ![All effects on WebGPU](../assets/vfx/browser-webgpu.jpg)

=== "WebGL2"

    ![All effects on WebGL2](../assets/vfx/browser-webgl2.jpg)

    `&backend=webgl2`. 58 to 61 fps (the pane caps at 60).

### WebGPU shader validation (FATE-105)

Two shaders failed WebGPU validation in Chrome after the first browser pass:
dust-devil's `vortex-column` draw (`dust-devil/1.frag.wgsl`), seen during the
`test.camp` capture, and impact-frame's `clean` pass. Both took a derivative
(`fwidth`) in control flow that depends on a varying: after an early `return`
on `vVolume` in dust-devil, and after one on `subject(vUv)` in impact-frame.
WebGPU rejects that because a derivative there is undefined on some GPUs
(mobile, some AMD and Intel drivers). naga, which validates the native build,
does not check it, and the library's GLSL on WebGL is not checked either.

The fix hoists each derivative to the top of the shader, before any branch,
with the same value. The check stays on: there are no diagnostic overrides.

- **dust-devil column:** the ink contour depends only on the UV, the time
  and the seed, so its `fwidth` is taken first by the same expressions.
  `styleColor`'s `styleStep` takes `fwidth` of the light it shades by. Its
  calls from the branches (the volume, the column, the glow) pass the width
  of the same light expression, computed at the top, into `styleColorAa`.
  The glow's light is a constant, with width 0, which gives the same 0.012
  anti-aliasing floor. The volume's noise and optics are now computed for
  every fragment of this draw, a small extra cost.
- **impact-frame clean:** `fourPoint` took `fwidth(p)` of its argument
  $p = (u \cdot s - a) / (\max(w, 0.1), 1)$. Here $s$ (scale), $a$
  (anchor) and $w$ are uniform and only $u$ (the UV) varies, so
  $\operatorname{fwidth}(p) = \operatorname{fwidth}(u)\, s / (\max(w, 0.1), 1)$.
  The UV's width is taken at the top of `main` and passed in.

`tools/vfx-port` keeps this from coming back:

- `uniform.rs` holds the same hoists as **patches on the library's GLSL**,
  applied before translation, so a regeneration reproduces them.
- `uniform::check` **fails the port** if a translated fragment shader still
  reaches a derivative from divergent flow. It traces uniformity like
  WebGPU: a value is non-uniform if it comes from a varying, and a branch on
  one, or anything after a `return` inside one, is divergent. A new effect
  that needs a hoist stops the port with the line, rather than shipping with
  the check silenced.

The committed dust-devil and impact-frame shaders already carry earlier hand
optimisations (a sin-free hash, fewer brush samples), so the two hoists are
in the committed WGSL by hand too, matching the patches.
`tools/vfx-port/webgpu-check.py` stages every ported shader for
`webgpu-check.html`, which compiles each one in a WebGPU browser with
`createShaderModule` and lists the errors.

| Run (Orca's Chromium, WebGPU) | Shaders | Errors | Overrides |
| --- | --- | --- | --- |
| Before | 135 | 2: `dust-devil/1.frag`, `impact-frame/clean.frag` ("'fwidth' must only be called from uniform control flow") | — |
| After, committed | 135 | 0 | none |
| After, regenerated by `tools/vfx-port` with the patches | 13 (dust-devil, impact-frame) | 0 | none |

### crimson-slash-hit on WebGPU (FATE-130)

After PR 163, the Storm Host strike drew nothing on WebGPU. Chrome rejected
three of crimson-slash-hit's fragment shaders (draws 0, 1 and 2), so their
pipelines were invalid. WebGL2 was not affected: GLSL ES has no uniformity
rule, and the shaders already translated to it (`shader_tests`).

The cause is the same as FATE-105's, but with an implicit derivative.
`textureSample` picks a mip level from the UV's screen-space derivatives, so
WebGPU allows it only in uniform control flow. These draws sample the noise
atlas inside branches on the sub-layer id `vMeta.z`, which is a varying. Draw 2
also samples after an early `return`. `uniform::check` listed only the explicit
derivatives (`fwidth`, `dpdx`, `dpdy`), so it let them through.

The fix is a set of GLSL patches in `uniform.rs`. Each draw takes all its atlas
samples at the top of `main`, before any branch, using the same coordinates.
The branches then read those values. Draw 2 also computes its `outDir` early.
The native look does not change. Each fragment now takes all of its draw's
atlas samples (4, 5 and 3), not only its own branch's. They are cheap reads
from one 256 × 128 texture.

| Run (Chromium headless, WebGPU, `webgpu-check.html`) | Shaders | Errors |
| --- | --- | --- |
| Before (main) | 149 | 3: `crimson-slash-hit/0.frag`, `1.frag` and `2.frag` ("'textureSample' must only be called from uniform control flow") |
| After | 149 | 0 |

![crimson-slash-hit in the browser on WebGPU](../assets/img/fate-130/crimson-slash-hit-webgpu.gif)

*`?scene=vfx.crimson-slash-hit` on WebGPU after the fix, recorded with
`node scripts/vfx-web.mjs`. The same run on `&backend=webgl2` also reports no
shader errors.*

Two changes stop this from coming back:

- `uniform::check` now treats `textureSample`, `textureSampleBias` and
  `textureSampleCompare` as derivatives. `textureSampleLevel` stays allowed,
  because it takes an explicit level.
- `crates/render/tests/vfx_shaders.rs` runs in CI. It applies `uniform::check`
  to every VFX shader, and checks each one against WebGL2's downlevel limits
  (`wgpu::Limits::downlevel_webgl2_defaults()`): no storage buffers or storage
  textures, and textures, samplers, uniform buffers and bind groups within
  their limits. Before this test, the check ran only in `tools/vfx-port`,
  which is not in the workspace.

## Tests

- `fate-render` `vfx`:
    - every ported effect loads, and its geometry matches its vertex inputs;
    - every preset file is compiled in;
    - bursts finish on their own and loops need `stop`;
    - life uniforms match the library's values;
    - pools cap live instances and recycle finished ones;
    - events spawn effects and stop attached loops;
    - draws sort by render order and fill their uniforms;
    - fire-explosion's parts follow the library's time windows.
- `fate-render` `vfx::meteor`: the hand port matches the library's own `seek(t)` at six times (world matrices, instance matrices, visibility, scene darkening); the recolour turns fire cyan and leaves smoke; the textures draw rings and cracks.
- `fate-render` `vfx::impact`: the default sequence runs 400 ms through the library's poses; the three passes share one uniform layout.
- `fate-render` `shader_tests`: every ported shader (all 14 effects and the impact passes) validates and translates to GLSL ES 3.00 for WebGL2.
- `fate-render` `vfx_shaders`: every VFX shader takes its derivatives, including implicit ones from `textureSample`, in uniform control flow (WebGPU's rule). It also fits WebGL2's downlevel binding limits.
- `fate-core` `vfx`: clients drain events, and headless runs stay bounded. `visual`: every preset and the event table parse.
- `fate-tools` `vfx_gen`: hashes follow the preset and shaders, and every capture is present and fresh.
