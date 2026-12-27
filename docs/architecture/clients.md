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

FATE-119: the clients no longer compile the vehicle glbs in. FATE-109's
fleet had made the web build 15.8 MB gzip, three quarters of it textures.

```mermaid
flowchart LR
    G["assets/vehicles/*/*.glb<br/>(full: meshes, textures)"] -->|build.rs strips| S["OUT_DIR/sim/*.glb<br/>nodes, positions, triangles"]
    S -->|include_bytes| M["content::MODELS<br/>(sim, goldens)"]
    G -->|copy-vehicle-assets.sh| W["dist/web, site/play,<br/>desktop packages: assets/…"]
    W -->|"fetch (web) / read (native)"| A["demo::assets::glb"]
    A -->|Ready| U["UploadedModel → part group"]
    A -->|Pending| P["render shapes in primer grey<br/>+ LOADING VEHICLE MODELS (n)"]
```

- **The sim** reads `content::MODELS`: `crates/game/build.rs` writes a copy of
  each glb with only its node tree, positions and indices. A test checks that
  every copy loads the same `fate_sim::vehicle::Model` as its source, so hulls,
  anchors, render shapes and the golden hashes do not change.
- **Drawing** asks `demo::assets::glb(path)` for the full file on first use.
  Native reads `assets/…` under `$FATE_ASSETS`, the executable's folder, the
  macOS bundle's `Contents/Resources`, the current folder or the checkout.
  The web client fetches it relative to the page and answers `Pending` until it
  arrives; art vehicles and the showcase try again each frame.
- **The placeholder.** Until its glb arrives, a part draws its render shapes
  (the collision hulls) in flat primer grey, and the screen shows
  `LOADING VEHICLE MODELS (n)` under the compass.

    ![The playtest pickup waiting for its glb: primer-grey hulls and the loading line](../assets/img/fate-119/loading.jpg)

    ![The same view once the glb has arrived](../assets/img/fate-119/loaded.jpg)

    *The hosted playtest build served with a 22 s delay on `.glb` requests:
    waiting, then loaded.*
- **Packaging.** `scripts/copy-vehicle-assets.sh <dir>` copies the glbs that
  `data/parts` and `data/vehicles` reference. `web-build.sh`,
  `web-play-package.sh`, the CI `wasm` job and `package-desktop.sh` run it.
- **Load-time marks.** The canvas gets `data-first-frame-ms` and
  `data-models-ms` (ms since navigation), and the console logs the start-up
  phases: wasm ready, renderer, scene, UI.

The first download of a scene is the wasm and its JS plus the models the scene
uses:

$$
D = W + J + \sum_{m \,\in\, \text{scene}} G_m
$$

!!! example "Worked example: the hosted playtest (Mission 1)"
    Gzip sizes. $W$ = 7.60 MB (the wasm), $J$ = 0.02 MB (the JS), and the scene
    has one model, the pickup, $G$ = 0.31 MB: $D$ = 7.60 + 0.02 + 0.31 =
    **7.93 MB**, against 15.83 MB before. All 12 models together are 8.9 MB
    gzip (11.0 MB raw), fetched only when a scene needs them.

| Web build | Before (main, 9047731) | After |
| --- | --- | --- |
| wasm, raw | 32.66 MB | 23.28 MB |
| wasm, gzip -9 | 15.81 MB | 7.60 MB |
| embedded vehicle glbs, raw | 11.0 MB (12 full files) | 1.9 MB (geometry only, 0.80 MB gzip) |
| playtest first download, gzip | 15.83 MB | 7.93 MB |

| Time to first frame, `?playtest=1` | Before | After |
| --- | --- | --- |
| Hosted `/fate/play/`, first visit | 15.4 s (the wasm in by 5.6 s) | after the deploy |
| Hosted, cached | 10.0–10.2 s | after the deploy |
| Local `devserve.py`, cached, same machine | 9.4–9.8 s | 9.5–9.6 s |

Sizes are MB = 2²⁰ bytes, measured with `gzip -9` on the wasm-bindgen output
(no wasm-opt), as `scripts/ci/wasm-size.sh` does. Times are first contentful
paint in Orca's Chromium pane (M1 Pro). The download is what streaming saves.
Once the wasm is in, building the Mission 1 scene takes 9.1–9.2 s on the
main thread (console: wasm ready 0.10 s, renderer 0.11 s, scene 9.16–9.25 s),
and that sets the cached time.

??? warning "Differences from Plane (FATE-119)"
    - **The physics data stays in the glb format.** The embedded copy is the
      same glb with its textures, normals and UVs removed, made at build time,
      rather than separate hull and anchor files. The sim's loader is unchanged.
    - **The placeholder is the part's collision shape** in primer grey, with a
      loading line, rather than a generic box.
    - **About 6 MB is not reached:** 7.60 MB. The rest is code (3.96 MB gzip),
      the title backdrop (1.09 MB, an opaque PNG), the VFX geometry and fonts
      (0.87 MB), and the wasm name section (0.38 MB, kept for readable panic
      stacks in playtest reports).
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
