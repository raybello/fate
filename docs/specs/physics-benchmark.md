# Physics benchmark: Rapier, `bench.vehicles30`

FATE-13. This page answers the project's biggest technical risk: can Rapier step 30
part-level vehicles, 300 cargo items and terrain at 60 Hz with 4 substeps in under
8 ms on one core, stably and deterministically? The scene is spec 06a §4. Jolt
(FATE-14) runs the same scene and gets its own section here.

## Verdict

!!! failure "Budget missed: p99 12.36 ms against 8 ms on one Apple M1 Pro core"
    - **Step time:** p50 9.09 ms, p95 11.47 ms, p99 12.36 ms. The criterion single-tick mean is 8.37 ms.
    - **Joint drift fails:** max 38.8 cm, with 240,956 joint-ticks above 2 cm.
    - **Passes:**
        - No NaN, no body above 120 m/s, no wheel tunnelling in the 3,600-tick run.
        - The 160 km/h impact into a 1 m step stays finite. The fastest body peaks at 50.5 m/s.
        - Determinism holds: two macOS arm64 runs, wasm32 and Linux x86_64 give identical hashes at all 60 checkpoints.

p99 is 55% over budget. The cost follows how bunched up the pickups are.
Ticks 100 to 1,200, while all 30 are still near the spawn grid and touching each
other, average 10.2 ms. After tick 1,800, once they have spread out, the
average is 8.6 ms (see the time series below). The FATE-12 wrapper's own cost
is under 0.1% of step time (7 of about 8,900 profile samples inside `step`), well
within its 3% budget. Nothing in the scene was tuned to pass. The changes that would
get under budget are in [Cost centres](#cost-centres-and-proposed-fixes) and go to
FATE-15, FATE-22, FATE-25 and the optimisation queue.

## Scene

Scenario `bench.vehicles30`, built by `fate_sim::bench::vehicles30` through the
`PhysicsWorld` trait only (so FATE-14 reuses it unchanged). It uses primitive shapes
only.

| Item | Count | Notes |
| --- | --- | --- |
| Pickups | 30 | 6 × 5 grid, 12 m spacing, heading −Z, 25 bodies each |
| Cargo boxes | 300 | 10 per bed, 0.4 × 0.3 × 0.3 m, 20 kg; 5 per bed strapped with distance joints (150 straps) |
| Terrain | 1,024 trimesh chunks | 512 × 512 m in 16 m chunks, 2 m cells (131,072 triangles), analytic noise of amplitude 4 m, plus 4 perimeter walls |
| Ramps | 20 | convex wedges, 5 × 10 m, rising 1.5 m, seeded positions 45 to 150 m from the centre |
| **Totals** | **1,051 bodies, 990 joints, 2,218 colliders** | |

### The 25-body pickup

```mermaid
graph TD
  F["Frame 700 kg<br/>cuboid 0.9×0.25×2.6"]
  subgraph Panels["Panels, 25 kg each: Fixed, break 6,000 N·s"]
    HO[Hood]; RO[Roof]; DL[Door L]; DR[Door R]; FL_[Fender L]; FR_[Fender R]
  end
  subgraph Internals["Internals: Fixed, break 15,000 N·s"]
    EN[Engine 220]; TR[Transmission 80]; BA[Battery 25]; CC[Core chip 5]
  end
  subgraph Top["Fixed, break 10,000 N·s"]
    BED["Bed 90<br/>5-collider tub"]; WM[Weapon mount 30]
  end
  F --- HO & RO & DL & DR & FL_ & FR_
  F --- EN & TR & BA & CC
  F --- BED & WM
  subgraph Corner["× 4 corners (FL, FR, RL, RR)"]
    ARM["Trailing arm 15 kg"]
    HUB["Hub ball r 0.12, 12 kg<br/>inertia × 4"]
    WH["Wheel cylinder r 0.40<br/>half width 0.14, 25 kg"]
  end
  F -- "Revolute X ±0.35 rad" --> ARM
  F -. "Spring k 45,000 · c 4,500 · rest 0.45" .- ARM
  ARM -- "front: Revolute Y ±0.6 rad (steer)<br/>rear: Fixed" --> HUB
  HUB -- "Revolute X + velocity motor" --> WH
  BED -. "5 × Distance 0–0.21 m (straps)" .- CARGO["10 cargo boxes 20 kg<br/>0.4×0.3×0.3 m"]
```

All 25 bodies, with joints to their parents. Wheels collide only with terrain, cargo
and debris. Internals, arms and hubs sit inside the frame or wheels and have no
contacts. Frame, panels, bed and mount collide with everything.

| Part | Bodies | Shape and mass (kg) | Joint to parent |
| --- | --- | --- | --- |
| Frame | 1 | cuboid half-extents 0.9 × 0.25 × 2.6, 700 | root |
| Hood, roof, 2 doors, 2 fenders | 6 | cuboids, 25 each | Fixed, break 6,000 N·s |
| Engine, transmission, battery, core chip | 4 | cuboids, 220 / 80 / 25 / 5 | Fixed, break 15,000 N·s |
| Trailing arms | 4 | cuboids, 15 each | Revolute X, ±0.35 rad |
| Hubs | 4 | ball r 0.12, 12 each, inertia × 4 | front Revolute Y (steer) ±0.6 rad; rear Fixed |
| Wheels | 4 | cylinder r 0.40, half width 0.14, 25 each | Revolute X with velocity motor |
| Springs | (4 joints) | k 45,000 N/m, c 4,500 N·s/m, rest 0.45 m | arm to frame |
| Bed, weapon mount | 2 | 5-collider tub 90; cuboid 30 | Fixed, break 10,000 N·s |

### Scripted inputs

Randomness comes from `fate_core::rng::stream(seed, id)` with seed 1: stream
`WORLDGEN` for the terrain phases and ramp placement, `SCENARIO` for the inputs. Each pickup has a random phase. Every 2 s its throttle is re-rolled in
[0.6, 1.0] and its steering in [−1, 1]. Every 10 s it brakes hard for 1 s. The
temporary drive is a velocity motor on each wheel joint:

$$
\omega_{\text{target}} = -\frac{\text{throttle}\cdot V_{\max}}{r_{\text{wheel}}},\qquad V_{\max} = 15\ \text{m/s},\quad \tau_{\max} = 600\ \text{N·m per wheel}
$$

Braking sets $\omega_{\text{target}} = 0$ with $\tau_{\max} = 2{,}500$ N·m. Steering is
a velocity motor on the hub's Y joint, a proportional controller towards
$0.5\cdot\text{steer}$ rad. Grip comes from contact friction ($\mu = 1.0$ on the
wheels); the tyre model is FATE-25.

## Method

- **Run:** 3,600 ticks (60 s) at $\Delta t = 1/60$ s with 4 substeps. By default
  `RapierWorld` runs 4 full pipeline steps of $h = \Delta t/4$, each with 1 solver
  iteration, and checks breakable joints after every substep.
- **Timing:** `Instant` around `PhysicsWorld::step` only. Scripted inputs and probes
  are outside the timed region. Rapier is built without its `parallel` feature, so
  this is one thread on one core.
- **Tools:**
  - The headless runner is `cargo run -p fate-sim --release --example vehicles30`. It
    is a stand-in for `fate-sim-run --scenario bench.vehicles30 --report json` until
    FATE-16. It writes `bench-results/rapier-<platform>.json` with percentiles, the
    per-tick series, stability counters, hashes every 60 ticks and a frame trace.
  - The criterion bench is `cargo bench -p fate-sim --bench vehicles30`. It times one
    tick (`drive` plus `step`) after 120 ticks of settling.
  - The charts are drawn by
    `python3 crates/tools/scripts/plot_physics_bench.py bench-results docs/assets/img`,
    which uses only the standard library and writes SVG.
- **Stability probes,** every tick, over every vehicle and cargo body:
  - NaN: any non-finite position, rotation or velocity.
  - Overspeed: $\lVert \mathbf{v} \rVert > 120$ m/s.
  - Joint drift: for every non-spring joint, the distance between the two world
    anchors,
    $d_j = \lVert (\mathbf{x}_a + R_a \mathbf{p}_a) - (\mathbf{x}_b + R_b \mathbf{p}_b) \rVert$.
    A violation is any $d_j > 2$ cm, counted per joint per tick.
  - Wheel tunnelling: a TERRAIN-only ray cast down from 20 m above each wheel. A
    tunnel is counted when the wheel centre is more than $r/2$ below the surface hit.
- **Joint breaking:** a joint breaks when the linear impulse it carries in one
  substep exceeds its threshold,
  $\lVert \mathbf{I}_j^{\text{lin}} \rVert > I_{\text{break}}$. A mount carrying a
  steady load $F$ sees $F h$ per substep. For a 25 kg panel that is
  $25 \cdot 9.81 / 240 \approx 1$ N·s against a threshold of 6,000 N·s.
- **High-speed test:** one pickup at 160 km/h (44.4 m/s), wheels spinning to
  match and motors holding speed, drives into a 1 m step on a flat floor and is
  simulated for 4 s.
- **Determinism:** `state_hash` (xxh3 through `fate_core::hash::StateHasher`, over every body's state in handle order) is
  recorded every 60 ticks and compared across runs and platforms.

## Results

Machine: Apple M1 Pro (8 performance + 2 efficiency cores, one thread used), 16 GB, macOS 26.6.2. A shared developer machine: runs were sequential, with nothing else heavy running. Rust 1.100.1, rapier3d 0.36.1 with `enhanced-determinism`,
release profile (thin LTO), seed 1.

| Metric | Result | Target | Pass |
| --- | --- | --- | --- |
| Step time p50 | 9.09 ms | – |  |
| Step time p95 | 11.47 ms | – |  |
| Step time p99 | 12.36 ms | < 8 ms | ❌ fail |
| Step time max / mean | 15.5 / 9.22 ms | – |  |
| Criterion, one tick after 120 ticks | 8.37 ms (95% CI 8.27 to 8.47) | < 8 ms | ❌ fail |
| Peak RSS (sampled every 600 ticks) | 22 MB | ≤ 1,024 MB | ✅ pass |
| NaN body-ticks | 0 | 0 | ✅ pass |
| Bodies above 120 m/s | 0 (fastest 21.7 m/s) | 0 | ✅ pass |
| Joint drift | max 38.8 cm, 240,956 joint-ticks > 2 cm | ≤ 2 cm | ❌ fail |
| Wheel tunnelling | 0 | 0 | ✅ pass |
| Joints broken | 0 | – |  |
| 160 km/h into a 1 m step | 44.7 m/s before impact; no NaN, fastest body 50.5 m/s, 0 joints broken, drift up to 48 cm | no blow-up | ✅ pass |
| Cross-platform hashes | identical (table below) | identical | ✅ pass |

On CI, the `physics-bench` job on GitHub's `ubuntu-latest` runner (AMD EPYC 9V74, shared) measured p50 9.43 ms, p95 11.95 ms and p99 13.36 ms. Its stability counters and hashes are identical to macOS. wasm32 on the same runner measured p99 18.4 ms.

Run-to-run spread: the repeat run (`spec-run2`, identical hashes) measured p50 8.40 ms and p99 11.30 ms. Across seven uncontended runs of the spec configuration during development, p99 ranged from 10.0 to 12.4 ms. The earlier runs used a preliminary RNG derivation, so their trajectories differ; how much the pickups bunch up decides the cost. These are single-machine numbers on a shared developer laptop. The CI artefact adds Linux runner numbers, but shared runners are noisy (06a §7).

![Step time per tick](../assets/img/physics-bench-timeseries.svg)

![Top-down trace](../assets/img/physics-bench-trace.svg)

### Determinism hashes

`state_hash` every 60 ticks. All 60 checkpoints match between the runs listed.

| Run | Platform | Final hash (tick 3600) | Matches macOS run 1 |
| --- | --- | --- | --- |
| spec-run1 | macOS arm64, native | `9ecb915008498bd2` | – |
| spec-run2 | macOS arm64, native | `9ecb915008498bd2` | yes, all 60 |
| wasm32-node | wasm32-wasip1 under Node 22 WASI | `9ecb915008498bd2` | yes, all 60 |
| linux-x86_64 | Linux x86_64, GitHub Actions `ubuntu-latest` (`physics-bench` job) | `9ecb915008498bd2` | yes, all 60 ([CI run](https://github.com/raybello/fate/actions/runs/51929943984)) |

The wasm32 run takes p50 12.4 ms and p99 15.7 ms in Node, about
1.4x native, on one thread. Browser wasm32-unknown-unknown in headless
Chrome is not run yet: the runner needs a clock and a host, and wasip1 under Node
executes the same wasm floating-point instructions. The `physics-bench` CI job
reruns the Linux and wasm32 checks on every PR against
`crates/sim/benches/vehicles30.hashes`.

!!! warning "Found and fixed: platform maths broke determinism"
    The first wasm32 run diverged from macOS before tick 60. The cause was the
    benchmark's own code, not Rapier: the terrain used `f32::sin` and the steering
    used `f32::atan2`, and `std` takes these from the platform's maths library. They
    now come from the `libm` crate, and the workspace turns on glam's `libm` feature
    so its quaternion constructors match too. After the fix, macOS and wasm32 agree
    at every checkpoint. The rule is in [sim.md](../architecture/sim.md#determinism).

<details><summary>All 60 checkpoints (macOS run 1)</summary>

```text
60 dbe6883e5d431f43
120 451b4f83398cd904
180 4d924809ee187ca7
240 64b7490422844f1c
300 712755be7fdf5414
360 b4a73b88cb1941b4
420 ea3948cb2b55169a
480 0cbabf8728a1898f
540 8754bdfe434a5037
600 f77ddc8af1c02237
660 3a383b5ff8383e20
720 a1d37a78946f181f
780 ae59b32c2ad28c40
840 ab22b78c0fcb6bec
900 e14a85717fe4b249
960 5e0686e4d1b7b6f8
1020 435987609a77d201
1080 fc5ff03d26c49101
1140 35aa89a4a123e01d
1200 21852d72114e7c51
1260 9252e0d3358d9df8
1320 f10bf93a8aa28339
1380 42949ce1cd0f297e
1440 0d5592f7f54981ed
1500 c2b89777af186835
1560 5a6201815852ae77
1620 72399650a7fb8903
1680 e8b3dbbe97a08b37
1740 c4f8a78887731462
1800 2ae8ea39de743b8a
1860 05c6c1ee2f24690d
1920 3b1077ddc69cd7df
1980 3b2ab77648b93595
2040 d961c2165a6b474e
2100 aee19318149c09e3
2160 62d1bc4608ab56ee
2220 87957fe5fa5a905a
2280 290f2010b68f5e11
2340 7c99a5f54dfd0677
2400 4bb752e56ad401a3
2460 ee2e0a7c4586aca0
2520 8b4458a1ca066bbc
2580 5d4983c9f15dc3df
2640 bd7a9ec119252ea8
2700 60839094c8dac578
2760 cb4d80ba848ad060
2820 12cb357b06417691
2880 1489f45f8812c168
2940 fe44d3a618a81119
3000 71e8bfa3eecee687
3060 3c15bd11516d1fa2
3120 915d5980d90d4d47
3180 545dee365111c7c4
3240 5413651932e14101
3300 36ac4eae92b2879a
3360 c9a5f0bdf83f2d7a
3420 9fdd80518f1bb114
3480 e04acb98bee581e9
3540 bb033effd03e0665
3600 9ecb915008498bd2
```

</details>

## Tuning experiments

Each experiment is a full 3,600-tick run with one change from the spec
configuration, on the same machine. "Diagnostic" rows change the scene itself.
They are not candidates for the benchmark; they only measure what a part of the
scene costs.

| Run | Change | p50 ms | p95 ms | p99 ms | Max drift | Drift violations | Fastest body | NaN / tunnel |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `spec-run1` | Spec configuration (4 pipeline substeps × 1 iteration) | 9.09 | 11.47 | 12.36 | 38.8 cm | 240,956 | 21.7 m/s | 0 / 0 |
| `substeps2` | 2 substeps | 4.15 | 4.57 | 4.90 | 27.0 cm | 474,153 | 13.7 m/s | 0 / 0 |
| `substeps6` | 6 substeps | 11.59 | 14.01 | 14.88 | 15.2 cm | 17,442 | 21.2 m/s | 0 / 0 |
| `internal` | Rapier internal substeps (1 pipeline step, 4 iterations) | 8.57 | 12.19 | 12.90 | 72.7 cm | 292,570 | 35.9 m/s | 0 / 0 |
| `iters2` | 2 solver iterations per substep | 10.38 | 12.23 | 12.71 | 14.3 cm | 1,831 | 28.6 m/s | 0 / 0 |
| `multibody` | Multibody (reduced-coordinate) suspension chain | 19.45 | 21.48 | 22.31 | 6.9 cm | 244 | 19.6 m/s | 0 / 0 |
| `hub1` | Hub inertia × 1 | 7.77 | 9.84 | 10.45 | 18.6 cm | 229,322 | 19.5 m/s | 0 / 0 |
| `hub8` | Hub inertia × 8 | 8.32 | 10.18 | 10.87 | 24.0 cm | 240,091 | 22.3 m/s | 0 / 0 |
| `diag-ballwheels` | Diagnostic: ball wheels instead of cylinders | 6.76 | 8.41 | 9.08 | 21.0 cm | 233,250 | 20.7 m/s | 0 / 0 |
| `diag-nocargo` | Diagnostic: no cargo | 6.43 | 8.00 | 8.29 | 37.7 cm | 205,486 | 20.6 m/s | 0 / 0 |
| `diag-heightfield` | Diagnostic: heightfield chunks instead of trimesh | 8.45 | 10.76 | 11.61 | 25.3 cm | 239,676 | 20.5 m/s | 0 / 0 |

![Step time percentiles per configuration](../assets/img/physics-bench-percentiles.svg)

Findings:

- **Substeps cost about linearly.** At 2 substeps p99 is 4.9 ms, but drift violations double (474,153) and the cars are slower (top speed 13.7 m/s against 21.7). 6 substeps cut drift violations 14x and cost 27% more at p50. The 06a stability rule of 4 or more substeps holds up.
- **Rapier's internal substeps are not cheaper here.** They run collision detection once per tick, yet p50 is 8.57 ms (spec: 9.09), p99 is 12.9 ms, and drift is worst (73 cm). The solver dominates the cost, and with stale contacts the joints converge worse.
- **Joint drift is a convergence problem in the impulse solver.** With 1 iteration per substep, the light hubs (12 kg) carrying drive and steering torque between the 15 kg arms and 25 kg wheels drift the most, and crashes add more. A second iteration cuts drift violations 132x (240,956 to 1,831) for +14% p50. The multibody chain removes suspension drift entirely (244 violations left, from panels during crashes) but costs 2.1x. Neither fits the budget as it stands.
- **Hub inertia scale barely matters** between 1 and 8 (p50 7.77 and 8.32 ms, against 9.09).
- **Cylinder wheels cost about 2.3 ms at p50** compared with balls, and **cargo costs about 2.7 ms**. Heightfield terrain is not faster than trimesh chunks (p50 8.45 ms).
- **No joint broke in any run, not even at 160 km/h.** The 06a thresholds (6,000 to 15,000 N·s) are per-substep impulses. A panel stopping from 44 m/s needs only about $25 \cdot 44 \approx 1{,}100$ N·s in total, spread over several substeps. The thresholds need re-tuning against measured peak impulses in FATE-22.

## Cost centres and proposed fixes

Profiled with macOS `sample` on the spec configuration: 12 s, about 8,800 samples, one thread.

| Rank | Cost centre | Share of step | Main functions |
| --- | --- | --- | --- |
| 1 | Narrow phase (contact generation) | ~36% | `narrow_phase::process_pair`, GJK/EPA, `Cylinder::support_point`, polygonal feature contacts, trimesh BVH traversal |
| 2 | Joint constraint solve | ~19% | `JointConstraint::solve`, `JointConstraintHelper::finalize` |
| 3 | Contact solve and integration | ~18% | `ContactWithTwistFriction`, `staged_island_solver`, `pose_errors` |
| 4 | Broad phase and BVH refit | ~12% | `bvh_refit`, `BroadPhaseBvh::update` |

The narrow phase and broad phase run 4 times per tick, because each substep is a
full pipeline step.

Proposed fixes, for FATE-15 and the optimisation queue:

1. **Narrow phase:**
    - Replace the rigid cylinder-on-mesh wheel contact with the FATE-25 tyre model (ray or shape cast per wheel, forces at the contact patch). The design plan already calls for this, and the ball-wheel diagnostic bounds the saving at about 2.3 ms p50.
    - Weld settled cargo to the bed (design plan, "Settling"). That removes most cargo contacts, about 2.7 ms p50.
    - Only build terrain colliders near vehicles (design plan); here all 1,024 chunks are live.
2. **Joint solve:** merge the 12 fixed-jointed parts per pickup (panels, internals, bed, mount) into compound colliders on the frame while they are intact, and split a part into its own body only when its health says it breaks. That removes about 360 joints and 360 bodies across the scene. It is also what would let the solver afford 2 iterations, which is what fixes drift.
3. **Contact and island solve:** physics LOD tiers from the design plan (tier 2 beyond 150 m is chassis plus raycast wheels). Server-side, rapier's `parallel` feature can split islands across cores; that is outside the one-core budget but available.
4. **Joint drift** (stability, not speed): either 2 solver iterations or a multibody suspension chain. Both cost more than the budget allows until fixes 1 and 2 land.

## Reproducing

```sh
# Spec run (writes the JSON report the charts read)
cargo run -p fate-sim --release --example vehicles30 -- --label spec-run1 --out bench-results/rapier-macos-aarch64.json
# Variants: --substeps N, --solver-iters N, --internal-substeps, --multibody, --hub-inertia X,
#           diagnostics --ball-wheels, --cargo-per-bed N, --heightfield
cargo bench -p fate-sim --bench vehicles30
# wasm32 determinism (Node's WASI)
rustup target add wasm32-wasip1
cargo build -p fate-sim --release --example vehicles30 --target wasm32-wasip1
node crates/tools/scripts/run_wasi.mjs target/wasm32-wasip1/release/examples/vehicles30.wasm bench-results -- --no-impact --out /out/rapier-wasm32-node.json
# Linux x86_64 determinism without CI (emulated, so ignore its timings)
docker run --rm --platform linux/amd64 -v "$PWD":/src:ro -v "$PWD/bench-results":/out -w /src rust:1.100.1-slim \
  bash -c 'CARGO_TARGET_DIR=/tmp/t cargo build --release -p fate-sim --example vehicles30 && /tmp/t/release/examples/vehicles30 --no-impact --out /out/rapier-linux-x86_64.json'
python3 crates/tools/scripts/plot_physics_bench.py bench-results docs/assets/img
```

`bench-results/` is gitignored. The JSON reports belong to CI artefacts once the
bench job exists (FATE-9 and FATE-20).
