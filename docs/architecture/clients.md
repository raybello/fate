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
