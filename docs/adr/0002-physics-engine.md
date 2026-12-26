# 0002: Physics engine

- **Status:** Accepted (merged with FATE-15)
- **Date:** 2026-12-26
- **Deciders:** Tiny (lead), on behalf of the owner
- **Plane:** FATE-15; spec [Phase 0 §5](../specs/phase0.md); data from FATE-13 and FATE-14

## Context

Every vehicle part in Fate is a simulated rigid body, so the physics engine is the
project's largest technical risk. Spec 06a §4 defines the test: scenario
`bench.vehicles30`, made of 30 jointed 25-body pickups, 300 cargo boxes, a 512 m terrain
trimesh and 20 ramps, stepped at 60 Hz with 4 substeps, under 8 ms at p99 on one core,
with no explosions, joint drift under 2 cm and identical state hashes on macOS, Linux
and wasm32.

The decision rule (06a §5): **Rapier, unless Jolt is at least 30% faster at p99 or clearly
more stable.** The design plan (page 01a) adds two hard constraints:

- **One codebase:** every build runs the same simulation crates, including the browser
  client (`wasm32-unknown-unknown` with wasm-bindgen, FATE-17).
- **Client prediction needs bit-identical physics** between the browser client and the
  native servers.

Both engines sit behind the engine-agnostic `PhysicsWorld` trait (FATE-12), so the same
scene, inputs, probes and harness ran on each. Full results and method are in
[the physics benchmark](../specs/physics-benchmark.md).

## Options

| Option | For | Against |
| --- | --- | --- |
| **Rapier 0.36** (pure Rust) | Builds for every target we ship, including `wasm32-unknown-unknown`; bit-identical on macOS arm64, Linux x86_64 and wasm32; no C++ toolchain; already integrated with the workspace (glam, serde snapshots) | Joint drift at our solver budget (1 iteration per substep); misses 8 ms at p99 today |
| **Jolt 5.7** (C++, through `joltphysics-rs`) | Far less joint drift at its default solver effort; deterministic across macOS arm64 and Linux x86_64; proven in shipped games; cheaper cylinder contacts | Does not build for `wasm32-unknown-unknown`; not faster at p99 (6%) and slower at p50; C++17 toolchain and +22.6 s cold build; contact impulses not reported; unstable at some solver settings |
| Box3D | Cross-platform determinism listed as a feature; Emscripten builds | Alpha (v0.1, June 2026); joint solver still changing; no Rust bindings. Not benchmarked |
| PhysX, Bullet | Mature | Weak browser support and cross-platform determinism (design plan). Not benchmarked |

## Decision

**Rapier ships.** Jolt stays as the recorded fallback behind the `jolt` feature of
`fate-sim`. It is off by default and built and tested weekly by `.github/workflows/jolt.yml`.

Applying the 06a §5 rule:

- **Not 30% faster:** Jolt's p99 is 6% lower (10.01 against 10.63 ms), its p50 is 9% higher,
  and its criterion tick is 8% slower.
- **Clearly more stable, but bought with solver effort:** Jolt runs 10 velocity and 2 position
  iterations per collision step, against Rapier's 1. At equal effort Jolt drifts like
  Rapier, and at 4 + 1 iterations it exploded.
- **The design constraints decide it.** Jolt cannot run in the browser client, so adopting
  it would break the one-codebase architecture and bit-identical client prediction. A
  stability edge that can be bought on Rapier with more iterations does not outweigh that.

Because Jolt does not win, the plan's knock-on decision to move parts of the code to C++
does not arise.

## Decision table

All numbers are from the same machine and session: one Apple M1 Pro core,
`bench.vehicles30` spec configuration, 3,600 ticks, seed 1 (FATE-14, PR 10).

| Criterion | Weight | Rapier 0.36 | Jolt 5.7 | Edge |
| --- | --- | --- | --- | --- |
| Step time p50 | budget | 7.94 ms | 8.67 ms | Rapier |
| Step time p99 (target < 8 ms) | budget, rule | 10.63 ms ❌ | 10.01 ms ❌ | Jolt, by 6% (rule needs 30%) |
| Criterion, one tick | budget | 8.24 ms | 8.94 ms | Rapier |
| Joint drift > 2 cm (joint-ticks) | rule | 221,440 (max 25.5 cm) | 56 (max 3.7 cm) | Jolt, at 10 + 2 iterations against Rapier's 1 |
| Drift at 2 Rapier iterations | | 1,642 (max 14.1 cm), +33% p50 | – | – |
| Robustness across solver settings | stability | stable at every setting tried | exploded at 4 + 1 iterations | Rapier |
| NaN, overspeed, tunnelling, 160 km/h impact | stability | none; pass | none; pass | tie |
| Determinism, macOS arm64 ↔ Linux x86_64 | required | identical | identical | tie |
| Determinism and build, wasm32 browser client | **required** | identical hashes (wasm32 under Node) | **does not build** | **Rapier** |
| Toolchain and build cost | cost | pure Rust | C++17, +22.6 s cold build, +1.9 MB binary | Rapier |
| Backend code and FFI | cost | 760 lines, no `unsafe` | 945 lines, about 75 of them `unsafe` FFI | Rapier |
| API coverage for the trait | cost | complete, including contact impulses | complete except contact impulses | Rapier |
| Maintenance | cost | Dimforge, active; same language as the game | Jolt is very active; the Rust binding is a small third-party crate | Rapier |

## Evidence

Step time (lower is better) on one core, same session. The dashed line is the 8 ms budget.

