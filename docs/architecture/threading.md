# Threading

!!! abstract "Status: Phase 0 spike (FATE-18)"
    `fate_core::JobPool` runs jobs on rayon natively and on web workers in the
    optional threaded browser build. The main browser build stays
    single-threaded on stable; see [ADR 0003](../adr/0003-web-threads.md) for
    the decision and the numbers. `threads.html` is the demo page.

??? warning "Differences from Plane (FATE-18, spec 06a §9)"
    - The ADR is `docs/adr/0003-web-threads.md`, not `0002`: 0001 went to the
      technical conventions and 0002 to the physics engine, so the later ADRs
      move up by one (lead decision, see the [ADR index](../adr/index.md)).
    - The spike is a `threads` feature of `fate-client-web` plus a
      `render` default feature, rather than an example crate. The benchmark
      builds use `--no-default-features`, so the spike module is 33–66 KB
      gzip instead of the whole client.
    - The 64 benchmark chunks are generated and meshed in each job:
      synthetic SDF terrain plus naive surface nets, in `fate-world`.
    - The nightly toolchain was already installed and shared
      (`nightly-2026-08-21`, with `rust-src`); nothing was installed per
      worktree.

## Thread plan

```mermaid
flowchart LR
  subgraph main["main thread"]
    input["input"] --> frame["frame loop<br/>App::run_frame"] --> submit["render submit"]
  end
  subgraph pool["JobPool: min(hardwareConcurrency − 1, 6) workers"]
    gen["terrain gen"]
    mesh["meshing"]
    decode["packet decode"]
    phys["physics jobs (later)"]
  end
  frame -- "spawn render jobs" --> pool
  pool -- "poll completed work" --> frame
  audio["AudioWorklet<br/>audio mixing"]
```

On the web, the main thread may not block on atomics. Work that waits on the
pool runs in a worker, and the main thread polls `JobHandle::try_take`.

The threaded game starts render mesh jobs at scene load and polls for
completed meshes each frame. Uploads use the frame's streaming budget.
Collider, residency and navmesh jobs whose results are needed on a specific
simulation tick use `JobPool::for_sync`, which runs them inline in the
browser and preserves the native pool path.

## JobPool

```rust
use fate_core::{JobPool, JobHandle};

let pool = JobPool::global();
let mut h: JobHandle<MeshData> = pool.spawn(move || surface_nets(&samples));
// … later, without blocking:
if let Some(mesh) = h.try_take() { /* upload */ }

// Data-parallel on native or in a web worker, results in input order:
let meshes = pool.map(chunks, |c| surface_nets(&ChunkSamples::sample(c, &field)));
```

| Build | `JobPool` runs on | `threads()` |
| --- | --- | --- |
| Native | rayon's global pool | rayon's thread count |
| Web, threaded (`--features threads`, nightly, `+atomics`) | rayon on wasm-bindgen-rayon workers sharing the wasm memory | the `n` passed to `initThreadPool(n)` |
| Web, single-threaded (stable, default) | the calling thread, inline | 1 |

`fate_core::jobs::THREADED` says which kind of build this is. In the
single-threaded web build rayon's fallback mode may never run a spawned job,
so `spawn` runs it inline instead.

## Cross-origin isolation guard

```mermaid
flowchart TD
  page["page loads"] --> coi{"crossOriginIsolated?"}
  coi -->|yes| mt["load the threaded module in a worker<br/>initThreadPool(min(hc − 1, 6))"]
  coi -->|no| st["load the single-threaded module<br/>jobs run inline"]
  mt --> run["run jobs on the pool"]
  st --> run
```

Without COOP and COEP the browser hides `SharedArrayBuffer`, so the threaded
module cannot be instantiated. `scripts/devserve.py` sends the headers, and
`--no-isolation` turns them off to test the fallback.

Build the full threaded game with `OUT=site/threaded scripts/web-build.sh --threads`.
The Quarry smoke case starts the game, checks the Rayon pool size and waits
for 120 rendered frames.

```sh
node scripts/web-coi.mjs --root site --cases quarry --headers
```

### Networked Quarry Rush

One paired Chromium WebGPU capture per build at 1920×1080, Medium, on an
Apple M1 Pro. Both clients joined the same local activity setup over
WebSocket with 11 bot slots and one browser slot. The capture builds used
`wasm-release` without `wasm-opt`, on the network client stack with this
patch applied. The final 480 frames were sampled during the running match.

| Build and window | CPU p50 | CPU p99 | Worst CPU frame |
| --- | ---: | ---: | ---: |
| Single-threaded, all 1,680 frames | 3.0 ms | 11.6 ms | 274.2 ms |
| Six Rayon workers, all 1,680 frames | 3.1 ms | 11.3 ms | 230.1 ms |
| Single-threaded, final 480 frames | 2.9 ms | 3.3 ms | 3.3 ms |
| Six Rayon workers, final 480 frames | 3.1 ms | 3.8 ms | 4.0 ms |

Neither build had frame intervals of 25 ms or longer in the final window.
The full capture includes startup stalls, and this pair does not establish
a steady-state speedup from threading.

