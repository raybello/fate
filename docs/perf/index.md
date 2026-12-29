# Performance

FATE-131: the game runs at **60 fps or better on every platform**. On the reference scenes, the
99th-percentile frame is at most 16.7 ms and no steady frame is over 33 ms. The platforms are the
hosted web build (WebGPU, and the single-thread build) and native macOS, Windows and Linux. A CI
perf budget guards it, and the golden replays stay unchanged.

The work goes in rounds, each profiled before and after:

| Round | What | Report |
| --- | --- | --- |
| 0 | The baseline: every spike source and its cost | [Round 0](round-0.md) |
| 1 | The sim's chunk loads, model decoding on jobs and budgeted uploads, pipeline prewarm on jobs, `JobPool::scope_map` | [Round 1](round-1.md) |
| 2a | `bench.fleet30`'s CI run over its full 1,800 ticks (the contact phase the 600-tick run missed) | [Round 2](round-2.md) |
| 2b | Vendored rapier3d with per-group substeps in multibody scenes: an impact boost costs only the boosted vehicle; the fleet budget is 16.7 ms | [Round 2](round-2.md) |
| 3a | glb preparation stepped and sliced on the single-threaded web build; exact sRGB tables for 3 to 4 times faster mips | [Round 3](round-3.md) |
| 3d | Digging's on-screen remeshes: row-masked surface nets and border-only skirts (a dig's remesh 1.76 → 0.24 ms), terrain textures by sRGB lookup | [Round 3](round-3.md#3d-diggings-on-screen-remeshes-item-4) |
| 4 | Neon pass: shared wall-clock frame streaming deadline, residency budget accounting, lazy dent subdivision, sliced GLB GPU upload — every web scene ≤ 12.2 ms p99 | [Round 4](round-4.md) |

## The profiler

The **native profiler** plays the reference scenes off screen, one fixed tick per frame. It writes
each frame's cost by phase and by ECS system:

```sh
cargo build --release -p fate-client-native --features perf
target/release/fate-client-native --perf-capture /tmp/perf          # all scenes
target/release/fate-client-native --perf-capture /tmp/perf --perf-scenes m1,camp
python3 scripts/perf-report.py /tmp/perf report.md --title "Round N"
python3 scripts/perf-report.py /tmp/perf report.md --before /tmp/perf-before   # compare
```

- **The `perf` feature** turns on bevy_ecs's per-system spans and fate-core's profiling spans
  (`fate_core::prof::span`). Without it, `prof::span` compiles to nothing, so shipping builds
  carry no spans. That matters on the web, where the tracing layer would turn each span into a
  `performance.measure` that the page keeps.
- **CPU cost** is everything on the main thread: the sim's systems, the client's frame phases
  (`client terrain`, `client draw_list`, ...) and the render encode. Spans on job threads are
  counted apart, as off the critical path.
- **GPU cost** comes from the renderer's timestamp queries, measured alone: the GPU is drained after
  each frame.
- **A frame's cost** is $\max(t_\text{CPU}, t_\text{GPU})$, because a presented frame overlaps the
  two. For example, a frame of 5.1 ms CPU and 8.4 ms GPU costs 8.4 ms, and is within budget.

The **web profiler** plays the same scenes in headless Chromium (Playwright's headless shell,
WebGPU on the machine's GPU, nothing on screen) and reads the page's frame log:

```sh
scripts/web-build.sh && scripts/copy-sim-models.sh target/wasm32-unknown-unknown/wasm-release dist/web \
  && scripts/copy-streamed-assets.sh dist/web
python3 scripts/devserve.py --port 8093 &
npm i --prefix /tmp/webperf playwright-core
node scripts/perf-web.mjs /tmp/perf-web --url http://127.0.0.1:8093/
python3 scripts/perf-report.py /tmp/perf-web web.md
```

The page's cost is its main-thread time per frame. The interval column shows what the browser
achieved, and a frame whose interval is over 25 ms missed a vsync.

The reference scenes:

| Name | Scenario | Length |
| --- | --- | --- |
| m1 | `test.m1.autoplay` | until Mission 1 completes |
| m2 | `test.m2.autoplay` | until Mission 2 completes |
| camp | `test.camp` | 30 s |
| fleet | `bench.fleet30` | 30 s |
| drones | `test.hollow.gunfight` | 30 s |
| dig | `test.dig.drive` | 30 s |
| craters | `test.dig.drive` with a 400 kJ crater 12 m ahead every 2 s (native) | 30 s |
| ford | `world.ford`: the river and its ford, water across much of the view (FATE-137) | 30 s |

## Phase 2 gate results

!!! info "Pending: after the last Phase 2 PRs merge"
    The FATE-53 gate's final table goes here: every reference scene (m1, m2, camp, fleet, drones,
    dig, craters, storm, ford) natively and on the web, from main once the last Phase 2 PRs have
    merged and a main CI run is fully green. Each scene is the median of three alternated runs on a
    quiet machine (the self-hosted CI runner on the same Mac paused), and reports p50, p99 against
    16.7 ms, frames over 16.7 ms and missed vsyncs, with a chart of p99 by scene and round. Until
    then, [Round 4](round-4.md) has the latest results.