```vegalite
{
  "width": "container", "height": 180,
  "data": {"values": [
    {"engine": "Rapier 0.36", "measure": "p50", "ms": 7.94},
    {"engine": "Rapier 0.36", "measure": "p99", "ms": 10.63},
    {"engine": "Rapier 0.36", "measure": "criterion tick", "ms": 8.24},
    {"engine": "Jolt 5.7", "measure": "p50", "ms": 8.67},
    {"engine": "Jolt 5.7", "measure": "p99", "ms": 10.01},
    {"engine": "Jolt 5.7", "measure": "criterion tick", "ms": 8.94}
  ]},
  "layer": [
    {
      "mark": {"type": "bar", "cornerRadiusEnd": 3},
      "encoding": {
        "y": {"field": "measure", "type": "nominal", "title": null, "sort": ["p50", "criterion tick", "p99"]},
        "yOffset": {"field": "engine"},
        "x": {"field": "ms", "type": "quantitative", "title": "step time (ms)", "scale": {"domain": [0, 12]}},
        "color": {"field": "engine", "type": "nominal", "scale": {"domain": ["Rapier 0.36", "Jolt 5.7"], "range": ["#2a78d6", "#eb6834"]}, "legend": {"orient": "top", "title": null}},
        "tooltip": [{"field": "engine"}, {"field": "measure"}, {"field": "ms", "format": ".2f"}]
      }
    },
    {
      "mark": {"type": "rule", "strokeDash": [4, 3], "color": "#0b0b0b"},
      "data": {"values": [{"budget": 8}]},
      "encoding": {"x": {"field": "budget", "type": "quantitative"}}
    }
  ]
}
```

Joint-drift violations (joint-ticks above 2 cm over 3,600 ticks, log scale), by solver
effort. Jolt's stability tracks its iteration count. Its 4 + 1 run is left out because it
exploded (41,457 NaN body-ticks).

```vegalite
{
  "width": "container", "height": 180,
  "data": {"values": [
    {"run": "Rapier, 1 iteration (spec)", "engine": "Rapier", "violations": 221440},
    {"run": "Rapier, 2 iterations", "engine": "Rapier", "violations": 1642},
    {"run": "Jolt, 1 + 1 iterations", "engine": "Jolt", "violations": 29600},
    {"run": "Jolt, 2 + 1 iterations", "engine": "Jolt", "violations": 44774},
    {"run": "Jolt, 10 + 2 (default)", "engine": "Jolt", "violations": 56}
  ]},
  "mark": {"type": "bar", "cornerRadiusEnd": 3},
  "encoding": {
    "y": {"field": "run", "type": "nominal", "title": null, "sort": null, "axis": {"labelLimit": 260}},
    "x": {"field": "violations", "type": "quantitative", "scale": {"type": "log", "domain": [10, 1000000]}, "title": "drift violations (log scale)"},
    "x2": {"datum": 10},
    "color": {"field": "engine", "type": "nominal", "scale": {"domain": ["Rapier", "Jolt"], "range": ["#2a78d6", "#eb6834"]}, "legend": {"orient": "top", "title": null}},
    "tooltip": [{"field": "run"}, {"field": "violations", "format": ","}]
  }
}
```

Static renders of both charts, for viewers without the charts plugin:
[step time](../assets/img/adr-0002-step-time.svg) and
[drift](../assets/img/adr-0002-drift.svg).

Step time per tick across the run, both engines:

![Rapier vs Jolt step time per tick](../assets/img/physics-bench-rapier-vs-jolt.svg)

wasm evidence (FATE-14): `cargo build -p fate-sim --features jolt --target
wasm32-unknown-unknown` fails in Jolt's `Core.h` with "Unsupported CPU architecture",
"Unknown platform" and "'string.h' file not found". An Emscripten build also fails,
because the binding ships 64-bit bindings only.

## Consequences

- **Rapier is the engine for FATE-22 (vehicle assembly) and FATE-23,** which this
  decision unblocks. Game code keeps using only the `PhysicsWorld` trait.
- **The budget and drift are now optimisation work on Rapier (FATE-101).** The brief
  is in [Cost centres](../specs/physics-benchmark.md#cost-centres-and-proposed-fixes):
  weld settled cargo, filter dead contact pairs, merge intact fixed parts, then spend
  the savings on a second solver iteration. Jolt's results show the drift is a
  solver-effort problem rather than a modelling limit. `perf-budgets.toml` keeps the
  8 ms budget unenforced until FATE-101 lands.
- **Jolt stays a working fallback, not dead code.** It remains behind the `jolt`
  feature, which is off by default and absent from PR CI. The Jolt workflow builds it
  weekly and on demand, runs the shared conformance suite, and checks
  `bench.vehicles30` on Linux against `vehicles30-jolt.hashes`. If it breaks, fix it
  or record here why it was dropped.
- **Watch:**
  - `joltphysics-rs` is a small third-party binding, pinned to `=0.3.3`.
  - rapier3d minor upgrades change hashes; they need the golden-hash owner review.

## Revisit when

- **Rapier can't make the budget:** FATE-101 cannot bring `bench.vehicles30` under 8 ms
  at p99 with drift under 2 cm, and the physics LOD tiers cannot close the gap.
- **Jolt reaches the browser:** Jolt gains a supported `wasm32-unknown-unknown` path (or
  the client moves off wasm-bindgen), with cross-platform-deterministic builds.
- **Box3D matures:** it reaches a stable joint solver, which would be worth benchmarking
  through the same trait. The harness makes that a FATE-14-sized job.
- **Server-only simulation:** the server ends up simulating things the client never
  predicts, where an engine with no browser build would be acceptable.
