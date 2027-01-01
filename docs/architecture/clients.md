# Clients

!!! abstract "Status: Phase 0 demo (FATE-17)"
    Both clients open a drawable (a winit window or a browser canvas), build a
    scenario from `fate-game`, step it through `core::App::run_frame` and draw
    it with [`fate-render`](render.md). How to run them:
    [Running web and native](../guides/running-web-and-native.md).

**Role:** thin shells: `client-web` is a wasm-bindgen cdylib for the browser and `client-native` a desktop binary. Both link every client-side crate, and the shared game client, `fate-client` (`crates/client`), holds what they have in common: the demo scene, its HUD, screens and persistence (FATE-157).

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

??? warning "Differences from Plane (FATE-17, spec 06a §8)"
    - The dev server is `scripts/devserve.py` (standard-library python3), not a
      `tools/devserve` Rust binary. The lead's brief allowed either, and the
      Python one adds no dependencies. It serves `dist/web`, the directory CI
      already used, rather than `web/dist`.
    - The demo scene code lives once, in the `fate-client` crate
      (`crates/client/src/demo.rs`), which both clients depend on. Until
      FATE-157 it sat in `client-web` and `client-native` compiled it with
      `#[path]`.
    - The scenarios and the physics glue moved from `fate-tools` to `fate-game`
      (`fate_game::scenarios`, `fate_game::physics`), because clients may not
      depend on `fate-tools`. `fate-tools` re-exports both, and the golden
      hashes are unchanged.

## Shared demo

```mermaid
flowchart LR
  subgraph game["fate-game"]
    sc["scenarios::make(id)<br/>smoke.pickup1, smoke.drop"]
    rs["scenarios::run_scripted<br/>inputs every tick"]
    ph["physics::track<br/>SimBody + BodyShapes<br/>+ Transform + PrevTransform"]
  end
  subgraph demo["fate-client: demo.rs (both clients)"]
    vis["BodyShapes → MeshData::from_shape<br/>→ upload_mesh, materials"]
    fr["Demo::frame(dt):<br/>run_frame, interp(prev, cur, alpha),<br/>camera, overlay"]
  end
  sc --> rs --> ph --> vis --> fr
  fr --> nat["client-native<br/>winit, end_frame or capture"]
  fr --> web["client-web<br/>requestAnimationFrame, end_frame"]
```

`demo.rs` owns the scene's spine: the `Demo` state, stepping it and putting the frame together. The rest
of `Demo` is in files next to it in `crates/client/src` (FATE-157). A test
(`crates/client/tests/demo_size.rs`) caps `demo.rs` at 700 lines so new code lands in these files:

```mermaid
flowchart TB
  d["demo.rs<br/>Demo: state, step, frame"]
  d --> fr2["demo_frame.rs<br/>Demo::frame phases: sim, saves, props and VFX, terrain, meshes, camera, bodies, groups, overlay"]
  d --> load["demo_load.rs<br/>SceneLoad steps, constructors, terrain scenes"]
  d --> net["demo_net.rs<br/>networked session"]
  d --> cin["demo_cinema.rs<br/>cutscenes, preview"]
  d --> sav["demo_saves.rs<br/>saves, solo and world stores"]
  d --> cam["demo_camera.rs<br/>chase, orbit rig, see-through, turntable, hosts"]
  d --> aim["demo_aim.rs<br/>aim ray, nameplates, damage numbers"]
  d --> veh["demo_vehicles.rs<br/>art vehicles, treads, turrets"]
  d --> draw["demo_draw.rs<br/>structures, caches, drones, cranes, weapon effects"]
  d --> hud["demo_hud.rs<br/>HUD, map and activity HUD state"]
  d --> st["demo_stations.rs<br/>garage, roster, workbench"]
  d --> au["demo_audio.rs<br/>sound"]
  d --> bud["demo_budget.rs<br/>clock, web streaming budgets"]
```

Each scenario's `build` calls `physics::track` for the bodies it creates.
That spawns an entity with the body handle, its collider shapes and both
transforms. A system right after the physics step copies the body pose into
`Transform`. Core copies `Transform` into `PrevTransform` at the start of
every tick, so the renderer draws `interp(prev, cur, alpha)` with the
accumulator's alpha. Tracking only reads the physics world, so the golden
hashes did not change.

`smoke.pickup1` uses the chase camera on the frame. Other scenes orbit the
origin. `bench.vehicles30` (FATE-13) does not track its bodies yet: its scene
lives in `fate_sim::bench`, its terrain is a trimesh with no primitive mesh,
and drawing it waits for terrain meshing. The clients show an empty view for
it.

### Chase camera, weapon mounts and hidden parts

Fixes for playtest findings 12 and 13
([report](../guides/playtest-report-phase1.md)).

**Camera collision (12).** The chase camera keeps its smoothed eye, then
sweeps a sphere of radius $r$ = 0.3 m from the target to the eye against
world geometry only (the `TERRAIN` group, so the vehicle, cargo and debris
do not count). With the sweep's hit at $t$ along a boom of length $L$, the
boom shown is

$$
b_{n} =
\begin{cases}
a & a \le b_{n-1} \\
b_{n-1} + (a - b_{n-1})\,(1 - e^{-k\,\Delta t}) & a > b_{n-1}
\end{cases}
\qquad a = \min(L, \max(t, b_{\min}))
$$

with $b_{\min}$ = 1.2 m and $k$ = 2.5 s⁻¹: it is cut short at once, so the
view never shows a wall's inside, and lets back out smoothly.

!!! example "Worked example: under the gas station's canopy"
    `--camera-capture` finds a spot where the boom ($L$ = 9.9 m) meets the
    canopy at $t$ = 5.2 m, so $a$ = 5.2 m and the camera sits there that
    frame. Once clear, one 60 Hz frame later the boom is
    $5.2 + 4.66 \times (1 - e^{-2.5/60}) = 5.39$ m, and 2 s later $9.86 - 4.66\,e^{-5} = 9.83$ m.

![Collision off (inside the canopy, a pillar across the view) and on](../assets/img/fate-37-playtest/camera.jpg)

