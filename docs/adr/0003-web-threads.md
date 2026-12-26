# 0003: Web threads and SIMD

- **Status:** Accepted (merged with FATE-18)
- **Date:** 2026-12-26
- **Deciders:** Tiny (lead), on behalf of the owner
- **Plane:** FATE-18; spec [Phase 0 §9](../specs/phase0.md)

## Context

The thread plan (spec 06a §9) puts input, the frame loop and render submit on
the browser's main thread. A pool of `navigator.hardwareConcurrency − 1`
workers, capped at 6, runs terrain generation, meshing, packet decode and
later physics jobs. In the browser that needs:

- WebAssembly threads: a shared `WebAssembly.Memory` backed by a
  `SharedArrayBuffer`, which browsers only allow on cross-origin-isolated
  pages (COOP `same-origin` plus COEP `require-corp`, sent by
  `scripts/devserve.py`).
- A Rust build with `+atomics,+bulk-memory`, and a std built with those
  features.
- A worker pool that rayon can use: wasm-bindgen-rayon.

SIMD128 is on for wasm in `.cargo/config.toml` (spec 06a §9). The question is
how we build the threaded variant (stable or nightly), whether it pays off,
and what SIMD buys. The budget is a speed-up of at least 3× with 6 workers
on the meshing benchmark.

The spike (FATE-18) measured this with `threads.html`. It generates and
meshes the 64 synthetic SDF chunks with surface nets, on one thread and on
the pool, and runs a SIMD kernel, in four builds of the same code: stable or
nightly-threaded, each with SIMD128 on or off. See
[Threading](../architecture/threading.md).

## What we found

1. **Stable cannot build it.**
   - With `-C target-feature=+atomics` on stable 1.100.1,
     `cfg(target_feature = "atomics")` stays false: the feature is
     nightly-only in `cfg`. wasm-bindgen-rayon then refuses to compile.
   - The prebuilt std for `wasm32-unknown-unknown` is built without atomics,
     and rebuilding it needs `-Z build-std`, which is nightly-only.
   - The threaded build therefore needs nightly. The pinned
     `nightly-2026-08-21` works with `-Z build-std=panic_abort,std`.
   - rustc does not add the shared-memory linker flags for
     `wasm32-unknown-unknown`. Without `--shared-memory --import-memory` and
     the TLS exports, the memory cannot be posted to workers
     (`DataCloneError: #<Memory> could not be cloned`).
     `scripts/web-build-bench.sh` passes them.
2. **Threads pay off.** With 6 workers the meshing benchmark runs 5.8×
   faster in Chromium 156 and 5.6× faster in Safari 26, against a 3× target.
   Native rayon gets 5.8× on the same code. The threaded build's
   single-thread speed is within 2% of the stable build.
3. **SIMD128 only helps at `opt-level = 3`.** The shipping `wasm-release`
   profile uses `opt-level = "s"`, which turns off LLVM's loop vectoriser.
   There, SIMD128 on and off are within 0.3% on both benchmarks. At
   `opt-level = 3`:
   - the SIMD kernel runs 1.9× faster in Chromium and 1.55× in Safari;
   - meshing runs 2–6% faster;
   - `opt-level = 3` alone makes meshing 14% faster than `"s"`.
4. **glam's SIMD is off workspace-wide.** parry3d's `enhanced-determinism`
   (on through rapier) turns on glam's `scalar-math` feature, so `Vec4` and
   `Mat4` are scalar on every target. That is deliberate for determinism, and
   it means SIMD gains come only from auto-vectorised loops over plain
   arrays.
5. **Size.** At `opt-level = 3` the full client wasm is 6.48 MB raw and
   2.10 MB gzip. At `"s"` it is 7.17 MB raw and 1.97 MB gzip. Both are far
   under the 8 MB and 20 MB budgets. The threaded benchmark module is 66 KB
   gzip, against 33 KB for the single-threaded one.

## Options

| Option | For | Against |
| --- | --- | --- |
| A. Main build single-threaded on pinned stable, plus an optional threaded build on a pinned nightly | The game builds, tests and ships on stable everywhere. Threads are an add-on that CI keeps building. Falls back cleanly when a page is not isolated. | Two wasm builds. The threaded one depends on a nightly pin that must be bumped deliberately. |
| B. Everything on a pinned nightly | One toolchain, threads everywhere | Nightly for clippy, tests and native builds too, and every bump risks the whole workspace. Pages that cannot be isolated (some embeds and hosts) still need a single-threaded build, so B does not remove the second build. |
| C. No threads in the browser | Simplest | Gives up the 5.6–5.8× on meshing that the open world's chunk streaming needs |

## Decision

**Option A.**

- The main web build stays single-threaded, on the pinned stable toolchain
  from `rust-toolchain.toml`.
- An optional threaded build (`fate-client-web --features threads`,
  `+atomics,+bulk-memory,+mutable-globals,+simd128`, `-Z build-std`) uses the
  pinned `nightly-2026-08-21`. The page loads it only when
  `crossOriginIsolated === true`; otherwise it loads the single-threaded build.
