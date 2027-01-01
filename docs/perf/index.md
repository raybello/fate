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
| 5 | The open world at noon (FATE-128): far shadow cascade at half size and cached, small casters near only, cheaper terrain shading, front-to-back order, far trees as impostor cards, cutouts fixed. Sandbox noon 15.4 → 13.2 ms GPU p99 on the M1. 5d: the Brawl yard's own triangle budgets and finer LOD chains (Brawl 12.15 → 11.90 ms p99); terrain shadow lookups measured, not the cost | [Round 5](round-5.md) |
| Gate | The Phase 2 gate's final table, every scene natively and on the web, from main at 7539326: every scene ≤ 13.8 ms p99 | [Phase 2 gate results](#phase-2-gate-results) |
| Web CPU | Web main-thread CPU cut under 8.0 ms p95 (`world.sandbox` 14.8 → 7.5 ms, `activity.scrapyard_brawl` 8.8 → 6.1 ms): async far residency, single staging GPU upload, dirty-checked HUD, cached JS glue | [Web main-thread CPU](web-cpu.md) |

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

`--no-model-lods` (native) and `--query lods=off` (web) draw every model in full, to compare with
the [LODs](../specs/mesh-optimisation.md#lod-chains).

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
scripts/web-build.sh
python3 scripts/devserve.py --port 8093 &
npm i --prefix /tmp/webperf playwright-core
node scripts/perf-web.mjs /tmp/perf-web --url http://127.0.0.1:8093/
python3 scripts/perf-report.py /tmp/perf-web web.md
```

The page's cost is its main-thread time per frame. The interval column shows what the browser
achieved, and a frame whose interval is over 25 ms missed a vsync.

`--startup` measures the start instead: the title menu, the scene loading behind it, Enter, and the
first seconds of driving ([results](web-startup.md)). It needs a `FEATURES=perf` build for
`--measures`, which names what ran in each slow frame and checks that the game really started:

```sh
FEATURES=perf scripts/web-build.sh
node scripts/perf-web.mjs /tmp/perf-start --startup --runs 3 --measures --url http://127.0.0.1:8093/
```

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
| storm | `test.abilities.storm_host`: Conduit's Storm Host striking four Skitters | 10 s |
| ford | `world.ford`: the river and its ford, water across much of the view (FATE-137) | 30 s |
| sandbox | `world.sandbox`: the open world from its start, at noon (FATE-128) | 30 s |
| night | `world.sandbox` at midnight, its clock stopped: lamps and night glow, no sun shadows (FATE-127) | 30 s |
| brawl | `test.brawl.bots12`: Scrapyard Brawl, 12 bots in the yard (FATE-127) | 30 s |

## Phase 2 gate results

The FATE-53 gate's final table (FATE-131): every reference scene natively and on the web, from
`main` at **7539326** (#202), after the first fully green main CI run
([52519348816](https://github.com/raybello/fate/actions/runs/52519348816)). One build of each from
that commit: `fate-client-native --features perf` (release) and the shipping web bundle
(`scripts/web-build.sh`, wasm-release, 6.68 MB gzip).

!!! success "Every scene is at or under 16.7 ms p99, natively and on the web"
    The worst p99 is the web's `camp` at 13.75 ms, 82 % of the frame. The web's `m2` still has
    **2 frames over 33 ms** (1, 2 and 2 in the three runs) out of 19,710; see the notes. Nothing was
    changed for this table.

Each cell is the median of three runs; the brackets give each run's value. The runs alternated
native and web scene by scene, and the order flipped every run (run 1 native first, run 2 web
first, run 3 native first). The first 30 frames of each scene are load and are not counted.

| Scene | Native p50 | Native p99 (runs) | Native > 16.7 / > 33 | Web p50 | Web p99 (runs) | Web > 16.7 / > 33 | Web missed vsyncs (runs) |
| --- | --- | --- | --- | --- | --- | --- | --- |
| m1 | 3.55 | 11.09 (10.79, 11.09, 11.15) | 4 / 0 | 2.80 | 11.40 (11.4, 11.4, 11.2) | 4 / 0 | 3 (3, 3, 7) |
| m2 | 3.91 | 6.82 (6.72, 7.04, 6.82) | 2 / 0 | 2.70 | 10.69 (10.69, 10.6, 10.7) | 5 / 2 | 3 (3, 3, 2) |
| camp | 4.95 | 6.39 (8.16, 6.39, 5.83) | 0 / 0 | 3.00 | 13.75 (13.75, 14.09, 13.66) | 2 / 0 | 0 (0, 0, 0) |
| fleet | 7.87 | 10.81 (12.1, 10.81, 10.51) | 0 / 0 | 8.20 | 10.90 (11.19, 10.9, 10.89) | 6 / 0 | 0 (0, 0, 0) |
| drones | 1.18 | 3.44 (3.5, 3.44, 3.31) | 0 / 0 | 2.30 | 7.90 (9.09, 7.9, 4.8) | 0 / 0 | 1 (1, 2, 0) |
| dig | 2.69 | 4.09 (3.85, 4.09, 4.17) | 0 / 0 | 2.40 | 8.30 (7.89, 9.13, 8.3) | 1 / 0 | 1 (0, 1, 1) |
| craters | 2.69 | 3.55 (3.55, 3.59, 3.25) | 0 / 0 | native only |  |  |  |
| storm | 1.26 | 4.43 (4.51, 4.31, 4.43) | 0 / 0 | 2.20 | 5.73 (5.73, 5.2, 6.62) | 0 / 0 | 0 (0, 0, 0) |
| ford | 5.36 | 5.80 (5.86, 5.8, 5.45) | 0 / 0 | 2.10 | 5.40 (5.5, 5, 5.4) | 0 / 0 | 0 (0, 0, 0) |

- **Native** is Metal off screen on an Apple M1 Pro (MacBookPro18,1, macOS 26.6.2), one fixed tick
  per frame, preset medium at 1920 × 1080. A frame costs $\max(t_\text{CPU}, t_\text{GPU})$.
  There is no swap chain off screen, so native has **no missed-vsync column**: the frames over
  16.7 ms are the ones that would miss one.
- **Web** is the shipping single-thread WebGPU build in headless Chromium (Playwright's headless
  shell, Metal through ANGLE), 1920 × 1080. A frame costs its main-thread time; a missed vsync is an
  interval over 25 ms.
- **`craters` is native only**: the crater every 2 s is injected by the native capture. **`storm`**
  joins the web capture in this PR (`scripts/perf-web.mjs`, 10 s like the native 600 frames).
- **Over budget:** none. The web's `m2` is the only scene with frames over 33 ms (median 2); its
  p99 is 10.69 ms. They are reported to Tiny, not fixed here.

```vegalite
{"$schema":"https://vega.github.io/schema/vega-lite/v5.json","title":"p99 frame by scene and round (ms, log scale; dashed: 16.7 ms)","data":{"values":[{"platform":"native","round":"Round 0","scene":"m1","p99":67.5},{"platform":"native","round":"Round 0","scene":"m2","p99":12.5},{"platform":"native","round":"Round 0","scene":"camp","p99":11.6},{"platform":"native","round":"Round 0","scene":"fleet","p99":30.3},{"platform":"native","round":"Round 0","scene":"drones","p99":5.4},{"platform":"native","round":"Round 0","scene":"dig","p99":6.6},{"platform":"native","round":"Round 0","scene":"craters","p99":7.6},{"platform":"native","round":"Round 1","scene":"m1","p99":12.8},{"platform":"native","round":"Round 1","scene":"m2","p99":10.7},{"platform":"native","round":"Round 1","scene":"camp","p99":12.2},{"platform":"native","round":"Round 1","scene":"fleet","p99":32.4},{"platform":"native","round":"Round 1","scene":"drones","p99":6.4},{"platform":"native","round":"Round 1","scene":"dig","p99":12.3},{"platform":"native","round":"Round 1","scene":"craters","p99":8.1},{"platform":"native","round":"Round 2","scene":"fleet","p99":11.5},{"platform":"native","round":"Round 4","scene":"m1","p99":13.86},{"platform":"native","round":"Round 4","scene":"m2","p99":12.61},{"platform":"native","round":"Round 4","scene":"camp","p99":11.33},{"platform":"native","round":"Round 4","scene":"fleet","p99":8.87},{"platform":"native","round":"Round 4","scene":"drones","p99":5.86},{"platform":"native","round":"Round 4","scene":"dig","p99":9.31},{"platform":"native","round":"Round 4","scene":"craters","p99":9.69},{"platform":"web","round":"Round 0","scene":"m1","p99":86.2},{"platform":"web","round":"Round 0","scene":"m2","p99":35.9},{"platform":"web","round":"Round 0","scene":"camp","p99":26.5},{"platform":"web","round":"Round 0","scene":"fleet","p99":100.4},{"platform":"web","round":"Round 0","scene":"drones","p99":5.5},{"platform":"web","round":"Round 0","scene":"dig","p99":13.6},{"platform":"web","round":"Round 1","scene":"m1","p99":17.1},{"platform":"web","round":"Round 1","scene":"m2","p99":16.7},{"platform":"web","round":"Round 1","scene":"camp","p99":26.9},{"platform":"web","round":"Round 1","scene":"fleet","p99":96.6},{"platform":"web","round":"Round 1","scene":"drones","p99":5.2},{"platform":"web","round":"Round 1","scene":"dig","p99":13.3},{"platform":"web","round":"Round 2","scene":"fleet","p99":12.8},{"platform":"web","round":"Round 3","scene":"m1","p99":16.9},{"platform":"web","round":"Round 3","scene":"m2","p99":17.0},{"platform":"web","round":"Round 3","scene":"dig","p99":13.6},{"platform":"web","round":"Round 4","scene":"m1","p99":12.2},{"platform":"web","round":"Round 4","scene":"m2","p99":11.9},{"platform":"web","round":"Round 4","scene":"camp","p99":12.0},{"platform":"web","round":"Round 4","scene":"fleet","p99":10.5},{"platform":"web","round":"Round 4","scene":"drones","p99":3.5},{"platform":"web","round":"Round 4","scene":"dig","p99":11.93},{"platform":"native","round":"Gate","scene":"m1","p99":11.09},{"platform":"native","round":"Gate","scene":"m2","p99":6.82},{"platform":"native","round":"Gate","scene":"camp","p99":6.39},{"platform":"native","round":"Gate","scene":"fleet","p99":10.81},{"platform":"native","round":"Gate","scene":"drones","p99":3.44},{"platform":"native","round":"Gate","scene":"dig","p99":4.09},{"platform":"native","round":"Gate","scene":"craters","p99":3.55},{"platform":"native","round":"Gate","scene":"storm","p99":4.43},{"platform":"native","round":"Gate","scene":"ford","p99":5.8},{"platform":"web","round":"Gate","scene":"m1","p99":11.4},{"platform":"web","round":"Gate","scene":"m2","p99":10.69},{"platform":"web","round":"Gate","scene":"camp","p99":13.75},{"platform":"web","round":"Gate","scene":"fleet","p99":10.9},{"platform":"web","round":"Gate","scene":"drones","p99":7.9},{"platform":"web","round":"Gate","scene":"dig","p99":8.3},{"platform":"web","round":"Gate","scene":"storm","p99":5.73},{"platform":"web","round":"Gate","scene":"ford","p99":5.4}]},"facet":{"row":{"field":"platform","type":"nominal","title":null}},"spec":{"width":560,"height":200,"layer":[{"mark":"bar","encoding":{"x":{"field":"scene","type":"nominal","sort":["m1","m2","camp","fleet","drones","dig","craters","storm","ford"],"title":null},"xOffset":{"field":"round","type":"nominal","sort":["Round 0","Round 1","Round 2","Round 3","Round 4","Gate"]},"y":{"field":"p99","type":"quantitative","scale":{"type":"log","domain":[2,120]},"title":"p99 ms"},"color":{"field":"round","type":"nominal","sort":["Round 0","Round 1","Round 2","Round 3","Round 4","Gate"],"scale":{"range":["#c7c7c7","#a6bddb","#74a9cf","#3690c0","#0570b0","#2ca02c"]}},"tooltip":[{"field":"round"},{"field":"scene"},{"field":"p99"}]}},{"mark":{"type":"rule","strokeDash":[4,3],"color":"#d62728"},"encoding":{"y":{"datum":16.7}}}]},"resolve":{"scale":{"x":"independent"}}}
```

Round 2 measured only the fleet and round 3 only the web's missions and dig, so those rounds
have gaps. `storm` and `ford` were first captured for this table.

### Machine load during the capture

The self-hosted CI runner on this Mac (`macpro-1`) was **paused** for the whole capture window;
the owner's desktop apps stayed open. Before each scene the capture read the 1-minute load average
and, while it was over 5, waited a minute and read it again (at most 5 tries). The 1-minute load
was **2.14 to 4.92** at the start of every scene; no scene started over 5. The load at the start of
each scene, 11:25 to 12:24 on 29 December 2026:

| Run | m1 | m2 | camp | fleet | drones | dig | craters | storm | ford |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| native 1 | 4.16 (waited 2 min) | 3.28 | 3.81 | 3.53 | 3.91 | 4.61 | 2.80 | 2.44 | 3.45 |
| native 2 | 3.66 | 3.30 | 3.42 | 3.48 | 4.72 | 4.92 | 4.84 | 3.82 | 3.59 |
| native 3 | 3.57 | 2.77 | 3.04 | 2.49 | 4.67 (waited 3 min) | 4.11 (waited 1 min) | 3.37 | 3.74 | 3.42 |
| web 1 | 3.51 | 2.14 | 4.03 | 3.70 | 3.84 | 3.22 (waited 1 min) |  | 2.44 | 3.54 |
| web 2 | 4.60 (waited 1 min) | 2.89 | 3.44 | 3.20 | 4.03 | 4.66 |  | 3.76 (waited 2 min) | 3.82 |
| web 3 | 4.07 | 3.97 | 2.58 | 2.27 | 4.86 | 4.02 |  | 3.68 | 3.56 |
