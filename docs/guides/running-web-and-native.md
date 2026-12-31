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
scripts/web-build.sh          # wasm-release build into dist/web (6.7 MB gzip) + fate.pak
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

### Hosted build: isolation without headers

The hosted build is on Cloudflare (the Worker `fate`, static assets) at <https://fate.raymondbello11.workers.dev/play/>, which
sends the headers itself from `tools/deploy/web/_headers`, so the page is
isolated on its first load. The docs workflow deploys it on every push to
`main` (`cloudflare deploy`, `wrangler deploy` with `tools/deploy/web/wrangler.toml`) and then checks it in headless Chrome
(`cloudflare isolation`). The same build stays on GitHub Pages at
<https://raybello.github.io/fate/play/> as the fallback. GitHub Pages can't send
the headers. The page imports `coi.js` first, which registers `coi-sw.js`. That
service worker re-serves every response with the headers. `coi.js` waits until
the worker is active, then reloads once, so the second load is isolated. On a
host that sends the headers itself (`devserve.py`, or the proposed Cloudflare
Pages with `tools/deploy/web/_headers`), it does nothing. Add `?coi=0` to skip
the worker. [ADR 0014](../adr/0014-web-hosting.md) has the hosting decision.

```mermaid
sequenceDiagram
  participant B as Browser
  participant W as coi-sw.js
  participant P as GitHub Pages
  B->>P: GET /play/ (no COOP/COEP)
  P-->>B: index.html
  B->>B: coi.js: register coi-sw.js, wait for ready
  B->>B: reload (once)
  B->>W: GET /play/, the wasm, the assets
  W->>P: fetch
  P-->>W: response
  W-->>B: response + COOP, COEP, CORP
  Note over B: crossOriginIsolated === true
```

`scripts/web-coi.mjs` checks this in headless Chrome. CI's
`web isolation and sign-in (headless Chrome)` job runs it on every code PR, and the docs
workflow runs it against the live site after each deploy:

```sh
scripts/web-play-package.sh dist/web site/play        # after scripts/web-build.sh
node scripts/web-coi.mjs --root site --cases play      # served with no headers, as Pages does
node scripts/web-coi.mjs --root site --cases play --headers           # the host sends them
node scripts/web-coi.mjs --root site --cases play --mbps 50 --repeat  # cold and warm load at 50 Mbps
node scripts/web-coi.mjs --url https://raybello.github.io/fate/ --cases play   # the live site
```

The check's `errors` list holds the page's console errors and every response
of 400 or more with its URL. Full Chrome (CI's) also asks for `/favicon.ico`
by itself, and that request shows only as a console line with no URL, since it
is not one of the page's own. The page has no icon yet, so its
`<link rel="icon" href="data:,">` stops the request: before it, every deploy
logged one 404. `chrome-headless-shell` makes no such request, so check with
full Chrome (`--chrome <Google Chrome for Testing>`).

Put the threaded spike (`scripts/web-build-bench.sh mt-simd`, or CI's
`fate-threads-spike` artefact) in `site/threads/` for the `threads` case. That
case checks the wasm-bindgen-rayon pool starts. `--encoding br` compresses with
brotli instead of gzip, as a host that can set headers would.

### Caching

`scripts/web-play-package.sh` names the big files by their content (the first
16 hex digits of the SHA-256, or the volume's xxh3) and puts them in
`/play/h/`. `tools/deploy/web/_headers` lets browsers keep that folder for a
year, so a returning player downloads only what a release changed.

```mermaid
flowchart LR
  P["/play/<br/>index.html, coi.js, coi-sw.js<br/><b>no-cache</b>"] --> J["h/fate_client_web.&lt;hash&gt;.js"]
  J --> W["h/fate_client_web_bg.&lt;hash&gt;.wasm"]
  P -.->|"online play only"| L["h/fate_lobby_web.&lt;hash&gt;.js and its wasm"]
  P -->|data-pak| I["h/fate.&lt;hash&gt;.pak (index)"]
  I --> V["h/fate-vol.&lt;hash&gt;.pak"]
  F["fate.pak (same index)<br/><b>no-cache</b>"] -.->|"only if a deploy removed a volume"| V
```

| Files | `Cache-Control` on Cloudflare |
| --- | --- |
| `/play/h/*` | `public, max-age=31536000, immutable` |
| the rest of `/play/` | `no-cache`: asks each time, 304 when unchanged |

GitHub Pages sends `max-age=600` on everything. A local `dist/web` keeps the
plain names; only the packaged build is hashed.

A page left open during a deploy may ask for a volume that is gone. It then
takes the plain `fate.pak`, looks the entry up again and fetches it past the
browser's cache, because Cloudflare marks a 404 in `/play/h/` immutable too.
`web-coi.mjs --headers` checks the header of every file the page loads.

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