**Possessed machines (FATE-53 playtest QA, finding 2).** Machines built like
world geometry (the excavator's five parts, the forklift's forks, the pump
stations) are in the `TERRAIN` group too, so the sweep from a possessed
machine hit the machine itself and pulled the boom to $b_{\min}$, inside it.
The sweep now steps past the host's own bodies (a vehicle's parts, or the
machine's `Possessable` body and the excavator's part bodies) in 0.25 m
steps, at most 48, and counts only the first other hit. Machines and big
vehicles also take their own distance and height from
[`data/chase_camera.ron`](https://github.com/raybello/fate/blob/main/data/chase_camera.ron),
looked up by possessable id (as a mission sets it), then by vehicle id. The
excavator is 12 m back and 5 m up; a host that is not listed keeps the
scene's camera, which comes back when the alien returns.

![Mission 2 at 25 s: before (inside the excavator), after at 25 s and 40 s](../assets/img/fate-53/qa/excavator-camera-fixed.jpg)

**Weapon mounts and hidden parts (13).** The cube in the pickup's bed was
the empty heavy weapon mount's placeholder box (not the core chip), painted
from the demo palette and, after a garage swap respawned the vehicle, in
the late-spawn brown. An art vehicle's weapon mount with no glb node now
draws a modelled base (a bolted plate, a pedestal and a turntable plate,
procedural, in gunmetal) in the space of its box, on every spawn path. Its
collider is unchanged. Parts hidden inside the body by design (no colliders
while attached) and with no glb node, such as the core chip, the engine and
the suspension arms, are not drawn until they break off.

![The bed before (the placeholder box) and after (the mount base)](../assets/img/fate-37-playtest/bed.jpg)

??? warning "Differences from the playtest report"
    - **The cube was the weapon mount, not the core chip.** The chip sits
      inside the body; hiding it alone left the box in the bed.
    - **A modelled base, not an icon on a mesh:** the mount is a physical
      part, so it gets a shape that reads as one.

### Persistence (FATE-136)

`demo::persist::ClientPersist` holds what a scene is attached to: the save
slot, the solo store and the player's world store. It owns how they load,
autosave (`autosave`), answer the store's requests after each frame
(`drain`) and flush at quit (`compact_meta`, then `save_now`). It needs no
renderer. `Demo` holds one and delegates to it, so a headless test runs the
same code as both clients.

The clients attach in different orders:

| Client | Order | Storage |
| --- | --- | --- |
| native | save, solo store, world store | `FileStore`, the solo store's slots beside the saves, `FileWorldStore` |
| web | solo store, save, world store | IndexedDB slot stores |

`crates/client-web/tests/restart.rs` plays a scripted Mission 1 session in
each order: a debris claim, a garage rename through the store, the camp's
water, and a crater. It then quits, restarts the client on the same storage,
reopens the store under the live client (a backend restart), and starts a
third client. The inventory, the garage, the settlement and the world edit
come back every time. The web case uses memory slot stores in place of
IndexedDB; the slot format and the attach code are the web client's own.

## Vehicle models

FATE-119: the clients no longer compile the vehicle and prop glbs or the
title backdrop in. FATE-109's fleet had made the web build 15.8 MB gzip, most
of it textures, and kept the props out of the web build altogether.

```mermaid
flowchart LR
    G["assets/vehicles/*/*.glb<br/>(full: meshes, textures)"] -->|build.rs strips| S["OUT_DIR/sim/*.glb<br/>nodes, positions, triangles"]
    S -->|include_bytes| M["content::MODELS, PROP_MODELS<br/>(sim, goldens)"]
    G -->|build-pak.sh| W["dist/web, site/play,<br/>desktop packages: fate.pak"]
    B["assets/ui/title_bg.png<br/>(stream: true)"] -->|build-pak.sh| W
    W -->|"fetch (web) / read (native)"| A["demo::assets::file"]
    A -->|Ready| U["part group, fading in from primer"]
    A -->|Pending| P["render shapes in primer grey<br/>+ LOADING VEHICLE MODELS (n)"]
```

- **The sim** reads `content::MODELS` and `content::PROP_MODELS`:
  `crates/game/build.rs` writes a copy of each glb with only its node tree,
  positions and indices. A test checks that every copy loads the same
  `fate_sim::vehicle::Model` as its source, so hulls, anchors, render shapes
  and the golden hashes do not change. The props are in every build again,
  the web included.
- **Drawing** asks `demo::assets::file(path)` for the full file on first use.
  Native reads `assets/…` under `$FATE_ASSETS`, the executable's folder, the
  macOS bundle's `Contents/Resources`, the current folder or the checkout,
  from a loose file or that folder's [`fate.pak`](../specs/asset-pack.md)
  (FATE-65). The web client reads it from `fate.pak` next to the page and
  answers `Pending` until it arrives; art vehicles and the showcase try again each frame.
- **The placeholder and the fade.** Until its glb arrives, a part draws its
  render shapes (the collision hulls) in flat primer grey
  (`graphics.ron` `loading_primer`), and the screen shows
  `LOADING VEHICLE MODELS (n)` under the compass. When the glb arrives, the
  textured parts start in that grey and ease to their own colours over
  `model_fade_s` (0.5 s): the lit shader mixes the albedo towards the primer by
  the instance's `emissive.w`. A vehicle whose glb is already loaded (native,
  or a second pickup) appears textured at once.

    ![The playtest pickup waiting for its glb: primer-grey hulls and the loading line](../assets/img/fate-119/loading.jpg)

    ![The fade from primer to textured, slowed to 3 s for the picture](../assets/img/fate-119/fade.jpg)

    *The playtest build served with a delay on `.glb` requests: waiting, then
    the fade (here with `model_fade_s` at 3 s so the screenshots catch it).*

- **The title backdrop** is marked `stream: true` in `data/icons.ron`.
  `fate-tools docs-gen` lists it in the client table's `STREAMED`, not `ALL`,
  and the title screen uses its plain background until the image arrives.

    ![The title screen with the streamed backdrop](../assets/img/fate-119/title.jpg)

- **Packaging.** `scripts/build-pak.sh` packs the glbs that `data/`
  references, the streamed UI images, the damage silhouettes, the meteor
  textures and (FATE-132) the VFX geometry into
  [`fate.pak`](../specs/asset-pack.md) (FATE-65). `web-build.sh`, the CI
  `wasm` job, the docs deploy and `package-desktop.sh` run it. For the web it
  adds the sim's geometry-only models (FATE-132 part 2).
- **Load-time marks.** The canvas gets `data-first-frame-ms`, `data-scene-ms`
  (the first frame with the scene in it) and `data-models-ms` (ms since
  navigation), `data-startup-ms` with the start-up phases (wasm ready,
  renderer, UI, sim models, scene; the console logs them too) and
  `data-save-ms`, when the save store attached.

### The title menu before the scene

FATE-65: a playtest page that opens on the title draws it as soon as the wasm
runs. The frame loop starts on an empty `Demo`, the menu's background covers
it, and the scene loads behind: its sim models from
[`fate.pak`](../specs/asset-pack.md), then the build, then the swap.

```mermaid
sequenceDiagram
  participant P as Page
  participant C as Client (wasm)
  participant K as fate.pak
  P->>C: start()
  C->>C: renderer, UI
  C->>K: request the sim models and the backdrop
  C->>P: title menu (data-first-frame-ms)
  K-->>C: sim models
  loop every frame, until 11.5 ms
    C->>C: build the next part of the scene
  end
  C->>P: the same menu, scene behind it (data-scene-ms)
  K-->>C: full models, textures, VFX
```

A player who starts before the scene is in sees the sky and the loading line,
and play begins when it is. The next section has the sliced build.

| First frame | With the backdrop in |
| --- | --- |
| ![The title menu on its plain background](../assets/img/fate-65/menu-first.jpg) | ![The title menu over its backdrop](../assets/img/fate-65/menu-backdrop.jpg) |

Cold loads at 50 Mbps (`scripts/web-coi.mjs --headers --mbps 50 --runs 4`,
gzip, headless Chrome on the Mac mini, medians; both builds read `fate.pak`):

| | Menu after the scene | Menu first |
| --- | --- | --- |
| **Title menu** (budget 5 s) | 2.02 s | **1.50 s** |
| Scene in | 2.02 s | 2.10 s |
| Its models in | 2.30 s | 2.43 s |
| Sent before the menu (gzip) | 8.01 MB | 6.76 MB |

