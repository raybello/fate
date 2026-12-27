# Clients

!!! abstract "Status: Phase 0 demo (FATE-17)"
    Both clients open a drawable (a winit window or a browser canvas), build a
    scenario from `fate-game`, step it through `core::App::run_frame` and draw
    it with [`fate-render`](render.md). How to run them:
    [Running web and native](../guides/running-web-and-native.md).

**Role:** thin shells: `client-web` is a wasm-bindgen cdylib for the browser and `client-native` a desktop binary. Both link every client-side crate.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

??? warning "Differences from Plane (FATE-17, spec 06a §8)"
    - The dev server is `scripts/devserve.py` (standard-library python3), not a
      `tools/devserve` Rust binary. The lead's brief allowed either, and the
      Python one adds no dependencies. It serves `dist/web`, the directory CI
      already used, rather than `web/dist`.
    - The demo scene code lives once, in `crates/client-web/src/demo.rs`, and
      `client-native` compiles the same file with `#[path]`.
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
  subgraph demo["client-web/src/demo.rs (both clients)"]
    vis["BodyShapes → MeshData::from_shape<br/>→ upload_mesh, materials"]
    fr["Demo::frame(dt):<br/>run_frame, interp(prev, cur, alpha),<br/>camera, overlay"]
  end
  sc --> rs --> ph --> vis --> fr
  fr --> nat["client-native<br/>winit, end_frame or capture"]
  fr --> web["client-web<br/>requestAnimationFrame, end_frame"]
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

## Vehicle models

FATE-119: the clients no longer compile the vehicle and prop glbs or the
title backdrop in. FATE-109's fleet had made the web build 15.8 MB gzip, most
of it textures, and kept the props out of the web build altogether.

```mermaid
flowchart LR
    G["assets/vehicles/*/*.glb<br/>(full: meshes, textures)"] -->|build.rs strips| S["OUT_DIR/sim/*.glb<br/>nodes, positions, triangles"]
    S -->|include_bytes| M["content::MODELS, PROP_MODELS<br/>(sim, goldens)"]
    G -->|copy-streamed-assets.sh| W["dist/web, site/play,<br/>desktop packages: assets/…"]
    B["assets/ui/title_bg.png<br/>(stream: true)"] -->|copy-streamed-assets.sh| W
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
  macOS bundle's `Contents/Resources`, the current folder or the checkout.
  The web client fetches it relative to the page and answers `Pending` until it
  arrives; art vehicles and the showcase try again each frame.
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

- **Packaging.** `scripts/copy-streamed-assets.sh <dir>` copies the glbs that
  `data/parts`, `data/vehicles` and `data/props` reference, and the streamed
  UI images. `web-build.sh`, `web-play-package.sh`, the CI `wasm` job and
  `package-desktop.sh` run it.
- **Load-time marks.** The canvas gets `data-first-frame-ms` and
  `data-models-ms` (ms since navigation), and the console logs the start-up
  phases: wasm ready, renderer, scene, UI.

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
(no wasm-opt), as `scripts/ci/wasm-size.sh` does. CI enforces 8 MB (`perf-budgets.toml`),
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
    - `crates/client-web/web/index.html` is the page. On a host that can't send COOP/COEP headers, it registers `coi-sw.js`, a service worker that adds them, and reloads once.
    - `scripts/web-build.sh` builds `dist/web`.
    - `scripts/web-play-package.sh` packs the hosted playtest build that Pages serves at `/play/`.
