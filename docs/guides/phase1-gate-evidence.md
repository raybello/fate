# Phase 1 gate evidence

FATE-40, spec [Phase 1 §21](../specs/phase1.md#21-phase-1-gate-fate-40) and the
[roadmap](../roadmap.md): before the owner playtests, Tiny checks that the
slice runs end to end in the browser and on desktop, that the performance
budgets pass, that golden replays cover Mission 1, and that the docs are
current. The owner then plays Mission 1 and approves the slice as fun, or
lists changes.

Everything below was checked on **main at 877d69b** (27 December 2026), on an
M1 Pro, except where a CI run is linked. The golden change log is kept
separately by Tiny.

!!! summary "Result"
    **Every criterion that can be checked headlessly passes.** These need
    the owner:

    - the playtest ("is it fun");
    - a complete Mission 1 run by hand in the browser and on desktop.

    These are flagged:

    - §20 (single-player LOD tiers) is not implemented;
    - four playtest findings are still open;
    - no desktop pre-release has been published yet.

## Criteria

| # | Criterion | How it was checked | Result | Status |
| --- | --- | --- | --- | --- |
| 1 | **The slice runs end to end** (headless) | `fate-sim-run --scenario test.m1.autoplay` (12,000 ticks); `cargo test --release -p fate-game --test m1_autoplay` | Mission 1 runs start to finish: both cutscenes, scavenging, the field-toolkit craft and fit, 1.2 km through the ford with an origin shift, the forklift loading the crate, delivery and the unlocks. It completes at tick 11,764; the scenario ran in 113 s | **pass** |
| 2 | **The slice runs in the browser** | The hosted build [`/fate/play/?playtest=1`](https://raybello.github.io/fate/play/?playtest=1) (deployed from 11f5a5b); the [FATE-37 web playtest report](playtest-report-phase1.md) | The page loads and renders Mission 1, with the first frame 0.6–2.9 s after the wasm (row 6). The playtest report played every beat up to the ford by hand on the hosted build. The rest of the mission ran headless only (row 1). Four findings are open (below) | **pass** for load and early beats; **needs-owner** for a full run by hand |
| 3 | **The slice runs on desktop** | CI native builds on main: [CI 52084803523](https://github.com/raybello/fate/actions/runs/52084803523) (ubuntu, windows) and [macOS 52084803430](https://github.com/raybello/fate/actions/runs/52084803430) (attempt 2; attempt 1 never got a runner). Desktop packages from the playtest workflow ([run 52062643908](https://github.com/raybello/fate/actions/runs/52062643908)) | All three native builds pass. Packages are 25.6 MB (Windows), 37.3 MB (macOS) and 27.6 MB (Linux), zipped. No desktop playthrough is recorded, and no pre-release has been published (the playtest workflow's publish step runs only by hand, and has not been run yet) | **pass** for builds; **needs-owner** for a run by hand; flag: publish a pre-release |
| 4 | **Performance budgets pass** | The CI `perf` job on main ([job 161050523591](https://github.com/raybello/fate/actions/runs/52084803523/job/161050523591)), budgets in `perf-budgets.toml` | All 13 measured metrics are within budget (table below), the largest at 84.9% (wasm size) | **pass** |
| 5 | **Golden replays cover Mission 1** | The CI `golden` job on main; `tests/golden/` | `test_m1_autoplay` (12,000 ticks, Mission 1 complete) is a golden. All 14 goldens match in CI and locally | **pass** |
| 6 | **Web first frame** (FATE-124 target: within 3 s of the wasm) | A fresh-profile headless Chromium 160 (WebGPU) against the hosted build, two first visits and two cached | First visit: first frame at 1.14 s and 3.74 s (0.64 s and 2.93 s after the wasm). Cached: 0.91 s and 0.98 s (0.68 s and 0.69 s after the wasm). Before FATE-124: 13.6 s and 10.2–10.5 s | **pass** |
| 7 | **Acceptance tests** | `cargo test --release --no-fail-fast` on fate-game, sim, world, core, render, tools, audio and ui. This includes the release-only suites CI's debug test job skips (fleet, rig, tyre loads, terrain streaming, damage budget) | **516 tests, 0 failed, 0 ignored**: game 197, sim 63, world 68, core 40, render 55, tools 54, audio 14, ui 25 | **pass** |
| 8 | **Every scenario runs** | `fate-sim-run --scenario <id>` at default length for all 52 registered scenarios | **52 of 52 complete** without a panic (the slowest: `test.m1.autoplay` 113 s, `bench.fleet30` 77 s) | **pass** |
| 9 | **Build sizes** | The CI `wasm` job; `scripts/ci/wasm-size.sh` | wasm 21.64 MB raw, **6.79 MB gzip** against the 8 MB budget (spec ceiling 20 MB). Desktop: row 3 | **pass** |
| 10 | **Docs are current** | `mkdocs build --strict`; `fate-tools docs-gen --check`; `fate-tools credits-check`; one doc page per Phase 1 section (below) | The strict build is clean, 81 pages (2.49 s in CI). The 86 generated reference files are up to date. Credits pass. Every §1–§19 section has its page, and §20 has none (row 11) | **pass**, with the §20 gap |
| 11 | **Phase 1 scope is in** | Merged PRs on main for each spec section | FATE-22 to FATE-39 and FATE-95 are all merged. **§20 "LOD tiers in single player"** (tier 0/1/2/3 by distance, keeping pose and health) has no FATE item and no implementation. Mission 1 runs few vehicles, so it does not bite yet | **flag**: needs an item or an owner decision to defer |
| 12 | **The owner approves the slice as fun** | The owner's playtest in browser and desktop | — | **needs-owner** |

## Performance budgets (CI, main 877d69b)

| Metric | Value | Budget | % of budget |
| --- | --- | --- | --- |
| `bench.vehicles30` p99 step (600 ticks) | 4.320 ms | 8 ms | 54.0% |
| `bench.fleet30` p99 step (30 mixed vehicles) | 4.905 ms | 8 ms | 61.3% |
| client-web wasm (gzip) | 6.790 MB | 8 MB | 84.9% |
| runner peak RSS | 29.4 MB | 1,024 MB | 2.9% |
| `mkdocs build --strict` | 2.490 s | 60 s | 4.2% |
| LOD 0 chunk meshing, native (median) | 0.514 ms | 1 ms | 51.4% |
| LOD 0 chunk meshing, wasm32 (median) | 1.078 ms | 2.5 ms | 43.1% |
| Terrain collider work per tick, max | 0.306 ms | 1.5 ms | 20.4% |
| p99 spike while digging | 0.423 ms | 4 ms | 10.6% |
| Collider job wait at real time, max | 0.021 ms | 1 ms | 2.1% |
| World generation per LOD 0 chunk (median) | 0.784 ms | 2 ms | 39.2% |
| Spawn region (512 m) on the pool | 0.699 s | 3 s | 23.3% |
| Cargo: 10 crates over an empty bed, p50 | 2.0% | 10% | 20.0% |

`smoke_pickup1_p99_ms` (2 ms) is in `perf-budgets.toml` but the perf job does
not measure it, so it is not shown.

## Docs for each Phase 1 section

| Section | Page |
| --- | --- |
| §1–§4 Parts, the pickup, drivetrain, tyres | [sim](../architecture/sim.md) |
| §5–§8 Voxel terrain, meshing, generation, edits | [world](../architecture/world.md) |
| §9 Renderer | [render](../architecture/render.md) |
| §10 Damage | [Damage model](../specs/damage-model.md) |
| §11 Cargo | [sim, Cargo in the bed](../architecture/sim.md#cargo-in-the-bed-fate-32) |
| §12 Stats | [Vehicle stats](../specs/vehicle-stats.md) |
| §13 Asset pipeline | [Asset pipeline](../specs/asset-pipeline.md) |
| §14–§15 Scavenging, crafting | [game](../architecture/game.md), [Recipes](../specs/recipes.md) |
| §16 Possession | [Possession](../specs/possession.md) |
| §17 Mission 1 | [Mission 1](../design/mission-1.md) |
| §18 Input, HUD, menus | [ui](../architecture/ui.md), [Controls](controls.md) |
| §19 Audio | [audio](../architecture/audio.md) |
| §20 LOD tiers | none (not implemented) |

## Open issues found along the way

These do not block a gate criterion above, but the owner should know of
them before the playtest.

- **Playtest findings still open** ([report](playtest-report-phase1.md)):
  - 10 (auto-shift stays in first gear to about 50 km/h);
  - 11 (W while rolling backwards speeds the truck up in reverse);
  - 15 (the waypoint from the road checkpoint points through the gas station);
  - 16 (scenes share IndexedDB slot 0).
- **Launch pull (FATE-104):** the cause is found (an off-centre mass on the
  art pickup and drag applied off the centreline). The fix waits on FATE-113's
  tyre springs; see the
  [physics benchmark known issue](../specs/physics-benchmark.md#known-issue-launch-yaw-asymmetry-fate-25).
  The shipping pickup drives straight within the limit thanks to its trim.
- **A one-off frame of about 1 s** a few seconds into Mission 1 on the web:
  the first use of its scene effects builds their GPU resources. It is with
  the render worker; see
  [clients, Time to first frame](../architecture/clients.md#time-to-first-frame-fate-124).
- **Live-axle drive jacking (FATE-123)** is parked until FATE-113's tyre
  springs give each wheel a physical load.
