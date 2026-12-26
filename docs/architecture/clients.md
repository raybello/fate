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
                   [--frames N]                     # run N frames, print fps, exit
                   [--screenshot out.png [--frames 240]]
```

- Keys: `C` switches between chase and orbit, dragging orbits, scrolling
  zooms, `Esc` quits.
- The window title shows the backend and frame time. The in-frame overlay
  shows the same, so screenshots carry it.
- `--screenshot` advances exactly 1/60 s per frame and renders the last frame
  through `Renderer::capture`, so the image does not depend on machine speed.

## client-web

- `start(canvas_id)` (wasm-bindgen, async) creates the renderer on the
  canvas, starts the `requestAnimationFrame` loop and sets the canvas
  attribute `data-backend` to `WebGPU` or `WebGL2`.
- URL flags: `?backend=webgl2` forces the fallback, `?scene=smoke.drop` picks
  a scenario and `?seed=N` sets the seed.
- The canvas follows its CSS size times `devicePixelRatio`. The overlay
  shows `ISOLATED YES` when `crossOriginIsolated` is true.
- `crates/client-web/web/index.html` is the page. `scripts/web-build.sh`
  builds `dist/web`.
