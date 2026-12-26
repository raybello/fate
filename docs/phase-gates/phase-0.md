# Phase 0 gate: tech foundation proven

- **Plane:** FATE-21 (gate), spec [Phase 0 §12](../specs/phase0.md), roadmap page 02
- **Audited:** 2026-12-26, against `main` at `69bee8a` (PR 14, the last Phase 0 merge)
- **Auditor:** worker for Tiny (lead). Tiny verifies and closes the gate.

!!! success "Result: 9 of 10 criteria pass; criterion 8 failed at audit time and passes after the fix; 1 is Tiny's cleanup check"
    - **Criterion 8 failed at audit time: the MkDocs site was not live.** `https://raybello.github.io/fate/` served a Jekyll render of the first commit's README, and every docs page returned 404. GitHub Pages is set to deploy from Actions (`build_type: workflow`), but `docs.yml` pushed to a `gh-pages` branch with `mkdocs gh-deploy`, and Pages never read that branch. PR 15 switched the deploy job to `actions/upload-pages-artifact` plus `actions/deploy-pages`. The first deploy from `main` ([Docs run 51954997496](https://github.com/raybello/fate/actions/runs/51954997496), `62ba706`) put the site live, and its 54 pages match a build of `main`. The post-merge check found two rendering faults, fixed in the follow-up PR: this page's Mermaid timeline did not parse (the `:` in `08:14` is the timeline's period separator), and one KaTeX block on the benchmark page failed on `·` inside `\text{}`.
    - **Pending: the worktree and artefact cleanup** is Tiny's check after the last worker finishes.

## Checklist

| # | Criterion (FATE-21) | Evidence | Result |
| --- | --- | --- | --- |
| 1 | Physics benchmark meets its target: p99 < 8 ms, stable, deterministic on 3 platforms | **CI:** the perf job on main runs `bench.vehicles30` with the budget enforced (`bench_vehicles30_p99_ms = 8.0`): p99 **3.54 ms** on the CI runner, 44% of budget ([perf summary, run 51949467028](https://github.com/raybello/fate/actions/runs/51949467028/job/160618444195); latest main run [51952767409](https://github.com/raybello/fate/actions/runs/51952767409/job/160628831289)).<br>**M1 Pro:** p99 5.40 ms, max joint drift 2.44 cm, no NaN or tunnelling, the 160 km/h impact passes ([benchmark › FATE-101](../specs/physics-benchmark.md#optimisation-fate-101)).<br>**Determinism:** hashes identical on macOS arm64, Linux x86_64 and wasm32, all 60 checkpoints ([physics-bench job](https://github.com/raybello/fate/actions/runs/51952767409/job/160628145589)) | ✅ pass |
| 2 | Engine chosen, ADR merged (FATE-15) | [ADR 0002](../adr/0002-physics-engine.md): Rapier ships and Jolt is the fallback (Accepted, PR 12). Plane's "ADR 0001" became 0002 in the renumbering | ✅ pass |
| 3 | Native and web builds render a stepping sim, with screenshots for WebGPU, WebGL2 and native (FATE-17) | Fresh builds from a clean `main` checkout at `69bee8a` on 2026-12-26. Native Metal and web on WebGPU and WebGL2 all step `smoke.pickup1`; the overlays show the tick counter advancing ([screenshots below](#screenshots)) | ✅ pass |
| 4 | Web threads decided, ADR merged (FATE-18) | [ADR 0003](../adr/0003-web-threads.md): stable single-threaded main build, plus an optional threaded build on a pinned nightly. 5.8× (Chromium) and 5.6× (Safari) on 6 workers, against a 3× target (Accepted, PR 11) | ✅ pass |
| 5 | Large-world precision decided, ADR merged (FATE-19) | [ADR 0004](../adr/0004-large-world-precision.md): f32 with a floating origin. Over 20 km, last-km joint error is 0.82 mm with it and 1.98 mm without (Accepted, PR 14) | ✅ pass |
| 6 | Headless runner and golden replays run in CI (FATE-16) | The required `golden` job replays 4 golden files (`smoke_drop`, `smoke_pickup1`, `bench_vehicles30`, `test_longdrive`) with `fate-sim-run`: [green on main](https://github.com/raybello/fate/actions/runs/51952767409/job/160628145569) ([runner guide](../guides/headless-runner.md)) | ✅ pass |
| 7 | Perf budgets enforced in CI (FATE-20) | `perf` is a required check on main. Budgets: bench p99 8 ms (3.54 ms), wasm 20 MB gzip (2.02 MB), runner RSS 1 GB (26 MB), docs build 60 s (0.9 s). All enforced, none waived ([summary](https://github.com/raybello/fate/actions/runs/51949467028/job/160618444195), [budgets](../guides/ci.md#performance-budgets)) | ✅ pass |
| 8 | The MkDocs site is live and current, covering every merged Phase 0 item (FATE-10) | **Coverage:** every Phase 0 item has its page ([table below](#docs-coverage)), and `mkdocs build --strict` passes with link validation on PRs and main.<br>**At audit: not live.** `https://raybello.github.io/fate/` served the Jekyll README of `544593c`; `/adr/0002-physics-engine/` and every other page returned 404. GitHub Pages expects an Actions deployment (`build_type: workflow`), and `mkdocs gh-deploy` pushed to `gh-pages`, which Pages did not read.<br>**After PR 15: live.** `docs.yml` deploys with `deploy-pages`; [Docs run 51954997496](https://github.com/raybello/fate/actions/runs/51954997496) deployed `62ba706`. The live sitemap lists the same 54 pages as a build of `main`. Checked in a browser: the index, the Phase 0 spec, ADR 0004 (KaTeX and two Vega-Lite charts), the benchmark and `fate-sim` pages (KaTeX and Mermaid), and this page. A follow-up PR fixed the two rendering faults found (this timeline, one benchmark formula); a sweep of all 54 pages then showed no unrendered math, Mermaid, chart or image | ✅ pass (failed at audit; fixed by PR 15 and the follow-up) |
| 9 | All Phase 0 items Done or explicitly moved, with a reason | Plane: FATE-8 to FATE-20 and FATE-101 are Done. FATE-21 is In Review with this PR | ✅ pass |
| 10 | No worker worktrees or build artefacts left on the dev machine | Tiny's cleanup check after the last worker reports. This worker cleans up when this PR merges | ⏳ pending (Tiny) |

## Screenshots

Taken on 2026-12-26 from a clean `main` checkout at `69bee8a`: `cargo build --release -p
fate-client-native`, then `scripts/web-build.sh` and `scripts/devserve.py`. The web runs used
Orca's embedded Chromium; its tab was in the background, which is why the frame rate reads
12 to 14 fps.

| Native (Metal) | Web, WebGPU | Web, WebGL2 (`?backend=webgl2`) |
| --- | --- | --- |
| ![Native client, Metal, smoke.pickup1 at tick 300](../assets/img/phase-gates/p0-native-metal.jpg) | ![Web client, WebGPU, tick 714, cross-origin isolated](../assets/img/phase-gates/p0-web-webgpu.jpg) | ![Web client, WebGL2 fallback, tick 498, cross-origin isolated](../assets/img/phase-gates/p0-web-webgl2.jpg) |
| `fate-client-native --screenshot … --frames 300`: tick 300, 60 fps | WebGPU, `ISOLATED YES`, tick 714 | WebGL2, `ISOLATED YES`, tick 498 |

## Phase 0 in numbers

Each panel has its own unit; the dashed line is the budget.

```vegalite
{
  "resolve": {"scale": {"color": "independent"}},
  "vconcat": [
    {
      "title": "bench.vehicles30 p99 step (ms), one core",
      "width": 520, "height": 120,
      "data": {"values": [
        {"run": "Rapier, FATE-13 (M1 Pro)", "ms": 10.90, "kind": "before"},
        {"run": "Jolt, FATE-14 (M1 Pro)", "ms": 10.01, "kind": "jolt"},
        {"run": "Rapier, FATE-101 (M1 Pro)", "ms": 5.40, "kind": "after"},
        {"run": "Rapier, FATE-101 (CI, 600 ticks)", "ms": 3.54, "kind": "after"}
      ]},
      "layer": [
        {"mark": {"type": "bar", "cornerRadiusEnd": 3},
         "encoding": {"y": {"field": "run", "type": "nominal", "sort": null, "title": null, "axis": {"labelLimit": 260}},
                      "x": {"field": "ms", "type": "quantitative", "title": null, "scale": {"domain": [0, 12]}},
                      "color": {"field": "kind", "type": "nominal", "legend": null, "scale": {"domain": ["before", "jolt", "after"], "range": ["#eb6834", "#6250d6", "#2a78d6"]}},
                      "tooltip": [{"field": "run"}, {"field": "ms"}]}},
        {"mark": {"type": "rule", "strokeDash": [4, 3]}, "data": {"values": [{"b": 8}]}, "encoding": {"x": {"field": "b", "type": "quantitative"}}}
      ]
    },
    {
      "title": "Web threads: meshing speed-up on 6 workers (×)",
      "width": 520, "height": 60,
      "data": {"values": [{"browser": "Chromium 156", "x": 5.8}, {"browser": "Safari 26", "x": 5.6}]},
      "layer": [
        {"mark": {"type": "bar", "cornerRadiusEnd": 3, "color": "#2a78d6"},
         "encoding": {"y": {"field": "browser", "type": "nominal", "title": null, "axis": {"labelLimit": 260}}, "x": {"field": "x", "type": "quantitative", "title": null, "scale": {"domain": [0, 7]}}, "tooltip": [{"field": "browser"}, {"field": "x"}]}},
        {"mark": {"type": "rule", "strokeDash": [4, 3]}, "data": {"values": [{"b": 3}]}, "encoding": {"x": {"field": "b", "type": "quantitative"}}}
      ]
    },
    {
      "title": "Browser client size (MB, gzip)",
      "width": 520, "height": 30,
      "data": {"values": [{"what": "fate-client-web wasm", "mb": 2.02}]},
      "layer": [
        {"mark": {"type": "bar", "cornerRadiusEnd": 3, "color": "#2a78d6"},
         "encoding": {"y": {"field": "what", "type": "nominal", "title": null, "axis": {"labelLimit": 260}}, "x": {"field": "mb", "type": "quantitative", "title": null, "scale": {"domain": [0, 22]}}, "tooltip": [{"field": "mb"}]}},
        {"mark": {"type": "rule", "strokeDash": [4, 3]}, "data": {"values": [{"b": 20}]}, "encoding": {"x": {"field": "b", "type": "quantitative"}}}
      ]
    },
    {
      "title": "Precision 20 km out: last-km joint error (mm)",
      "width": 520, "height": 60,
      "data": {"values": [{"run": "floating origin", "mm": 0.82, "kind": "after"}, {"run": "fixed origin", "mm": 1.98, "kind": "before"}]},
      "layer": [
        {"mark": {"type": "bar", "cornerRadiusEnd": 3},
         "encoding": {"y": {"field": "run", "type": "nominal", "title": null, "sort": null, "axis": {"labelLimit": 260}}, "x": {"field": "mm", "type": "quantitative", "title": null, "scale": {"domain": [0, 2.2]}},
                      "color": {"field": "kind", "type": "nominal", "legend": null, "scale": {"domain": ["before", "after"], "range": ["#eb6834", "#2a78d6"]}}, "tooltip": [{"field": "run"}, {"field": "mm"}]}},
        {"mark": {"type": "rule", "strokeDash": [4, 3]}, "data": {"values": [{"b": 1}]}, "encoding": {"x": {"field": "b", "type": "quantitative"}}}
      ]
    }
  ]
}
```

| Number | Value | Budget | Source |
| --- | --- | --- | --- |
| Bench p99 before and after optimisation (M1 Pro) | 10.90 → 5.40 ms | < 8 ms | [FATE-13 and FATE-101](../specs/physics-benchmark.md) |
| Bench p99 on the CI runner (perf job, 600 ticks) | 3.54 ms | < 8 ms | perf job |
| Jolt against Rapier, same session (FATE-14) | p99 10.01 against 10.63 ms; drift violations 56 against 221,440 | – | [ADR 0002](../adr/0002-physics-engine.md) |
| Max joint drift after FATE-101 | 2.44 cm | 5 cm target | [benchmark](../specs/physics-benchmark.md#optimisation-fate-101) |
| Web threads speed-up, 6 workers | 5.8× Chromium, 5.6× Safari | ≥ 3× | [ADR 0003](../adr/0003-web-threads.md) |
| Browser client, gzip | 2.02 MB | ≤ 20 MB | perf job |
| 20 km precision, last-km joint error | 0.82 mm (fixed origin: 1.98 mm) | < 1 mm | [ADR 0004](../adr/0004-large-world-precision.md) |

Static render of the chart: [phase-0-numbers.svg](../assets/img/phase-gates/p0-numbers.svg).

## Phase 0 pull requests

All 14 were merged on 2026-12-26. Columns are UTC hours; each card gives the merge time (HH.MM), the PR and its Plane item.

```mermaid
%%{init: {"timeline": {"disableMulticolor": true}}}%%
timeline
  08h : 08.14 PR 1 · FATE-8 workspace and crate skeletons
      : 08.25 PR 3 · FATE-12 physics wrapper (Rapier)
      : 08.26 PR 2 · FATE-9 CI pipeline
      : 08.41 PR 4 · FATE-10 MkDocs site and docs-gen
  09h : 09.19 PR 5 · FATE-11 fixed step, ECS shell, RNG, hash
      : 09.51 PR 6 · FATE-16 headless runner and golden replays
  10h : 10.21 PR 8 · FATE-20 perf budgets in CI
      : 10.26 PR 7 · FATE-13 Rapier benchmark (missed 8 ms)
      : 10.59 PR 9 · FATE-17 renderer, native and web
  11h : 11.51 PR 11 · FATE-18 web threads, ADR 0003
  12h : 12.19 PR 10 · FATE-14 Jolt benchmark
      : 12.31 PR 12 · FATE-15 ADR 0002, Rapier ships
      : 12.43 PR 13 · FATE-101 Rapier optimised to 5.4 ms
  13h : 13.13 PR 14 · FATE-19 floating origin, ADR 0004
```

Static render of the timeline: [p0-timeline.png](../assets/img/phase-gates/p0-timeline.png).

## Docs coverage

| Item | Docs |
| --- | --- |
| FATE-8 workspace | [Architecture overview](../architecture/overview.md), [Building](../guides/building.md) |
| FATE-9 CI | [CI](../guides/ci.md) |
| FATE-10 docs site | [Writing docs](../guides/writing-docs.md) |
| FATE-11 core | [core](../architecture/core.md) |
| FATE-12 physics wrapper | [sim](../architecture/sim.md) |
| FATE-13, FATE-14, FATE-101 benchmark | [Physics benchmark](../specs/physics-benchmark.md) |
| FATE-15 engine | [ADR 0002](../adr/0002-physics-engine.md) |
| FATE-16 runner and replays | [Headless runner](../guides/headless-runner.md), [Replay format](../specs/replay-format.md) |
| FATE-17 renderer | [render](../architecture/render.md), [Clients](../architecture/clients.md), [Running web and native](../guides/running-web-and-native.md) |
| FATE-18 threads | [Threading](../architecture/threading.md), [ADR 0003](../adr/0003-web-threads.md) |
| FATE-19 precision | [ADR 0004](../adr/0004-large-world-precision.md), [sim › precision](../architecture/sim.md#precision-and-the-floating-origin) |
| FATE-20 perf budgets | [CI › Performance budgets](../guides/ci.md#performance-budgets) |

## Notes from the audit

- **The benchmark page's top verdict was stale.** It still said "Budget missed" from FATE-13. It now points to the FATE-101 result, which meets the target.
- **The latest `main` CI run (`69bee8a`) was still waiting for a macOS runner when this was written.** Its golden, perf and physics-bench jobs had already passed. Main runs before it are green. The one exception is `a57f2a5` (PR 10), where the macOS native job was cancelled rather than failed.
- **Plane is synced in the same change.** Spec pages 05 and 06a now carry the Phase 0 differences, 05/06a/06b/07a/07b carry a banner pointing at the docs site, and the 07a intro is fixed. The repo spec pages say so.