=== "Isolated, Chromium 156"

    ![threads.html in Chromium](../assets/img/threads/threads-chromium-o3.jpg)

=== "Isolated, Safari 26"

    ![threads.html in Safari 26](../assets/img/threads/threads-safari-o3.jpg)

=== "Not isolated (fallback)"

    ![threads.html without COOP/COEP](../assets/img/threads/threads-not-isolated.jpg)

    `devserve.py --no-isolation`: only the single-threaded builds run.

## Results

Medians of 5 runs on an M1 Pro, 6 workers. Each run generates and meshes the
64 chunks (128 m × 32 m × 64 m of terrain, 199,134 triangles).

```vegalite
{"width": "container", "height": 240,
 "title": "Meshing 64 chunks: one thread against the pool (opt-level 3, SIMD on)",
 "data": {"values": [
   {"where": "Chromium 156", "mode": "1 thread", "ms": 238.1},
   {"where": "Chromium 156", "mode": "pool ×6", "ms": 41.3},
   {"where": "Safari 26", "mode": "1 thread", "ms": 239.7},
   {"where": "Safari 26", "mode": "pool ×6", "ms": 43.2},
   {"where": "native aarch64", "mode": "1 thread", "ms": 169.4},
   {"where": "native aarch64", "mode": "pool ×6", "ms": 29.3}
 ]},
 "mark": {"type": "bar", "tooltip": true},
 "encoding": {
   "y": {"field": "where", "type": "nominal", "title": null},
   "yOffset": {"field": "mode"},
   "x": {"field": "ms", "type": "quantitative", "title": "ms (lower is better)"},
   "color": {"field": "mode", "type": "nominal", "title": null}
 }}
```

```vegalite
{"width": "container", "height": 200,
 "title": "SIMD kernel, one thread, Chromium 156: SIMD128 needs opt-level 3",
 "data": {"values": [
   {"opt": "opt-level \"s\"", "simd": "SIMD128 off", "ms": 17.97},
   {"opt": "opt-level \"s\"", "simd": "SIMD128 on", "ms": 17.98},
   {"opt": "opt-level 3", "simd": "SIMD128 off", "ms": 18.30},
   {"opt": "opt-level 3", "simd": "SIMD128 on", "ms": 9.72}
 ]},
 "mark": {"type": "bar", "tooltip": true},
 "encoding": {
   "y": {"field": "opt", "type": "nominal", "title": null},
   "yOffset": {"field": "simd"},
   "x": {"field": "ms", "type": "quantitative", "title": "ms (lower is better)"},
   "color": {"field": "simd", "type": "nominal", "title": null}
 }}
```

| | Chromium 156 | Safari 26 | Native aarch64 |
| --- | --- | --- | --- |
| Meshing speed-up, 6 workers (target ≥ 3×) | **5.8×** | **5.6×** | 5.8× |
| SIMD kernel speed-up, opt-level 3 | 1.9× | 1.6× | — |
| SIMD kernel speed-up, opt-level "s" | 1.00× | — | — |
| Threaded build's single-thread cost against stable | +0.8% | +1.5% | — |

Speed-up is the time on one thread divided by the time on the pool.

The pool scales to 5.8× on 6 workers because chunks are independent and each
job is about 4 ms, so scheduling overhead is small. SIMD128 matters only when
LLVM vectorises, and `opt-level = "s"` turns the loop vectoriser off. glam's
own SIMD is off workspace-wide, because rapier's `enhanced-determinism`
enables glam's `scalar-math`.

Raw results: `window.fateBench` from each page run is kept under
`docs/assets/data/threads/`: `chromium-o3.json`, `chromium-os.json`,
`chromium-not-isolated.json` and `native-aarch64.json`. The Safari numbers
were read off the page (screenshot above).

## Running it

```sh
scripts/web-build-bench.sh           # 4 variants at opt-level 3 → dist/web/bench/, threads.html
OPT=s scripts/web-build-bench.sh     # the same at opt-level "s" → dist/web/o-s/
scripts/devserve.py                  # open http://127.0.0.1:8080/threads.html
cargo run --release -p fate-world --example threads_bench   # native numbers
```

| Variant | Toolchain | Flags | gzip (opt 3) |
| --- | --- | --- | --- |
| `st-nosimd` | stable 1.100.1 | `-simd128` | 33 KB |
| `st-simd` | stable 1.100.1 | `+simd128` (what the main build ships) | 33 KB |
| `mt-nosimd` | `nightly-2026-08-21`, `-Z build-std` | `+atomics,+bulk-memory,+mutable-globals,-simd128`, shared memory | 66 KB |
| `mt-simd` | `nightly-2026-08-21`, `-Z build-std` | `+atomics,+bulk-memory,+mutable-globals,+simd128`, shared memory | 66 KB |

The shared-memory link flags (`--shared-memory --import-memory
--max-memory=1GiB` and the `__tls_*` exports) are passed explicitly, because
rustc does not add them for `wasm32-unknown-unknown`.
