# Fast-drive open-world frame-spike hunt & cold-load timing

Scripted 30-second (1,800-frame) full-throttle drive across `world.fast_drive` at noon
(`time=12`, throttle `127`, gentle weave every 360 ticks) on both desktop (Apple M1 Pro, Metal,
1920 × 1080, Medium preset) and web (headless Chromium WebGPU, 1920 × 1080, Medium preset), plus
cold-cache web first load to first frame.

## Before and after

| Platform | Metric | Before | After | Change |
| --- | --- | ---: | ---: | ---: |
| Desktop (`world.fast_drive`, 1,770 steady frames) | CPU p50 | 9.26 ms | **7.36 ms** | −20.5% |
| Desktop | CPU p95 | 23.82 ms | **13.11 ms** | −45.0% |
| Desktop | **CPU p99** | **39.91 ms** | **17.52 ms** | **−56.1%** |
| Desktop | **CPU max (steady)** | **115.46 ms** | **26.93 ms** | **−76.7%** |
| Desktop | GPU max (steady) | 24.85 ms | **15.55 ms** | −37.4% |
| Desktop | Steady frames > 16.7 ms | 320 | **28** | **−91.3%** |
| Web (`world.fast_drive`, 1,770 steady frames, shipping) | CPU p50 | 6.10 ms | **6.20 ms** | +1.6% |
| Web | CPU p95 | 7.70 ms | **8.70 ms** | — |
| Web | **CPU p99** | **17.90 ms** | **11.93 ms** | **−33.4%** |
| Web | **CPU max (steady)** | **21.20 ms** | **16.80 ms** | **−20.8%** |
| Web | Interval p99 | 200.0 ms | **16.70 ms** | 0 missed vsyncs |
| Web | Steady frames > 16.7 ms | 29 | **1** (16.78 ms) | **−96.6%** |

## Web cold-cache first load to first frame

Measured in a fresh Chromium context with HTTP cache disabled (`Network.setCacheDisabled(true)`):

| Entry | Wall time | `data-first-frame-ms` | Phase breakdown (ms since navigation) | Target |
| --- | ---: | ---: | --- | ---: |
| `world.sandbox` (direct) | 1,184 ms | **1,152 ms** | `wasm=385`, `renderer=423`, `ui=461`, `models=499`, `scene=1089` | < 8,000 ms |
| Playtest title (`?playtest=1`) | 284 ms | **275 ms** | Menu paints while scene loads behind it | < 8,000 ms |

## Spike causes found and fixed

1. **Synchronous far-chunk builds on desktop (`residency build`, 15–38 ms × ~260 frames)** —
   `demo_load.rs` set `far_budget` on native interactive clients while leaving `async_far = false`,
   so `Residency::update` ran `JobPool::for_sync().scope_map(10, ...)` synchronously on the main
   thread. Enabled `async_far = true` on interactive native clients (headless/golden runs keep
   `far_budget = None`, `async_far = false`).
2. **Unbudgeted mesh input gathering (`terrain mesh pump`, 7–14 ms × ~30 frames)** —
   `MeshQueue::pump` gathered up to `max_in_flight` (20) chunk + 27-neighbour inputs in one frame on
   the main thread. Added `MeshQueue::pump_budgeted` (`1.5 ms` per-frame budget for non-edit jobs;
   edit-dirty remeshes stay immediate).
3. **Unbudgeted non-edit terrain remesh uploads (`terrain mesh upload`, 459 ms on Frame 1)** —
   `ChunkMeshes::update` bypassed `NATIVE_UPLOAD_BUDGET_MS` for every already-shown chunk, including
   LOD/neighbour transitions. Added `MeshQueue::poll_dirty_tagged` so only edit-dirty (`dirty ==
   true`) remeshes bypass the `2.0 ms` per-frame upload budget.
4. **Unbudgeted GLB & foliage uploads on desktop (`render upload glb` 156 ms, `foliage gather` 126 ms on Frame 1)** —
   `UploadedModel::load` now uses `upload_glb_budgeted` on native (`2.0 ms`/frame, `1.0 ms` on web)
   when `!WAIT_FOR_MODELS`, and `FoliageView::frame` caps interactive runs to 1 newly uploaded
   species and 1 scattered foliage cell per frame.
5. **Triple `LayerSlice` budget & pre-sync chunk bursts on web (`residency wanted` 2–5 ms + `residency build` 6–10 ms)** —
   `wanted_set_cached`, `draw_columns`, and `fill_pending_layers` now share one `t0` deadline per
   update, and `far_picks` strongly prioritizes LOD 0 chunks within `sync_m + 64 m` so fast driving
   preloads them before they cross the synchronous collision ring.
