# Running web and native

Both clients show the Phase 0 demo: a scenario from `fate-game` stepped by
the real sim, drawn by [`fate-render`](../architecture/render.md). See
[Clients](../architecture/clients.md) for how they work.

## Native

```sh
cargo run -p fate-client-native                        # smoke.pickup1, chase camera
cargo run -p fate-client-native -- --scene smoke.drop  # balls and boxes, orbit camera
cargo run --release -p fate-client-native -- --frames 600 --no-vsync   # quick fps check
cargo run -p fate-client-native -- --screenshot shot.png --frames 300  # reproducible PNG
```

`C` switches camera, drag orbits, scroll zooms, `Esc` quits. `--backend gl`
forces OpenGL on Linux and Windows. macOS has no native GL in wgpu.

## Web

You need the shared wasm-bindgen CLI at the version `Cargo.lock` pins
(0.2.131 today; see [Building](building.md#browser-wasm32)). The build script
checks it. wasm-opt is
optional; the script uses it when it is on `PATH`.

```sh
scripts/web-build.sh          # wasm-release build into dist/web (6.7 MB gzip) + streamed assets/
scripts/web-build.sh --dev    # faster `release` profile
scripts/devserve.py           # http://127.0.0.1:8080/, cross-origin isolated
```

| URL | Shows |
| --- | --- |
| `http://127.0.0.1:8080/` | WebGPU if the browser has it, else WebGL2 |
| `http://127.0.0.1:8080/?backend=webgl2` | WebGL2 forced, to check the fallback |
| `http://127.0.0.1:8080/?scene=smoke.drop&seed=3` | Another scenario and seed |

The overlay names the backend in use and shows `ISOLATED YES` when
`crossOriginIsolated` is true. `scripts/devserve.py --no-isolation` serves
without the headers, to check the non-isolated path (FATE-18).

### Threads and SIMD spike

```sh
scripts/web-build-bench.sh && scripts/devserve.py   # http://127.0.0.1:8080/threads.html
```

The page meshes 64 terrain chunks on one thread and on a worker pool in four
builds (stable or nightly-threaded, SIMD on or off). It needs the shared
`nightly-2026-08-21` toolchain for the threaded builds. See
[Threading](../architecture/threading.md) and
[ADR 0003](../adr/0003-web-threads.md).

### Why the headers

The page must be served with `Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp`. Without them the browser
withholds `SharedArrayBuffer`, and WebAssembly threads (FATE-18) cannot run.
`devserve.py` also sends `Cross-Origin-Resource-Policy: same-origin`, the
`.wasm` MIME type and `Cache-Control: no-store`.

```mermaid
sequenceDiagram
  participant B as Browser
  participant S as devserve.py
  B->>S: GET /index.html
  S-->>B: COOP same-origin, COEP require-corp
  B->>S: GET fate_client_web.js, fate_client_web_bg.wasm
  S-->>B: text/javascript, application/wasm
  Note over B: crossOriginIsolated === true
  B->>B: start("fate"): WebGPU, else WebGL2
```

### Browsers checked

| Browser | WebGPU | `?backend=webgl2` | Isolated |
| --- | --- | --- | --- |
| Safari 26 (macOS 26, M1 Pro) | ✅ | ✅ | ✅ |
| Chromium 156 (Electron 45) | ✅ | ✅ | ✅ |
| Chrome | not checked yet: there is no Chrome on the dev machine | | |

Chromium with WebGPU disabled (`--disable-features=WebGPU`) takes the same
code path as `?backend=webgl2`: wgpu finds no `navigator.gpu` and creates the
WebGL2 instance.

!!! note "Frame rate in embedded browsers"
    Orca's embedded browser pane caps every animated canvas at about 15 fps,
    an empty 2D-canvas loop included, and background Safari windows run at
    30 fps. To judge frame time, use a foreground browser window.