```vegalite
{"width": "container", "height": 110,
 "title": "Cold load at 50 Mbps: navigation to the title menu (budget 5 s)",
 "data": {"values": [
   {"b": "Menu after the scene", "p": "1 wasm", "s": 1.38}, {"b": "Menu after the scene", "p": "2 models and scene", "s": 0.64},
   {"b": "Menu first", "p": "1 wasm", "s": 1.39}, {"b": "Menu first", "p": "3 UI and first frame", "s": 0.11}
 ]},
 "mark": {"type": "bar", "tooltip": true},
 "encoding": {"y": {"field": "b", "type": "nominal", "title": null, "sort": null},
              "x": {"field": "s", "type": "quantitative", "title": "seconds", "scale": {"domain": [0, 5]}},
              "color": {"field": "p", "type": "nominal", "title": null}}}
```

The scene itself comes about 0.1 s later than before, because the title
backdrop (1.1 MB) now shares the link with the sim models. The core wasm is
4.81 MB after brotli, against the 8 MB budget.

Other pages (`?menu=none`, a mission switch, the
capture scenes) have no menu to show, so their first frame still waits for
the scene.

### No long frame from the menu into play

FATE-65: the web build runs everything on one thread, so a scene built in one
go is one long frame. Every part of the start now runs in steps that fit in a
frame.

| What held a frame up | Longest, before | Now |
| --- | --- | --- |
| Building the scene: chunks, column layers, colliders | 283 to 767 ms | `SceneLoad`: small steps until 11.5 ms into each frame |
| Attaching the save, which made every chunk again | 150 ms | only chunks with saved edits change; one step per frame |
| Opening the sound device on the first key | about 150 ms | opened while the wasm downloads; sound still starts on the first key or click |
| The first tick: the browser compiles each wasm function at its first call | 45 to 72 ms | a worker rehearses the scene behind the menu |
| Up to 22 effect pipelines in one frame, in the browser's GPU process | 17 to 65 ms | 2 effect draws per frame |
| Decoding pictures, shading the map, uploading terrain detail | a few ms each | in rows and mip levels |

```mermaid
flowchart LR
  subgraph page["Page thread, one step after another"]
    B[Build<br/>chunks, colliders] --> O[Bodies] --> V[Vehicles] --> S[Schedule] --> T[Terrain<br/>meshes] --> M[Scene behind<br/>the menu] --> A[Attach<br/>the save] --> P[Play]
  end
  subgraph worker["Worker"]
    R[Same scene,<br/>180 ticks] --> X[Thrown away]
  end
  B -. "compiled module, sim models" .-> R
  R -. "compiled functions" .-> P
```

**The world is the same.** `fate_core::Slice` carries a clock and an end. The
clock decides only *when* a step runs, never which step or in what order.
Native builds and servers pass `Slice::WHOLE` and never read a clock.
`crates/game/tests/sliced_build.rs` stops after every step, then compares the
chunks and the state hash with a scene built whole, at the build and for 240
ticks.

**A networked match** (`SceneLoad::networked`) connects first, then loads its scene
in the same steps. The session waits inside the load and takes over when the
scene replaces the empty one.

**The budget of a frame.** Work outside the frame's own callback stops at
$t_\text{task}$ = 11.5 ms from the frame's start, once the step $s$ under way
is done:

$$
t_\text{frame} \le \max(c,\ t_\text{task} + s) \le 16.7\ \text{ms}
$$

!!! example "Worked example: a menu frame that builds the scene"
    The menu's callback takes $c$ = 4 ms, which leaves 11.5 − 4 = 7.5 ms for
    building. A step that begins at 11.4 ms and takes 3 ms ends the frame at
    14.4 ms, 2.3 ms early. So a step may take 16.7 − 11.5 = 5.2 ms at most.

**The rehearsal** (`rehearse.rs`, `web/rehearse.js`). Threads that share a
`WebAssembly.Module` share its compiled code. The worker gets the page's
module, builds the same scene in memory of its own and plays 180 ticks. Its
world is thrown away, so nothing it does reaches the game. A player who starts
early waits for it for 2 s at most. It needs four hardware threads and
the single-thread build; without them, or where the browser shares no code, the first tick is as long as
before.

[Start-up on the web](../perf/web-startup.md) has the measurements.

The first download of a scene is the wasm and its JS plus the streamed files
the scene shows:

$$
D = W + J + \sum_{f \,\in\, \text{shown}} G_f
$$

!!! example "Worked example: the hosted playtest (title, then Mission 1)"
    Gzip sizes. $W$ = 6.68 MB (the wasm), $J$ = 0.02 MB (the JS); the scene
    shows the title backdrop, 1.09 MB, and one model, the pickup, 0.31 MB:
    $D$ = 6.68 + 0.02 + 1.09 + 0.31 = **8.10 MB**, against 15.86 MB before.
    Only the wasm gates the start; the other files arrive while it runs. All
    18 streamed files together are 14.1 MB gzip, fetched only when shown.

| Web build | Before (main, 1df8ee4) | After |
| --- | --- | --- |
| wasm, raw | 32.77 MB | 22.59 MB |
| wasm, gzip -9 | 15.84 MB | **6.68 MB** |
| embedded glbs | 12 full vehicle glbs, no props | 17 geometry-only (vehicles and props), 0.80 MB gzip |
| title backdrop | embedded, 1.09 MB gzip | streamed |
| playtest first download, gzip | 15.86 MB | 8.10 MB (6.70 before the start) |

| Time to first frame, `?playtest=1` | Before | After |
| --- | --- | --- |
| Hosted `/fate/play/`, first visit | 15.4 s (the wasm in by 5.6 s) | after the deploy |
| Hosted, cached | 10.0–10.2 s | after the deploy |
| Local `devserve.py`, cached, same machine | 9.4–9.8 s | 9.4–9.5 s |

Sizes are MB = 2²⁰ bytes, measured with `gzip -9` on the wasm-bindgen output
(no wasm-opt), as `scripts/ci/wasm-size.sh` does. CI enforced 8 MB then (`perf-budgets.toml`; 7.5 MB since FATE-132),
below the spec's 20 MB ceiling, so a regression like FATE-109's fails early. Times are first contentful paint in Orca's
Chromium pane (M1 Pro). The download is what streaming saves. Once the wasm
is in, building the Mission 1 scene takes about 9.1 s on the main thread
(console: wasm ready 0.08 s, renderer 0.08 s, scene 9.15–9.16 s), and that
sets the cached time.

??? warning "Differences from Plane (FATE-119)"
    - **The geometry file is a stripped glb** made at build time (nodes, hulls,
      anchors, part transforms, positions and triangles), not a new format, so
      the sim's loader is unchanged.
    - **The placeholder is the part's collision shape** in primer grey, with a
      loading line, and the fade is a colour fade from that grey; the
      geometry switches from hull to mesh at once.
    - **The title backdrop streams too**, which Plane did not list: it was the
      largest embedded file left (1.09 MB gzip, an opaque PNG).
    - **6.68 MB, not "about 6 MB plus a few hundred KB":** the rest is code
      (about 3.9 MB gzip), the VFX geometry and fonts (0.87 MB), the embedded
      geometry (0.80 MB) and the wasm name section (0.38 MB, kept for readable
      panic stacks in playtest reports).
    - **The CI budget is 8 MB**, below the spec's 20 MB ceiling.
    - **Time to first frame barely moves when cached:** building the Mission 1
      scene, not the download, takes most of it.