- Game code reaches threads only through `fate_core::JobPool`. Natively that
  is rayon. In the threaded web build it is rayon on wasm-bindgen-rayon's
  workers. In the single-threaded web build jobs run inline.
- SIMD128 stays on. Moving the browser profile to `opt-level = 3` (about
  +0.13 MB gzip) is the follow-up to get its benefit.

## Consequences

- **CI:** a new `wasm-threads` job installs the pinned nightly with `rust-src`
  and builds the spike's four variants at `opt-level = 3` (the threaded ones
  with `-Z build-std`). It uploads them as the `fate-threads-spike` artefact,
  so the threaded build cannot rot. It is not a required check: a broken
  nightly must not block the stable game. The required jobs are unchanged and
  stay on stable.
- **Toolchain:** the nightly pin lives in `scripts/web-build-bench.sh` and in
  the CI job. Bump it in its own PR, like the stable pin.
- **Main thread:** a browser's main thread may not block on atomics.
  `JobHandle::join` and `JobPool::map` are for workers. The spike runs its
  benchmark from a dedicated worker, which then starts the pool.
- **Pool start-up:** in the threaded build, call `initThreadPool(n)` before
  anything asks rayon for its thread count (that creates the global pool).
  `n = min(hardwareConcurrency − 1, 6)`.
- **Determinism:** jobs run outside the fixed-step sim; `JobPool::map` keeps
  input order. Physics stays on one thread (moving it is out of scope for
  Phase 0).
- **Follow-ups:**
  - Switch `wasm-release` to `opt-level = 3`, or add a SIMD-heavy profile,
    once terrain meshing (FATE-27) is the hot path.
  - Ship the threaded client build when chunk streaming (FATE-26–29) needs
    it. The spike module proves the toolchain and the pool, not the full
    client with wgpu.

## Evidence

Medians of 5 runs on an M1 Pro (10 cores, of which 6 workers are used),
2026-12-26. Each run generates and meshes 64 chunks: 199,134 triangles.

| Build (opt-level 3) | Chromium 156: 1 thread | Chromium: pool ×6 | Safari 26: 1 thread | Safari: pool ×6 |
| --- | --- | --- | --- | --- |
| st-nosimd | 242.3 ms | — | 250.6 ms | — |
| st-simd | 236.2 ms | — | 236.1 ms | — |
| mt-nosimd | 241.6 ms | 41.9 ms (5.8×) | 246.1 ms | 43.6 ms (5.6×) |
| mt-simd | 238.1 ms | 41.3 ms (5.8×) | 239.7 ms | 43.2 ms (5.6×) |
| native aarch64 (rayon) | 169.3 ms | 29.4 ms (5.8×) | | |

```vegalite
{"width": "container", "height": 220,
 "title": "Meshing 64 chunks, opt-level 3 (lower is better)",
 "data": {"values": [
   {"build": "st-simd", "browser": "Chromium 156", "mode": "1 thread", "ms": 236.2},
   {"build": "mt-simd", "browser": "Chromium 156", "mode": "1 thread", "ms": 238.1},
   {"build": "mt-simd", "browser": "Chromium 156", "mode": "pool ×6", "ms": 41.3},
   {"build": "st-simd", "browser": "Safari 26", "mode": "1 thread", "ms": 236.1},
   {"build": "mt-simd", "browser": "Safari 26", "mode": "1 thread", "ms": 239.7},
   {"build": "mt-simd", "browser": "Safari 26", "mode": "pool ×6", "ms": 43.2},
   {"build": "native", "browser": "native aarch64", "mode": "1 thread", "ms": 169.3},
   {"build": "native", "browser": "native aarch64", "mode": "pool ×6", "ms": 29.4}
 ]},
 "mark": {"type": "bar", "tooltip": true},
 "encoding": {
   "y": {"field": "browser", "type": "nominal", "title": null},
   "yOffset": {"field": "mode"},
   "x": {"field": "ms", "type": "quantitative", "title": "ms"},
   "color": {"field": "mode", "type": "nominal", "title": "Mode"}
 }}
```

The SIMD kernel (an affine transform and a reduction over 16,384 points,
400 passes), single thread:

| Browser | opt "s", SIMD off | opt "s", SIMD on | opt 3, SIMD off | opt 3, SIMD on |
| --- | --- | --- | --- | --- |
| Chromium 156 | 17.97 ms | 17.98 ms | 18.30 ms | 9.72 ms (1.9×) |
| Safari 26 | — | — | 24.5 ms | 15.5 ms (1.6×) |

At `opt-level = "s"` the meshing benchmark takes 280 ms on one thread and
48.5 ms on the pool (5.8×) in Chromium, with SIMD on or off.

The raw results (`window.fateBench`) and the page screenshots are in
[Threading](../architecture/threading.md).
