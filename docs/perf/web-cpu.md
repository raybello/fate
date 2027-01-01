# Web main-thread CPU frame time

Target: **under 8.0 ms main-thread CPU at p95** at 1920 × 1080 (WebGPU, Medium preset) in both
`world.sandbox` and `activity.scrapyard_brawl` (12 vehicles), leaving headroom inside the 16.7 ms
(60 fps) frame budget for landmarks, weather, loot, Hollow patrols and 12-player matches, with
desktop unchanged or faster.

## Before and after

Measured in headless Chromium (Apple Metal WebGPU, 1920 × 1080, Medium preset, 900–1,200 steady
frames per scene):

| Scene | Metric | Before (ms) | After (ms) | Change | Budget (ms) |
| --- | --- | ---: | ---: | ---: | ---: |
| `world.sandbox` | CPU p50 | 11.6 | **6.2** | −46.6% | — |
| `world.sandbox` | **CPU p95** | **14.8** | **7.5** | **−49.3%** | **8.0** |
| `world.sandbox` | CPU p99 | 20.7 | **11.2** | −45.9% | — |
| `world.sandbox` | CPU max | 54.4 | **13.9** | −74.4% | — |
| `world.sandbox` | Frames > 16.7 ms | 12 | **0** | −100% | — |
| `activity.scrapyard_brawl` (12 vehicles) | CPU p50 | 5.6 | **4.7** | −16.1% | — |
| `activity.scrapyard_brawl` (12 vehicles) | **CPU p95** | **8.8** | **6.1** | **−30.7%** | **8.0** |
| `activity.scrapyard_brawl` (12 vehicles) | CPU p99 | 12.4 | **6.9** | −44.4% | — |
| `activity.scrapyard_brawl` (12 vehicles) | CPU max | 23.4 | **10.1** | −56.8% | — |
| `activity.scrapyard_brawl` (12 vehicles) | Frames > 16.7 ms | 1 | **0** | −100% | — |

## Main-thread phase breakdown

Baseline (`FEATURES=perf` spans + 5 s Chrome DevTools trace) vs. after (`data-cpu-phases` + 5 s
Chrome DevTools trace):

### `world.sandbox`

| Subsystem | Before (ms/frame) | After (ms/frame) | Notes |
| --- | ---: | ---: | --- |
| Terrain streaming (`residency build` + `wanted`) | 3.44 (p95 4.62) | ~1.20 | Tighter web slice (`1.0 ms`); offloaded to workers on `--threads` via `async_far` |
| Terrain meshing & foliage/grass gather (`client terrain`) | 1.82 (p95 3.39) | ~1.10 | `WEB_MESH_BUDGET_MS` 3.5 → 1.0 ms; reusable cell sort buffer; squared-distance grass cull |
| Simulation & physics (`physics rapier step` + ECS) | 1.71 | ~1.60 | Unchanged simulation & golden hashes |
| Draw-list & props/VFX (`client draw_list` + `props_vfx`) | 1.69 | ~1.12 | `showcase::pump` web slice 2.5 → 1.0 ms |
| Render submission (`Renderer::end_frame`) | ~1.93 | **1.09** | Single per-frame staging buffer (`queue.write_buffer` 10+ → 1), reusable scratch Vecs, skip redundant shadow sort, direct `mul_point3` culling |
| UI & HUD (`GameUi::end` + egui) | ~0.95 | **0.25** | HUD dirty fingerprint skips egui layout/tessellation and UI buffer uploads when unchanged (`Frame::ui_reuse`) |
| JS glue & DOM (`web.rs`) | ~0.22 | **0.05** | Cached `Performance` & `__fateFrameMs` handles, tuple `frame_log` (zero String allocs), throttled DOM attributes |
| V8 GC (5 s trace total) | 60.3 ms (231 GCs) | **16.8 ms** (−72%) | Reduced JS/wasm boundary allocations |

### `activity.scrapyard_brawl` (12 vehicles)

| Subsystem | Before (ms/frame) | After (ms/frame) | Notes |
| --- | ---: | ---: | --- |
| Simulation & physics (`FixedMain`, 12 vehicles) | 4.74 (physics 3.45) | ~3.45 | Unchanged simulation & golden hashes |
| Draw-list, camera, meshes, cues | 0.43 | ~0.35 | Reusable buffers |
| Render submission (`Renderer::end_frame`) | ~0.75 | **0.67** | Single staging upload + reusable scratch Vecs |
| UI & HUD (`GameUi::end` + egui) | ~0.55 | **0.26** | HUD dirty fingerprint + `Frame::ui_reuse` |
| JS glue & DOM (`web.rs`) | ~0.18 | **0.06** | Cached JS handles, zero per-frame DOM polling |
| V8 GC (5 s trace total) | 26.4 ms (201 GCs) | **16.2 ms** (−39%) | Fewer per-frame JS/wasm temporary views |

## Visual verification

| `world.sandbox` (1080p WebGPU) | `activity.scrapyard_brawl` (12 vehicles, 1080p WebGPU) |
| --- | --- |
| ![world.sandbox](../assets/img/web-cpu/sandbox.png) | ![activity.scrapyard_brawl](../assets/img/web-cpu/brawl.png) |

## Parameters and budgets

| Parameter | Where | Value | Purpose |
| --- | --- | --- | --- |
| `client_budget_ms.web` | `data/residency.ron` | `1.0 ms` | Per-frame far terrain generation budget on single-threaded web |
| `ResidencyConfig::async_far` | `crates/world/src/residency.rs` | `true` on `wasm32 +atomics` | Non-blocking background far-chunk generation on `JobPool::global()` |
| `WEB_FRAME_STREAM_DEADLINE_MS` | `crates/client-web/src/demo_budget.rs` | `3.5 ms` | Shared wall-clock deadline for web streaming work |
| `WEB_MESH_BUDGET_MS` | `crates/client-web/src/demo_budget.rs` | `1.0 ms` | Per-frame terrain meshing/upload slice on web |
| `web.sandbox_cpu_p95_ms` | `perf-budgets.toml` | `8.0 ms` | Enforced p95 web CPU budget for `world.sandbox` |
| `web.brawl_cpu_p95_ms` | `perf-budgets.toml` | `8.0 ms` | Enforced p95 web CPU budget for `activity.scrapyard_brawl` |

Run locally against a built `dist/web`:

```sh
scripts/ci/web-cpu-budget.sh dist/web
```