### Time to first frame (FATE-124)

Building Mission 1 took 9 to 12 s on the web main thread after the wasm was
in, so the first frame came 10 to 15 s after navigation. Two things set that
time, and neither was needed for the first frame:

1. **Terrain residency.** `terrain::prime` generated the whole 1 km set
   (2,711 chunks). It now loads only the synchronous ring physics reads,
   96 m and 136 chunks; the rest streams in over the next ticks (see
   [world, Residency](world.md#residency)). This took the scene build from
   3.5–6.4 s natively to 150 ms, and on wasm to about 340 ms.
2. **Terrain textures.** The first terrain upload built 16 material layers at
   512² with their mips, 2.4 s on wasm. The web build now starts with flat
   colours and builds the detail after the first frame, 4 ms per frame (see
   [render, Terrain](render.md#terrain)).

The first frame also meshes only the chunks within 48 m, 32 chunks in about
60 ms. After the first frame, the web client spends at most 4 ms per frame
each on loading terrain beyond the ring, meshing, and texture detail, so a
slow device streams the world in over more frames instead of dropping them.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Mission 1 load timeline, ?playtest=1: seconds since navigation, before and after FATE-124", "width": "container", "height": 220, "data": {"values": [{"run": "Local, before", "phase": "wasm download", "start": 0.0, "end": 0.2}, {"run": "Local, before", "phase": "renderer", "start": 0.2, "end": 0.25}, {"run": "Local, before", "phase": "scene build", "start": 0.25, "end": 11.82}, {"run": "Local, before", "phase": "UI and first frame", "start": 11.82, "end": 12.13}, {"run": "Local, after", "phase": "wasm download", "start": 0.0, "end": 0.22}, {"run": "Local, after", "phase": "renderer", "start": 0.22, "end": 0.28}, {"run": "Local, after", "phase": "scene build", "start": 0.28, "end": 0.71}, {"run": "Local, after", "phase": "UI and first frame", "start": 0.71, "end": 1.0}, {"run": "Local, after", "phase": "terrain detail (after the first frame)", "start": 1.0, "end": 12.46}, {"run": "Hosted first visit, before", "phase": "wasm download", "start": 0.0, "end": 3.3}, {"run": "Hosted first visit, before", "phase": "renderer", "start": 3.3, "end": 3.37}, {"run": "Hosted first visit, before", "phase": "scene build", "start": 3.37, "end": 13.12}, {"run": "Hosted first visit, before", "phase": "UI and first frame", "start": 13.12, "end": 13.6}, {"run": "Hosted first visit, after (estimated)", "phase": "wasm download", "start": 0.0, "end": 3.3}, {"run": "Hosted first visit, after (estimated)", "phase": "renderer", "start": 3.3, "end": 3.35}, {"run": "Hosted first visit, after (estimated)", "phase": "scene build", "start": 3.35, "end": 3.79}, {"run": "Hosted first visit, after (estimated)", "phase": "UI and first frame", "start": 3.79, "end": 4.07}, {"run": "Hosted first visit, after (estimated)", "phase": "terrain detail (after the first frame)", "start": 4.07, "end": 15.53}, {"run": "Hosted cached, before", "phase": "wasm download", "start": 0.0, "end": 0.3}, {"run": "Hosted cached, before", "phase": "renderer", "start": 0.3, "end": 0.35}, {"run": "Hosted cached, before", "phase": "scene build", "start": 0.35, "end": 9.95}, {"run": "Hosted cached, before", "phase": "UI and first frame", "start": 9.95, "end": 10.35}, {"run": "Hosted cached, after (estimated)", "phase": "wasm download", "start": 0.0, "end": 0.3}, {"run": "Hosted cached, after (estimated)", "phase": "renderer", "start": 0.3, "end": 0.35}, {"run": "Hosted cached, after (estimated)", "phase": "scene build", "start": 0.35, "end": 0.79}, {"run": "Hosted cached, after (estimated)", "phase": "UI and first frame", "start": 0.79, "end": 1.07}, {"run": "Hosted cached, after (estimated)", "phase": "terrain detail (after the first frame)", "start": 1.07, "end": 12.53}]}, "mark": {"type": "bar", "tooltip": true}, "encoding": {"y": {"field": "run", "type": "nominal", "title": null, "sort": null}, "x": {"field": "start", "type": "quantitative", "title": "Seconds since navigation"}, "x2": {"field": "end"}, "color": {"field": "phase", "type": "nominal", "title": null, "sort": ["wasm download", "renderer", "scene build", "UI and first frame", "terrain detail (after the first frame)"]}}}
```

| `?playtest=1`, Mission 1 | Before (main, 45fb978) | After |
| --- | --- | --- |
| Local, wasm ready | 0.20 s | 0.22–0.26 s |
| Local, scene built | 11.8 s | 0.71–0.80 s |
| Local, first frame | 12.1 s | **1.00–1.13 s** (0.77–0.87 s after the wasm) |
| Local, terrain detail done | before the first frame | 12.5–12.8 s |
| Hosted first visit, first frame | 13.6 s (wasm in at 3.3 s) | about 4.1 s, measured after the deploy |
| Hosted cached, first frame | 10.2–10.5 s | about 1.1 s, measured after the deploy |

Local times are a fresh-profile headless Chromium 160 (new headless mode,
WebGPU on Metal, background throttling off) on an M1 Pro, against
`devserve.py`, which sends no-cache headers. The hosted "before" numbers are
the render worker's from Orca's Chromium pane. The hosted "after" figures
add the local times from wasm-ready onwards to the hosted wasm arrival.

**The 10 s after the first frame.** Main had loaded everything before its
first frame, so it then ran at the display rate. The new build streams the
1 km set during those seconds and stays smooth: 502 frames against main's
356, a median of 16.7 ms, p95 33 ms, and the client's own frame work
averages 19.5 ms. Both builds have one long frame of about 1 to 2.8 s a few
seconds in: the first use of Mission 1's scene effects builds their GPU
resources (`Renderer::queue_vfx`). That hitch is not caused by this change,
and is a follow-up for the VFX runtime. wasm memory now grows during
streaming (39 to 204 MB in 369 steps) where main had 433 MB at the first
frame. Reserving 512 MB up front removed the growth but did not change the
frame times, so no reservation is made.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Longest frame interval in each 0.25 s, for 10 s after the first frame (headless Chromium, M1 Pro)", "width": "container", "height": 220, "data": {"values": [{"t": 0.0, "ms": 16.7, "build": "before (main)"}, {"t": 0.25, "ms": 16.7, "build": "before (main)"}, {"t": 0.5, "ms": 16.7, "build": "before (main)"}, {"t": 0.75, "ms": 16.7, "build": "before (main)"}, {"t": 1.0, "ms": 16.7, "build": "before (main)"}, {"t": 1.25, "ms": 16.7, "build": "before (main)"}, {"t": 1.5, "ms": 16.7, "build": "before (main)"}, {"t": 1.75, "ms": 16.7, "build": "before (main)"}, {"t": 2.0, "ms": 16.7, "build": "before (main)"}, {"t": 2.25, "ms": 16.7, "build": "before (main)"}, {"t": 2.5, "ms": 16.7, "build": "before (main)"}, {"t": 2.75, "ms": 16.7, "build": "before (main)"}, {"t": 3.0, "ms": 16.7, "build": "before (main)"}, {"t": 3.25, "ms": 16.7, "build": "before (main)"}, {"t": 3.5, "ms": 16.7, "build": "before (main)"}, {"t": 3.75, "ms": 16.7, "build": "before (main)"}, {"t": 4.0, "ms": 16.7, "build": "before (main)"}, {"t": 5.0, "ms": 1066.6, "build": "before (main)"}, {"t": 7.75, "ms": 2783.2, "build": "before (main)"}, {"t": 8.0, "ms": 16.7, "build": "before (main)"}, {"t": 8.25, "ms": 16.7, "build": "before (main)"}, {"t": 8.5, "ms": 16.7, "build": "before (main)"}, {"t": 8.75, "ms": 16.7, "build": "before (main)"}, {"t": 9.0, "ms": 16.7, "build": "before (main)"}, {"t": 9.25, "ms": 16.7, "build": "before (main)"}, {"t": 9.5, "ms": 16.7, "build": "before (main)"}, {"t": 9.75, "ms": 16.7, "build": "before (main)"}, {"t": 0.0, "ms": 50, "build": "after"}, {"t": 0.25, "ms": 33.3, "build": "after"}, {"t": 0.5, "ms": 16.7, "build": "after"}, {"t": 0.75, "ms": 33.3, "build": "after"}, {"t": 1.0, "ms": 16.7, "build": "after"}, {"t": 1.25, "ms": 16.7, "build": "after"}, {"t": 1.5, "ms": 33.3, "build": "after"}, {"t": 1.75, "ms": 33.3, "build": "after"}, {"t": 2.0, "ms": 16.7, "build": "after"}, {"t": 2.25, "ms": 33.3, "build": "after"}, {"t": 2.5, "ms": 16.7, "build": "after"}, {"t": 2.75, "ms": 33.3, "build": "after"}, {"t": 3.0, "ms": 33.3, "build": "after"}, {"t": 3.25, "ms": 33.3, "build": "after"}, {"t": 3.5, "ms": 33.3, "build": "after"}, {"t": 3.75, "ms": 33.3, "build": "after"}, {"t": 4.0, "ms": 33.3, "build": "after"}, {"t": 5.0, "ms": 1083.3, "build": "after"}, {"t": 5.25, "ms": 66.7, "build": "after"}, {"t": 5.5, "ms": 16.7, "build": "after"}, {"t": 5.75, "ms": 16.7, "build": "after"}, {"t": 6.0, "ms": 33.3, "build": "after"}, {"t": 6.25, "ms": 16.7, "build": "after"}, {"t": 6.5, "ms": 33.3, "build": "after"}, {"t": 6.75, "ms": 33.3, "build": "after"}, {"t": 7.0, "ms": 33.3, "build": "after"}, {"t": 7.25, "ms": 16.7, "build": "after"}, {"t": 7.5, "ms": 33.3, "build": "after"}, {"t": 7.75, "ms": 33.3, "build": "after"}, {"t": 8.0, "ms": 16.7, "build": "after"}, {"t": 8.25, "ms": 33.3, "build": "after"}, {"t": 8.5, "ms": 16.7, "build": "after"}, {"t": 8.75, "ms": 33.3, "build": "after"}, {"t": 9.0, "ms": 16.7, "build": "after"}, {"t": 9.25, "ms": 33.3, "build": "after"}, {"t": 9.5, "ms": 16.7, "build": "after"}, {"t": 9.75, "ms": 33.3, "build": "after"}]}, "mark": {"type": "line", "point": true, "tooltip": true}, "encoding": {"x": {"field": "t", "type": "quantitative", "title": "Seconds after the first frame"}, "y": {"field": "ms", "type": "quantitative", "title": "Longest frame interval (ms)", "scale": {"type": "log"}}, "color": {"field": "build", "type": "nominal", "title": null}}}
```

??? warning "Differences from Plane (FATE-124)"
    - **No worker and no IndexedDB cache.** Plane listed building in a worker
      on the threaded build and caching chunks in IndexedDB. Measurement
      showed that neither the residency nor the textures were needed before
      the first frame, so deferring them was enough. That works on every
      build: single-threaded, threaded and WebGL2.
    - **The hosted timings after the change** are estimated from local runs
      until the playtest build deploys from main; they will be measured then.
    - **Load order can never change the simulation**, by construction: the
      synchronous ring holds everything physics reads, and a test proves it.
      No golden replay changed.

### Wasm diet (FATE-132)

By the end of 2026-12-27 the wasm had grown back from 6.68 to 8.15 MB gzip
(VFX, Mission 2, the Hollow AI, the light weapons). `twiggy top` on the served wasm showed two
blocks that the browser does not need in the download:

- **The VFX geometry.** The 14 ported effects' `assets/vfx/<id>.vfxgeo`
  (2.7 MB raw, float data) were `include_bytes!` in `fate_render::vfx::ported`.
  They now stream like the vehicle glbs: [`fate.pak`](../specs/asset-pack.md) holds
  them, the web demo fetches them on the first frame and hands each over with
  `fate_render::vfx::provide_geometry`, and native reads them from `assets/`
  on first use (the same roots as the glbs). The prewarm parses one effect a
  frame as it arrives, inside the 4 ms `vfx_prewarm_ms` budget, then builds
  its pipelines as before. An effect whose geometry has not arrived does not
  spawn (the event is dropped, as for any unported effect), and a
  `vfx.<id>` scene waits for it. Captures are unchanged: their hash covers the
  same geometry files.

    ![fire-explosion in the browser, drawn from streamed geometry](../assets/img/fate-132/vfx-streamed.jpg)

    *`?scene=vfx.fire-explosion` served from `dist/web`: the scene waits for
    `fire-explosion.vfxgeo`, then cycles the effect.*

- **The function-name section** (3.15 MB raw).
  `scripts/wasm-bindgen.sh` serves the wasm without it and keeps a named
  copy for reading panic stacks: see
  [CI, Reading a web panic](../guides/ci.md#reading-a-web-panic).

The saving of a cut is measured, not summed: it is about the gzip size of
the removed bytes on their own, give or take what they shared with the rest
of the module:

$$
\Delta = gz(M) - gz(M \setminus X) \;\approx\; gz(X)
$$

!!! example "Worked example: the VFX geometry"
    On its own the geometry gzips to $gz(X)$ = 0.43 MB (430,012 bytes; float
    data compresses poorly). Removing it took the wasm from $gz(M)$ = 8.154 to
    7.694 MB: $\Delta$ = 8.154 − 7.694 = **0.46 MB**. This is slightly more than
    $gz(X)$, because the `include_bytes!` table and the alignment padding went
    with it. The geometry still downloads, but only on the web, after the first frame, and
    the browser caches it apart from the wasm, so a new build does not
    download it again.

```mermaid
xychart-beta
    title "Served wasm, MB gzip -9 (no wasm-opt)"
    x-axis ["main (4fecc63)", "+ VFX geometry streamed", "+ no name section"]
    y-axis "MB" 0 --> 9
    bar [8.154, 7.694, 7.264]
    line [7.5, 7.5, 7.5]
```

*The line is the new CI budget, `[web] wasm_gz_mb` = 7.5 (it was 9).*

| Web build | main (4fecc63) | VFX geometry streamed | And no name section |
| --- | --- | --- | --- |
| wasm, raw | 24.78 MB | 22.16 MB | 19.08 MB |
| wasm, gzip -9 | 8.154 MB | 7.694 MB | **7.264 MB** |
| name section, raw | 3.15 MB | 3.15 MB | 0 (in `.names.wasm`) |

What is left in `.rodata`, raw: the sim's geometry-only glbs
(`content::MODELS` and `PROP_MODELS`, 25 files, 4.1 MB; 1.22 MB gzip for
the vehicles and 1.50 MB for the props), the ported WGSL and draw lists
(1.9 MB, 0.19 MB gzip), fonts (0.83 MB, 0.40 MB gzip) and icons (0.34 MB).
Part 2 streams the sim's copies on the web only, fetching only the ones the
scene needs. Native, the tests and the goldens keep `include_bytes!`, so the
golden hashes do not change.

??? warning "Differences from Plane (FATE-132)"
    - **The VFX geometry saves 0.46 MB, not 4.6 MB.** The 4.57 MB in the PR 96
      twiggy notes is raw bytes, and includes the WGSL and draw lists. The
      geometry is 2.7 MB raw but only 0.43 MB gzip.
    - **The name section goes too**, which was not in the plan: 0.43 MB gzip.
      Panic stacks are read with the named copy instead (FATE-119 had kept
      the section in the served wasm for this).
    - **The WGSL and draw lists stay compiled in** (0.19 MB gzip). The
      pipelines need them, and streaming them would add a second wait before
      an effect can build.
    - **Under 7 MB comes in part 2.** Part 1 reaches 7.26 MB. The sim's
      geometry copies are the largest block left, about 2.7 MB gzip.

#### Part 2: the sim's models stream per scene

The web build no longer embeds the sim's geometry-only glbs
(`content::MODELS`, `PROP_MODELS` and `WEAPON_MODELS`, 23 files, 1.60 MB
gzip; part 1's 2.7 MB estimate counted props that are not embedded). The
tables keep their paths on wasm, and native, the tests and the goldens keep
the bytes, so no golden hash changes.

```mermaid
flowchart LR
  B["fate-game build.rs<br/>OUT_DIR/sim/*.glb"] -->|"build-pak.sh web"| W["fate.pak: assets/sim/…"]
  S["Scenario::models()<br/>(per scenario file)"] --> L["scene_models(scene)"]
  L -->|"fetch before setup"| P["content::provide_model"]
  V["save in IndexedDB"] -->|"garage_models(garage)"| P
  W --> P
  P --> Lib["content::library()<br/>garage::library() (rebuilt)"] --> Sim["scene build, spawns"]
```

- **Each scene declares its spawn tables** in its own file
  (`Scenario::models`): vehicles, props, structures, extra parts, missions
  (their start vehicle and tyres and every vehicle a beat spawns) and the
  loaner. `SceneModels::paths` turns them into glb paths. A scene that
  declares nothing fetches every model, so an undeclared scene still works.
- **The web client fetches before it builds.** `web.rs` awaits the
  declared models from `assets/sim/<path>`, then builds the scene. When the
  save store opens, it reads the save's garage and fetches those vehicles'
  models before the save is applied. `garage::library()` rebuilds once a
  batch arrives, because callers hold `&'static` references.
- **No spawn waits for a model.** A spawn deferred until its model arrived
  would land on a different tick from native and break web replays.
- **Tests** (`crates/game/tests/scene_models.rs`):
  - every declaring scene is built and run for 300 ticks with a recording
    library (`fate_sim::vehicle::record_models`), and any model it touches
    outside its declaration fails;
  - every vehicle file is spawned alone and must touch only the models
    `content::vehicle_models` lists, which covers the run-time spawn tables;
  - a save holding a sedan, which the camp does not list, gets its models
    from the save.

The first-frame cost is the fetch of the declared models, made after the
renderer is up and before the scene build:

$$
t_{\text{first}} \approx t_{\text{renderer}} + t_{\text{fetch}}(G_{\text{scene}}) + t_{\text{build}} + t_{\text{frame}}
$$

!!! example "Worked example: Mission 1, local devserve"
    Mission 1 declares the art pickup, its street tyres, the crane its
    beats spawn, the loaner, the garage bay and the parts shelf. The
    renderer is up at 364 ms and the models are in at 407 ms, so
    $t_{\text{fetch}}$ = 43 ms. The scene is built at 801 ms and the first frame
    comes at 927 ms, against 896 ms with part 1, a cost of about 30 ms.
    On the hosted build the fetch is one round trip for the scene's
    copies (the pickup is 42 KB gzip), well inside the 0.2 s allowed.

| Web build | main (6344350, CI) | Part 2 (local, same tools) |
| --- | --- | --- |
| wasm, raw | 19.28 MB | 16.58 MB |
| wasm, gzip -9 | 7.365 MB | **5.84 MB** |
| CI budget `wasm_gz_mb` | 7.5 MB | **6.4 MB** |
| Mission 1 first frame, local | 896 ms (part 1) | 927 ms |

??? warning "Differences from Plane (FATE-132 part 2)"
    - **Per-scenario declarations, not a generated manifest.** Scenarios
      are code, so a build step would have had to run them. Each scenario
      lists its spawn tables in its own file (approved in review), and the
      recording test keeps the lists honest.
    - **The save's garage is fetched when the save store opens**, not
      before the scene is built. The scene does not step until the save is
      attached, so its vehicles are there before they can spawn, and the
      first frame never waits for IndexedDB.

#### FATE-159: the fonts and the load-only crates

By 2026-12-29 the served wasm was 6.770 MB gzip on CI against the 6.8 MB budget (99.6 %), so the
next feature would have broken it. The budget stays at 6.8 MB; the build got smaller instead,
with no feature dropped.

`twiggy top` on the named build (`fate_client_web_bg.names.wasm`), grouped by crate, raw bytes:

| Item | Raw | Note |
| --- | --- | --- |
| `.rodata` (embedded data) | 4.80 MB | fonts 0.83 MB (**0.40 MB gzip**), ported WGSL and draw lists 1.70 MB (0.19 MB gzip), icons 0.48 MB |
| fate-game | 1.87 MB | the sim, its systems and its data loaders |
| core, alloc | 2.60 MB | generic code instantiated everywhere |
| bevy_ecs | 1.19 MB | per frame |
| rapier3d, parry3d | 1.77 MB | per frame |
| naga | 0.90 MB | shader translation, at pipeline creation only |
| wgpu-core | 0.64 MB | per frame |
| ron | 0.60 MB | data loading |
| read-fonts, harfrust, skrifa | 1.10 MB | text shaping and glyph rasterising |
| zune-jpeg | 0.25 MB | texture decoding, at load |

Two cuts, measured one after the other with `scripts/ci/wasm-size.sh` (gzip -9 of the served
wasm-bindgen output, MB = 2²⁰ bytes, local build):

1. **The UI fonts are subset** (`scripts/subset-fonts.sh`, fonttools `pyftsubset`). Inter 4.1
   carries Cyrillic, Vietnamese and the extended Latin blocks, and optional OpenType features
   (stylistic sets, character variants). egui shapes text with harfrust and asks for no optional
   feature, and nothing in `data/` or `crates/` uses those scripts. Kept: Basic Latin to Latin
   Extended-A, Greek, punctuation, super- and subscripts, currency, arrows, maths, technical
   symbols, the circled letters of the gamepad prompts, box drawing, blocks, shapes, symbols and
   dingbats. The outlines, the hinting and the features a shaper applies by default (kern, liga,
   calt, ccmp, mark and the rest) are unchanged, so text renders exactly as before. The two fonts
   went from 831 KB to 354 KB raw, and from 400 KB to 170 KB gzip.
2. **Size over speed for the parsers that run only while loading**: `opt-level = "z"` in
   `wasm-release` for naga (shader translation, at pipeline creation), gltf and gltf-json (the
   glTF structure), ron and serde_json (the data files). None of them runs per frame. Generic
   code they own that is instantiated in another crate (the serde visitors in fate-game, for
   example) keeps that crate's opt-level. The image decoders and inflaters (png, fdeflate,
   miniz_oxide, zune-jpeg) were tried at "z" too and put back: they saved 2.7 KB gzip, and the
   fleet's first 300 frames cost a median 144 ms more CPU with them.

$$
\Delta = gz(M) - gz(M') \qquad \text{headroom} = 6.8 - gz(M')
$$

!!! example "Worked example: the whole cut"
    $gz(M)$ = 6.746 MB (7,073,283 bytes) before, $gz(M')$ = 6.453 MB (6,766,807 bytes) after:
    $\Delta$ = 306,476 bytes = **0.292 MB** (306 KB). The fonts' own share is about their
    $gz(X)$, 400 − 170 = 230 KB; the parsers at "z" are the other 76 KB. The headroom goes
    from 0.054 MB (0.8 %) to **0.347 MB** (5.1 %).

```mermaid
xychart-beta
    title "Served wasm, MB gzip -9 (local build, same tools)"
    x-axis ["main (ac27190)", "FATE-159: fonts subset, parsers at opt-level z"]
    y-axis "MB" 6 --> 7
    bar [6.746, 6.453]
    line [6.8, 6.8]
```

*The line is the unchanged budget, `[web] wasm_gz_mb` = 6.8.*

| Web build | main (ac27190) | FATE-159 |
| --- | --- | --- |
| wasm, raw | 19.32 MB | 18.66 MB |
| wasm, gzip -9 | 6.746 MB | **6.453 MB** |
| headroom to 6.8 MB | 0.054 MB | **0.347 MB** |
| fonts, gzip | 400 KB | 170 KB |

**Frame time on the web is unchanged** (`scripts/perf-web.mjs`, headless Chromium, WebGPU on
an M-series Mac, the before and after builds served side by side and run in alternating pairs;
CPU per frame on the main thread, the frame interval was 16.7 ms throughout):

| Scene | Pairs | CPU p50, before → after | CPU p99 | Paired median difference |
| --- | --- | --- | --- | --- |
| Mission 1 (`test.m1.autoplay`, 200 s) | 3 | 2.80 → 2.80 ms | 11.6 → 11.6 ms | 0.0 ms |
| fleet (`bench.fleet30`, 30 s), in play (after frame 300) | 5 | 9.2 → 9.2 ms | 14.4 → 14.7 ms | p50 0.0, p99 +0.5 ms (one pair +12.7, the others −1.0 to +1.1) |
| fleet, start-up (first 300 frames, total CPU) | 5 | 3,629 → 3,600 ms | | −43 ms |

Mission 1 was measured on the first cut, which also had the image decoders at "z" (a superset
of the shipped change); the fleet on both.

**The font check.** `crates/ui/tests/font_coverage.rs` fails if either face lacks a
character from the floor (printable ASCII, Latin-1, Latin Extended-A, and ° µ × ÷ ± · • – — … −
and the arrows, for what players type: the F8 note and vehicle names), from any string literal
in `data/**/*.ron`, or from any string literal in fate-ui, fate-client-web, fate-client-native
or fate-game. It found one gap that predates the subset: the note's and the rename field's
caret was U+258F, which Inter never had, so no caret showed. Both are now a thin bar.

| Before | After |
| --- | --- |
| ![The note with no caret](../assets/img/fate-159/note-caret-before.png) | ![The note with a bar caret](../assets/img/fate-159/note-caret-after.png) |

??? warning "Differences from Plane (FATE-159 task 2)"
    - **No wasm-opt.** `wasm-opt -Oz` (binaryen 134) on the same build saves only 68 KB gzip
      (it shrinks the raw module 4 %, but the result compresses worse), and `-O3` 56 KB. It
      would add binaryen to the CI wasm job, the docs deploy and the playtest packages, and its
      own frame-time proof, for a fifth of the cut. Not done.
    - **No codegen-units or opt-level change for the whole build.** It is already
      `codegen-units = 1`, `lto = true`; an opt-level for size on the hot crates (the sim,
      bevy_ecs, rapier, wgpu) would cost frame time.
    - **Panics and formatting stay.** wasm32 already aborts on panic; removing the panic
      messages needs nightly's `panic_immediate_abort`, and the messages are how web panics are
      read (`.names.wasm`).
    - **The ported WGSL keeps its comments**: they carry the effects' MIT notices, and
      stripping them would save about 21 KB gzip.

#### FATE-60: the lobby module

Online play put the SpacetimeDB SDK into the client, and with Scrapyard Brawl on top the wasm was
7.229 MB gzip, over the 7.2 MB budget. The budget stays; two cuts bring it to 6.783 MB:

1. **The lobby is a wasm module of its own** (`crates/lobby-web`,
   [how it works](matchmaking.md#the-browsers-lobby-module)). The page fetches it only for online
   play: −0.320 MB.
2. **Text shaping and glyph outlines at `opt-level = "z"`** (read-fonts, harfrust, skrifa, vello_cpu,
   vello_common, kurbo): −0.126 MB. egui lays a string out and rasterises its glyphs once, then keeps
   both.

```mermaid
xychart-beta
    title "First download: client wasm, MB gzip -9"
    x-axis ["SDK linked in", "lobby module", "and text at z"]
    y-axis "MB" 6.4 --> 7.4
    bar [7.229, 6.909, 6.783]
    line [7.2, 7.2, 7.2]
```

*The line is the unchanged budget, `[web] wasm_gz_mb` = 7.2.*

| MB = 2²⁰ bytes, `scripts/ci/wasm-size.sh` | Raw | gzip -9 | brotli -q 11 |
| --- | --- | --- | --- |
| Client, SDK linked in | 21.063 | 7.229 | 4.978 |
| Client, after both cuts | 19.784 | **6.783** | 4.687 |
| Lobby module, online play only | 1.104 | 0.411 | 0.317 |
| Client on the main it landed on (8222fe31) | 19.865 | **6.814** | 4.705 |

$$
\text{headroom} = 7.2 - 6.814 = 0.386\ \text{MB}
\qquad
\text{an online player's total} = 6.783 + 0.411 = 7.194\ \text{MB}
$$

An online player downloads 0.035 MB less than with the SDK linked in, and everyone else 0.446 MB less.
The module alone is bigger than the 0.320 MB it took out of the client, because each module carries its
own allocator, formatting and collections. CI's runner reads about 0.025 MB more than this Mac for the
same tree.

**Frame time is unchanged** (`scripts/perf-web.mjs`, headless Chromium, WebGPU, 1920 × 1080, on an
M-series Mac shared with other builds; before and after run in alternating pairs, the median of three;
CPU per frame on the main thread, which the browser times in steps of 0.1 ms):

| Scene | CPU p50, before → after | CPU mean | CPU p99 | Frame interval p99 |
| --- | --- | --- | --- | --- |
| Mission 1 (`test.m1.autoplay`, 200 s) | 2.5 → 2.5 ms | 3.94 → 3.92 ms | 11.5 → 11.4 ms | 16.7 → 16.7 ms |
| Networked, 30 players (`activity.yard_skirmish`, 30 s with the start-up) | 2.2 → 2.3 ms | 2.49 → 2.52 ms | 6.4 → 6.3 ms | 16.7 → 16.7 ms |

The networked differences are inside the spread between runs of the same build (p50 2.2 to 2.3 ms, mean
2.45 to 2.54 ms).

**Going online** (local store, five cold starts, 50 Mbps with 20 ms a request, gzip): the module
downloads in 0.38 s and the player is signed in 0.48 s after the page asks for it, 0.03 s after the first
frame. It loads beside the start, so the wait is not seen.

??? warning "Differences from Plane (FATE-60 wasm diet)"
    - **The lobby module's size has no budget.** CI's `wasm` job prints it; only the client's is checked.
    - **It loads with the page when `?meta=` is set**, not when **Play online** is pressed: a player with a
      store is signed in by the time they press it.
    - **The browser's lobby reconnects by itself** when the store goes away, as the desktop's does: with
      the token it kept, after 250 ms, then twice as long each time up to 10 s, one attempt at a time
      (`crates/lobby-web`). The menu says "reconnecting" meanwhile. `scripts/web-sign-in.mjs` checks it
      in headless Chrome through a proxy that cuts the store's sockets.

## client-native

```text
fate-client-native [--scene smoke.pickup1] [--seed 1] [--backend auto|gl]
                   [--size 1280x720] [--no-vsync]
                   [--play] [--menu] [--hud game|demo|off]   # FATE-38
                   [--playtest] [--save-dir DIR]             # FATE-116
                   [--frames N]                     # run N frames, print fps, exit
                   [--screenshot out.png [--frames 240]]
                   [--record-inputs run.fateinputs.ron]
```

- **Input and UI.** Keys go through the action map ([Controls](../guides/controls.md)): Esc pauses, I or Tab opens the inventory and garage screen, C switches between chase and orbit, and F8 writes a feedback note. Outside play mode, dragging orbits and scrolling zooms.
- **`--playtest`.** Starts the playtest build: the scene, play mode and title menu come from `data/playtest.ron`. Settings, the inventory save and feedback notes go to the per-user data folder: Application Support on macOS, `%APPDATA%` on Windows, the XDG data folder elsewhere. The desktop downloads start with it ([Playtest](../guides/playtest.md)).
- **`--save-dir`.** Moves those files elsewhere; the default is `save/`.
- **Screenshots.** `--screenshot` advances exactly 1/60 s per frame and renders the last frame through `Renderer::capture`, so the image doesn't depend on machine speed.

## client-web

- **Start.** `start(canvas_id)` (wasm-bindgen, async) creates the renderer on the canvas, starts the `requestAnimationFrame` loop and sets the canvas attribute `data-backend` to `WebGPU` or `WebGL2`.
- **URL flags.**

    | Flag | Effect |
    | --- | --- |
    | `?backend=webgl2` | Forces the WebGL2 fallback |
    | `?scene=smoke.drop`, `?seed=N` | Picks the scenario and its seed |
    | `?play=1`, `?hud=`, `?menu=` | Play mode, the HUD's values, a menu screen (FATE-38) |
    | `?playtest=1` | Takes the scene, play mode and menu from `data/playtest.ron`, unless the URL gives them |

- **Size.** The canvas follows its CSS size times `devicePixelRatio`. The overlay shows `ISOLATED YES` when `crossOriginIsolated` is true.
- **Frame cost.** `data-cpu-ms` and `data-gpu-ms` on the canvas give the smoothed cost of a frame, even when the browser throttles the window.
- **Page and builds.**
    - `crates/client-web/web/index.html` is the page. It imports `coi.js` first. On a host that can't send COOP/COEP headers (GitHub Pages), that registers `coi-sw.js`, a service worker that adds them, waits until the worker is active and reloads once. On a host that sends them it does nothing. `?coi=0` skips the worker, to try the non-isolated path on the hosted build. Hosting: [ADR 0014](../adr/0014-web-hosting.md).
    - `scripts/web-build.sh` builds `dist/web`.
    - `scripts/web-play-package.sh` packs the hosted playtest build that Pages serves at `/play/`.


### Start-up without waiting for the save store

A cold first visit to the hosted build once spent 2.3 s between the scene
being built and the UI coming up (another cold run took 0.12 s). Fonts and
icons are compiled in and the title backdrop streams without blocking, so
the one wait in that gap was the save store: `IdbStore::open` (IndexedDB),
which on a first visit can take seconds while the browser sets up the
origin's storage. `start` no longer awaits it. The frame loop and the UI
start at once; the store opens in a background task and attaches when it
resolves, and until then the scene does not step (the same pause the title
menu uses), so a saved Mission 1 checkpoint still resumes before play.

**Without IndexedDB.** If the open fails (private mode, storage blocked) or
has not finished after 3 s (`SAVE_WAIT_MS`), the scene starts and plays
without saves, `data-save` reads `unavailable`, and a one-line notice says
so: "Saves are unavailable in this browser (storage blocked); playing
without saves." A store that opens after the 3 s is dropped, so a late
checkpoint cannot jump the game mid-play. `?saves=off` takes the same path,
for testing it.

![The notice when saves are unavailable (`?saves=off`), below the intro's letterbox](../assets/img/fate-37-startup/saves-off.jpg)

$$
t_{\text{ui}} - t_{\text{scene}} = t_{\text{audio}} + t_{\text{GameUi}} \quad\text{(was } {} + t_{\text{IndexedDB}}\text{)}
$$

!!! example "Worked example: three cold visits each (fresh browser profile, empty cache and storage)"
    Before: scene → UI 71, 78 and 77 ms, of which IndexedDB 49–55 ms; first
    frame 205–213 ms after the scene. After: scene → UI 21–22 ms, first frame
    72–79 ms after the scene, and the store attaches 89–191 ms after the UI,
    in parallel. A slow first-visit IndexedDB now delays only the first
    step of the scene, not the first frame or the UI.

| Cold visit (playtest package, `devserve.py`) | Scene → UI | Scene → first frame | Save store |
| --- | --- | --- | --- |
| Before 1 / 2 / 3 | 71 / 78 / 77 ms | 205 / 213 / 212 ms | awaited (49 / 55 / 54 ms) |
| After 1 / 2 / 3 | 22 / 22 / 21 ms | 79 / 76 / 72 ms | in the background, attached 98 / 89 / 191 ms after the UI |

??? warning "Differences from the task"
    - **Not reproduced:** six cold local visits and two cold hosted ones
      show 37–78 ms between scene and UI, not 2.3 s; the fix removes the one
      wait there that can take that long.
    - **Measured in Orca's Chromium** with a fresh isolated profile per
      visit (cache and storage empty), not headless Chromium, which is not
      on the dev machine.
