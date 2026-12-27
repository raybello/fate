# Physics benchmark: `bench.vehicles30` on Rapier and Jolt

FATE-13. This page answers the project's biggest technical risk: can Rapier step 30
part-level vehicles, 300 cargo items and terrain at 60 Hz with 4 substeps in under
8 ms on one core, stably and deterministically? The scene is spec 06a §4. Jolt
(FATE-14) runs the same scene: see [Jolt comparison](#jolt-comparison-fate-14).

## Verdict

!!! success "Superseded: FATE-101 meets the target"
    This verdict is the FATE-13 baseline. After [the FATE-101 optimisation](#optimisation-fate-101), `bench.vehicles30` runs at p99 5.40 ms on the M1 Pro, 7.14 ms on wasm32 and 3.54 ms on the CI runner, with 2.44 cm max joint drift. The perf job enforces the 8 ms budget on every PR.

!!! failure "FATE-13 baseline: budget missed, p99 10.90 ms against 8 ms on one Apple M1 Pro core"
    - **Step time:** p50 8.11 ms, p95 10.25 ms, p99 10.90 ms. The criterion single-tick mean is 8.05 ms.
    - **Joint drift fails:** max 25.5 cm, with 221,440 joint-ticks above 2 cm.
    - **Passes:**
        - No NaN, no body above 120 m/s, no wheel tunnelling in the 3,600-tick run.
        - The 160 km/h impact into a 1 m step stays finite. The fastest body peaks at 50.5 m/s.
        - Determinism holds: two macOS arm64 runs, wasm32 and Linux x86_64 give identical hashes at all 60 checkpoints.

p99 is 36% over budget. The cost follows how bunched up the pickups are.
Ticks 100 to 1,200, while all 30 are still near the spawn grid and touching each
other, average 9.2 ms. After tick 1,800, once they have spread out, the
average is 7.4 ms (see the time series below). The FATE-12 wrapper's own cost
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
\omega_{\text{target}} = -\frac{\text{throttle}\cdot V_{\max}}{r_{\text{wheel}}},\qquad V_{\max} = 15\ \text{m/s},\quad \tau_{\max} = 600\ \text{N}\cdot\text{m per wheel}
$$

Inputs are quantised to `fate_core::InputFrame` (i8 axes) exactly as replays store them, one frame per pickup. `Scene::script` produces them and `Scene::apply` applies them, so `fate-sim-run --scenario bench.vehicles30`, the example runner and replays all produce the same hashes. Braking sets $\omega_{\text{target}} = 0$ with $\tau_{\max} = 2{,}500$ N·m. Steering is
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
| Step time p50 | 8.11 ms | – |  |
| Step time p95 | 10.25 ms | – |  |
| Step time p99 | 10.90 ms | < 8 ms | ❌ fail |
| Step time max / mean | 15.6 / 8.12 ms | – |  |
| Criterion, one tick after 120 ticks | 8.05 ms (95% CI 7.92 to 8.17) | < 8 ms | ❌ fail |
| Peak RSS (sampled every 600 ticks) | 32 MB | ≤ 1,024 MB | ✅ pass |
| NaN body-ticks | 0 | 0 | ✅ pass |
| Bodies above 120 m/s | 0 (fastest 20.2 m/s) | 0 | ✅ pass |
| Joint drift | max 25.5 cm, 221,440 joint-ticks > 2 cm | ≤ 2 cm | ❌ fail |
| Wheel tunnelling | 0 | 0 | ✅ pass |
| Joints broken | 0 | – |  |
| 160 km/h into a 1 m step | 44.7 m/s before impact; no NaN, fastest body 50.5 m/s, 0 joints broken, drift up to 48 cm | no blow-up | ✅ pass |
| Cross-platform hashes | identical (table below) | identical | ✅ pass |

Run-to-run spread: the repeat run (`spec-run2`, identical hashes) measured p50 8.21 ms and p99 10.95 ms. Across the uncontended runs of the spec configuration during development, p99 ranged from 10.0 to 12.4 ms. Earlier runs used preliminary input scripts, so their trajectories differ, and how much the pickups bunch up decides the cost. These are single-machine numbers on a shared developer laptop.

On CI, the `physics-bench` job on GitHub's `ubuntu-latest` runner (AMD EPYC 9V74, shared) records its own timings in the `physics-bench` artefact. Shared runners are noisy (06a §7), so they are reported but not gated.

![Step time per tick](../assets/img/physics-bench-timeseries.svg)

![Top-down trace](../assets/img/physics-bench-trace.svg)

### Determinism hashes

`state_hash` every 60 ticks. All 60 checkpoints match between the runs listed.

| Run | Platform | Final hash (tick 3600) | Matches macOS run 1 |
| --- | --- | --- | --- |
| spec-run1 | macOS arm64, native | `8dae00b4cc1a2aa7` | – |
| spec-run2 | macOS arm64, native | `8dae00b4cc1a2aa7` | yes, all 60 |
| wasm32-node | wasm32-wasip1 under Node 22 WASI | `8dae00b4cc1a2aa7` | yes, all 60 |
| linux-x86_64 | Linux x86_64, GitHub Actions `ubuntu-latest` (`physics-bench` job) | `8dae00b4cc1a2aa7` | checked by the `physics-bench` CI job on every PR |

The wasm32 run takes p50 12.1 ms and p99 15.1 ms in Node, about
1.5x native, on one thread. Browser wasm32-unknown-unknown in headless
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
60 888acb05c4d0557e
120 c0aa2a2acb8a568e
180 ded0823ee4e1883d
240 9c8851cd5706008b
300 32d8e167c37caeb5
360 1fc77c6a9c7d3242
420 e172431a22c69e8e
480 061799e42692c1f7
540 0765ac390150bbd2
600 10992c69aa45d5fa
660 8d15ba292266255e
720 91ccbb5edfc9139e
780 638b5ec1493780e2
840 56064dab19070095
900 592e305f8270a5bd
960 918a12187a41efd0
1020 9f20ba1b74fef5d7
1080 2f61131643095afb
1140 65aa74b505cadde5
1200 51abc9b6558842b1
1260 588d12d5457812ee
1320 ef4ff2e48e6533de
1380 a6ec27e886966683
1440 45287a9b212f707f
1500 6ccce31bc23fac23
1560 c75f69ae043984f5
1620 ad4e1f88abc4314d
1680 bfcc472844feacaf
1740 dc35fc29787e1eeb
1800 8a94db1573a860aa
1860 2c190cd18c2d64fd
1920 95319f253b215387
1980 b826300f55ee4246
2040 ea9a589c1dff1f7d
2100 3e058aa61ed85ad4
2160 ae75271354c0e119
2220 c8cf6e21f7dcfbaf
2280 f2fcd1527225f8e1
2340 1c8f7c0944cc4074
2400 ccb6e5aef8d72112
2460 0cc40e0f49efa2db
2520 0b9d6f34cf5da0d7
2580 6e9d66cc56f6870f
2640 ed159c9c0fec1081
2700 ded32bb7964a9e15
2760 18ad588370707d3d
2820 5ea8f0007f05e7c0
2880 73b9994b8738676a
2940 7e2e0a806fa70cb0
3000 e6f162ad966542c7
3060 71d6a518c120125e
3120 0d9aeb981560a504
3180 8cfc3eb8eb5bfd10
3240 7f87822c0a125027
3300 cf36b3dcc0011a95
3360 ac511b5e241036e2
3420 883030ab70135d4f
3480 42812b185a43e89b
3540 24efadf31ddecf16
3600 8dae00b4cc1a2aa7
```

</details>

## Tuning experiments

Each experiment is a full 3,600-tick run with one change from the spec
configuration, on the same machine. "Diagnostic" rows change the scene itself.
They are not candidates for the benchmark; they only measure what a part of the
scene costs.

| Run | Change | p50 ms | p95 ms | p99 ms | Max drift | Drift violations | Fastest body | NaN / tunnel |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `spec-run1` | Spec configuration (4 pipeline substeps × 1 iteration) | 8.11 | 10.25 | 10.90 | 25.5 cm | 221,440 | 20.2 m/s | 0 / 0 |
| `substeps2` | 2 substeps | 4.27 | 4.88 | 5.30 | 27.3 cm | 468,619 | 13.5 m/s | 0 / 0 |
| `substeps6` | 6 substeps | 11.81 | 14.78 | 15.84 | 17.3 cm | 16,543 | 18.5 m/s | 0 / 0 |
| `internal` | Rapier internal substeps (1 pipeline step, 4 iterations) | 8.71 | 12.48 | 13.05 | 84.5 cm | 300,168 | 40.1 m/s | 0 / 0 |
| `iters2` | 2 solver iterations per substep | 10.75 | 12.82 | 13.90 | 14.1 cm | 1,642 | 20.6 m/s | 0 / 0 |
| `multibody` | Multibody (reduced-coordinate) suspension chain | 19.94 | 21.79 | 22.76 | 6.2 cm | 248 | 18.1 m/s | 0 / 0 |
| `hub1` | Hub inertia × 1 | 7.92 | 9.92 | 10.81 | 20.9 cm | 225,193 | 19.7 m/s | 0 / 0 |
| `hub8` | Hub inertia × 8 | 8.08 | 10.18 | 10.79 | 25.5 cm | 253,785 | 19.2 m/s | 0 / 0 |
| `diag-ballwheels` | Diagnostic: ball wheels instead of cylinders | 6.78 | 8.13 | 8.85 | 19.0 cm | 224,028 | 16.2 m/s | 0 / 0 |
| `diag-nocargo` | Diagnostic: no cargo | 6.24 | 7.87 | 8.21 | 21.0 cm | 204,187 | 19.8 m/s | 0 / 0 |
| `diag-heightfield` | Diagnostic: heightfield chunks instead of trimesh | 7.92 | 10.14 | 10.82 | 18.9 cm | 236,906 | 21.6 m/s | 0 / 0 |

![Step time percentiles per configuration](../assets/img/physics-bench-percentiles.svg)

Findings:

- **Substeps cost about linearly.** At 2 substeps p99 is 5.3 ms, but drift violations double (468,619) and the cars are slower (top speed 13.5 m/s against 20.2). 6 substeps cut drift violations 13x and cost 46% more at p50. The 06a stability rule of 4 or more substeps holds up.
- **Rapier's internal substeps are not cheaper here.** They run collision detection once per tick, yet p50 is 8.71 ms (spec: 8.11), p99 is 13.1 ms, and drift is worst (84 cm). The solver dominates the cost, and with stale contacts the joints converge worse.
- **Joint drift is a convergence problem in the impulse solver.** With 1 iteration per substep, the light hubs (12 kg) carrying drive and steering torque between the 15 kg arms and 25 kg wheels drift the most, and crashes add more. A second iteration cuts drift violations 135x (221,440 to 1,642) for +33% p50. The multibody chain removes suspension drift entirely (248 violations left, from panels during crashes) but costs 2.5x. Neither fits the budget as it stands.
- **Hub inertia scale barely matters** between 1 and 8 (p50 7.92 and 8.08 ms, against 8.11).
- **Cylinder wheels cost about 1.3 ms at p50** compared with balls, and **cargo costs about 1.9 ms**. Heightfield terrain is not faster than trimesh chunks (p50 7.92 ms).
- **No joint broke in any run, not even at 160 km/h.** The 06a thresholds (6,000 to 15,000 N·s) are per-substep impulses. A panel stopping from 44 m/s needs only about $25 \cdot 44 \approx 1{,}100$ N·s in total, spread over several substeps. The thresholds need re-tuning against measured peak impulses in FATE-22.

## Cost centres and proposed fixes

This section is the brief for the Rapier optimisation pass. Every item names the
collision pairs, shapes or solver settings involved and what the measurements here
predict.

### Profile

Measured with macOS `sample` on the spec configuration: 12 s, about 8,800 samples, one thread.

| Rank | Cost centre | Share of step | Main functions |
| --- | --- | --- | --- |
| 1 | Narrow phase (contact generation) | ~36% | `narrow_phase::process_pair`, GJK/EPA, `Cylinder::support_point`, polygonal feature contacts, trimesh BVH traversal |
| 2 | Joint constraint solve | ~19% | `JointConstraint::solve`, `JointConstraintHelper::finalize` |
| 3 | Contact solve and integration | ~18% | `ContactWithTwistFriction`, `staged_island_solver`, `pose_errors` |
| 4 | Broad phase and BVH refit | ~12% | `bvh_refit`, `BroadPhaseBvh::update` |

The narrow phase and broad phase run 4 times per tick, because each substep is a
full pipeline step (`RapierOptions::internal_substeps = false`).

### Contact-pair census

From `cargo run -p fate-sim --release --example vehicles30_pairs`: the average
pairs in the narrow phase, sampled every 60 ticks over the first 30 s. "Touching"
means the pair has an active contact.

| Pair | Narrow-phase pairs | Touching | Contact points |
| --- | --- | --- | --- |
| cargo × chassis box (bed tub, frame, panels) | 1,046 | 303 | 1,217 |
| chassis box × chassis box | 654 | 12 | 79 |
| cargo × cargo | 365 | 122 | 505 |
| chassis box × terrain trimesh | 289 | 4 | 22 |
| cargo × terrain trimesh | 217 | 14 | 113 |
| wheel cylinder × terrain trimesh | 127 | 112 | 598 |
| cargo × wheel, cargo × ramp, chassis × ramp, wheel × ramp | 38 | 3 | 19 |
| **Total** | **≈2,740** | **≈570** | **≈2,550** |

Three things stand out:

- **Cargo dominates contacts.** Cargo accounts for 1,835 of the 2,553 contact points (72%), all from boxes resting in moving beds.
- **Most pairs are wasted.** About 1,160 of the 2,740 pairs never touch: intra-vehicle box pairs (654 pairs, 12 touching) and attached parts near terrain chunks (289 pairs, 4 touching).
- **Wheels are a small number of very expensive pairs.** The 112 touching wheel-terrain pairs average 5 points each, every point found by GJK/EPA against individual triangles.

### Proposed changes, in expected order of payoff

1. **Weld settled cargo to the bed** (design plan, "Cargo › Settling"). Once a box has been still relative to its bed for 0.5 s, replace its contacts with a temporary fixed joint, or a compound collider on the bed. Release it on an impact or tilt threshold.
    - *Removes:* most of the cargo × chassis and cargo × cargo pairs (about 1,700 contact points).
    - *Measured bound:* the no-cargo diagnostic is 1.9 ms faster at p50 and 2.7 ms at p99.
2. **Filter pairs that cannot matter:**
    - *Same-vehicle box pairs:* filter them with a `PhysicsHooks::filter_contact_pair` keyed on a vehicle id in the body's `user` field, or with option 3. Rapier only skips contacts for directly jointed pairs, so hood × door, door × roof, bed × door and mount × roof are all live pairs today.
    - *Attached panels and the mount:* drop TERRAIN from their `CollisionGroups::filter` while attached. The frame, bed and wheels meet the ground first. Restore it when the joint breaks (the `JointBroken` event).
    - *Welded cargo:* drop TERRAIN for welded cargo too.
    - Together these remove about 500 narrow-phase pairs, plus broad-phase churn.
3. **Merge intact fixed parts into the frame body.** The 6 panels, 4 internals, bed and mount become compound colliders on the frame while healthy, and a part is split into its own body and joint only when damage breaks it.
    - *Removes:* 12 bodies and 12 joints per pickup (360 of each scene-wide, 36% of all joints), and all intra-vehicle pairs.
    - This is also what makes a second solver iteration affordable (item 5).
4. **Change the wheel contact.** The FATE-25 tyre model (one ray or shape cast per wheel, forces at the contact patch) replaces 112 cylinder-on-trimesh manifolds. Before that lands, a convex-hull wheel with few faces or a capsule is worth measuring.
    - *Measured bound:* the ball-wheel diagnostic is 1.3 ms faster at p50. Ball wheels are not shippable, because they roll sideways.
5. **Solver settings, after items 1 to 3:**
    - `RapierOptions::solver_iterations = 2`: 135x fewer drift violations for +33% p50, measured. This is the cheapest drift fix.
    - Untested candidates (`IntegrationParameters`):
        - `num_internal_stabilization_iterations` 2, which corrects position error without full velocity iterations.
        - `warmstart_coefficient` near 1.
        - `joint_softness` lower than the default 10⁶ Hz, to trade stiffness for convergence on the light hubs.
    - Keep 4 full-pipeline substeps. Internal substeps were not cheaper and drifted most.
    - The multibody suspension fixes suspension drift but costs 2.5x; only reconsider it once items 1 to 3 have freed the budget.
6. **Terrain colliders only near vehicles** (design plan). All 1,024 chunks are live here; broad-phase refit is about 12%.

Items 1 to 3 are assembly, damage and cargo changes, which belong to FATE-22, FATE-31 and FATE-32. Item 4 is FATE-25. Items 5 and 6 are engine configuration.

## Jolt comparison (FATE-14)

The same `bench.vehicles30` scene, inputs, probes and harness, run through `JoltWorld`
(feature `jolt`): Jolt 5.7.0 through
[`joltphysics-rs`](https://crates.io/crates/joltphysics-rs) 0.3.3. The bindings build
Jolt from vendored C++ with the `cc` crate; the build uses
`cross-platform-deterministic` and no worker threads (one core).

!!! info "Summary for FATE-15"
    - **Speed:** Jolt is not faster. p99 is 10.01 ms against Rapier's 10.63 ms (6% lower), but p50 is 8.67 against 7.94 ms and the criterion tick is 8.94 against 8.24 ms. Both miss 8 ms. The FATE-15 rule needs 30% faster at p99.
    - **Stability:** Jolt is clearly more stable at its default settings: 56 drift violations (max 3.7 cm) against Rapier's 221,440. Jolt spends 10 velocity and 2 position iterations per collision step; Rapier spends 1. At Rapier's effort (1 + 1), Jolt is faster (p50 5.29 ms) but drifts too (29,600 violations) and the pickups barely drive. At 4 + 1 iterations it **exploded**.
    - **Browser:** Jolt does not build for `wasm32-unknown-unknown`, the web client's target. Running Jolt in the browser means a separate Emscripten toolchain or JoltPhysics.js, either of which breaks the "same simulation crates everywhere" architecture.
    - **Recommendation:** keep Rapier. The ADR is FATE-15's call. Jolt's stability says the drift is a solver-effort problem rather than a modelling one, and Rapier's 2-iteration run (FATE-101's starting point) already cuts drift violations 135x. Jolt cannot run in the web client, which outweighs its stability edge. Keep the `jolt` feature and its optional CI job as a reference while FATE-101 works on Rapier.

### Side by side

Same machine and session (Apple M1 Pro, one thread, macOS 26.6.2, load 4 to 5), spec
configuration for both, 3,600 ticks, seed 1.

| Metric | Rapier 0.36 | Jolt 5.7 | Target |
| --- | --- | --- | --- |
| Step time p50 | 7.94 ms | 8.67 ms | – |
| Step time p95 | 9.99 ms | 9.66 ms | – |
| Step time p99 | 10.63 ms ❌ | 10.01 ms ❌ | < 8 ms |
| Step time max | 11.5 ms | 15.2 ms | – |
| Criterion, one tick | 8.24 ms (95% CI 8.09 to 8.42) | 8.94 ms (95% CI 8.83 to 9.06) | < 8 ms |
| Peak RSS | 34 MB | 59 MB | ≤ 1,024 MB |
| NaN body-ticks | 0 | 0 | 0 |
| Bodies above 120 m/s | 0 (fastest 20.2 m/s) | 0 (fastest 16.9 m/s) | 0 |
| Joint drift | max 25.5 cm, 221,440 joint-ticks > 2 cm ❌ | max 3.7 cm, 56 joint-ticks > 2 cm ❌ | ≤ 2 cm |
| Wheel tunnelling | 0 | 0 | 0 |
| 160 km/h into a 1 m step | pass; fastest body 50.5 m/s, drift up to 48 cm | pass; fastest body 45.6 m/s, drift up to 3 cm | no blow-up |
| Determinism, macOS arm64 ×2 | identical | identical | identical |
| Determinism, Linux x86_64 (CI) | identical (`physics-bench`) | identical: `physics-bench-jolt` matched all 60 checkpoints of `vehicles30-jolt.hashes` ([CI run](https://github.com/raybello/fate/actions/runs/51944793695)) | identical |
| wasm32 build for the browser client | yes; identical hashes | **no** (see below) | yes |
| Cold build of the backend | rapier3d is part of the normal build | +22.6 s wall (83 s CPU) for Jolt's C++ | – |
| Binary size (runner) | 3.2 MB | 5.1 MB (+1.9 MB) | – |
| Backend code | `rapier_world.rs`, 760 lines | `jolt_world.rs`, 945 lines (about 75 lines of `unsafe` FFI, for state bytes and solver settings) | – |

![Rapier vs Jolt step time per tick](../assets/img/physics-bench-rapier-vs-jolt.svg)

### Jolt tuning experiments

| Run | Change | p50 ms | p95 ms | p99 ms | Max drift | Drift violations | Fastest body | NaN / broken |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `jolt-spec-run1` | Jolt defaults: 4 collision steps, 10 velocity + 2 position iterations | 8.67 | 9.66 | 10.01 | 3.7 cm | 56 | 16.9 m/s | 0 / 0 |
| `jolt-v4p1` | 4 velocity + 1 position iterations | 9.61 | 10.72 | 26.12 | 17527.2 cm | 54,059 | 10000.0 m/s | 41,457 / 12 |
| `jolt-v2p1` | 2 velocity + 1 position iterations | 6.26 | 10.25 | 23.04 | 12.7 cm | 44,774 | 15.6 m/s | 0 / 0 |
| `jolt-v1p1` | 1 velocity + 1 position iteration (Rapier's effort) | 5.29 | 5.92 | 7.27 | 9.5 cm | 29,600 | 5.3 m/s | 0 / 0 |
| `jolt-substeps1` | 1 collision step | 2.37 | 2.72 | 5.55 | 10.4 cm | 142,269 | 7.7 m/s | 0 / 0 |
| `jolt-substeps2` | 2 collision steps | 4.84 | 6.07 | 10.35 | 15.5 cm | 69,121 | 15.9 m/s | 0 / 0 |
| `jolt-substeps6` | 6 collision steps | 12.36 | 14.10 | 14.48 | 4.0 cm | 7 | 19.6 m/s | 0 / 0 |
| `jolt-hub1` | Hub inertia × 1 | 8.51 | 9.57 | 9.90 | 4.8 cm | 330 | 17.1 m/s | 0 / 0 |
| `jolt-diag-ballwheels` | Diagnostic: ball wheels | 8.01 | 8.49 | 8.76 | 5.3 cm | 107 | 18.0 m/s | 0 / 0 |
| `jolt-diag-nocargo` | Diagnostic: no cargo | 4.93 | 5.94 | 6.17 | 11.6 cm | 76 | 18.4 m/s | 0 / 0 |

![Jolt step time percentiles per configuration](../assets/img/physics-bench-jolt-percentiles.svg)

Findings:

- **Jolt's stability comes from solver effort.** At its defaults it is the only configuration on either engine that nearly meets the 2 cm drift rule. Reducing iterations brings its cost below Rapier's and its drift up to Rapier's level.
- **The 4 + 1 iteration run blew up.** It has 41,457 NaN body-ticks, bodies hit the 10⁴ m/s speed clamp and 12 joints broke. The 2 + 1 run has p99 spikes of 23 ms. Jolt is not stable at every setting, and these jointed vehicles are sensitive to it.
- **Cargo dominates on Jolt too.** Without cargo, Jolt runs p50 4.93 ms and p99 6.17 ms, which is under budget. That puts the cargo weld (item 1 of the Rapier brief) first for either engine.
- **Ball wheels help Jolt less than Rapier:** −0.7 ms at p50 (8.01 ms), against −1.3 ms on Rapier. Jolt's cylinder-against-mesh contacts cost less.
- **Collision steps scale linearly**, as on Rapier. At 2 steps the cost is p50 4.84 ms but drift violations jump to 69,121.
- **No crashes or panics.** One bug was in my own wrapper: rebuilding the world mid-flush replayed operations that Jolt had not run yet. It is fixed and covered by the snapshot tests.

### wasm feasibility: no

The web client is `wasm32-unknown-unknown` with wasm-bindgen (FATE-17), and Jolt does not
build for it:

- **The target itself:** `cargo build -p fate-sim --features jolt --target wasm32-unknown-unknown` fails in Jolt's own headers: `Core.h:270: error: Unsupported CPU architecture`, `Core.h:477: error: Unknown platform` and `Core.h:518: fatal error: 'string.h' file not found`. Jolt only recognises wasm through Emscripten or WASI, and that target has no C or C++ standard library.
- **Emscripten:** `wasm32-unknown-emscripten`, with emsdk 3.1.38 installed on the dev machine, also fails. `joltphysics-sys` bundles bindings for 64-bit targets only, so a 32-bit wasm target regenerates them with its own header parser. That parser ignores the Emscripten sysroot, so the bindings never get as far as compiling Jolt.

Routes, and their cost:

1. **Fork the bindings for 32-bit plus a sysroot, and build the whole client for `wasm32-unknown-emscripten`.** This leaves the wasm-bindgen toolchain the client uses (FATE-17) and needs an Emscripten-matched Rust build. Several days, plus a second web toolchain to maintain.
2. **JoltPhysics.js in the browser, driven from Rust through `js-sys`.** Every body transform crosses the wasm boundary every tick, which is the cost the design plan rejected three.js for. Client prediction would also need JoltPhysics.js built in cross-platform-deterministic mode, from the same Jolt version, to match native servers bit for bit. That is not the published build.
3. **Jolt on the servers only, another engine in the browser.** This rules out bit-identical client prediction.

### Determinism

- **macOS:** two runs on macOS arm64 give identical hashes at all 60 checkpoints. `vehicles30-jolt.hashes` holds them. FATE-114 re-recorded the file for the current scene, after fixing the collider-less inertia ([sim](../architecture/sim.md#collider-less-bodies-fate-114)).
- **Linux:** the `physics-bench-jolt` job in `jolt.yml` (weekly and on demand since FATE-15; on every PR before that) checks Linux x86_64 against that file. Its first run matched all 60 checkpoints, so Jolt's cross-platform-deterministic mode holds between arm64 and x86_64 for this scene.
- **Hash values:** Jolt's hashes differ from Rapier's, as expected for a different engine. Each engine is checked only against its own golden file.

## Optimisation (FATE-101)

!!! success "Targets met: p99 5.40 ms on M1 Pro, 7.14 ms on wasm32, max joint drift 2.44 cm"
    - **Step time (M1 Pro, 3,600 ticks, 1 core):** p50 **4.62 ms** (was 8.11 ms, −43%), p95 **5.13 ms** (was 10.25 ms, −50%), p99 **5.40 ms** (was 10.90 ms, −50%), max **7.75 ms**.
    - **Step time (wasm32 Node, 3,600 ticks, 1 core):** p50 **6.11 ms** (was 12.1 ms, −50%), p99 **7.14 ms** (was 15.1 ms, −53%).
    - **Joint drift:** max **2.44 cm** (was 25.5 cm, −90.4%) against the 5 cm target, with **6** joint-ticks > 2 cm out of 1,080,000 (was 221,440, a **36,900×** reduction).
    - **Contact pairs:** 1,145 narrow-phase pairs / 983 active contact points (was 2,736 / 2,553, −58% pairs, −61% points).
    - **Scene preserved:** 30 vehicles, 300 cargo boxes, 1,024 terrain trimesh chunks + 20 ramps, cylinder wheels, 60 Hz with 4 substeps.
    - **Determinism:** macOS arm64, wasm32-wasip1 (Node 22), and Linux x86_64 produce identical hashes at all 60 checkpoints (final hash `70ad1a756da1e489`).
    - **Budget enforced:** `bench_vehicles30_p99_ms = 8.0` is re-enabled in `perf-budgets.toml`.

### Changes and measured payoff

Each step was measured on `bench.vehicles30` on one Apple M1 Pro core (3,600 ticks unless noted):

| Step | Change | p50 ms | p99 ms | Max drift | Drift > 2 cm | Notes |
| --- | --- | --- | --- | --- | --- | --- |
| Baseline | FATE-13 spec (25 bodies/pickup, 4×1 substeps, no warmstart) | 7.92 | 10.57 | 25.48 cm | 221,440 | 1,051 bodies, 990 joints, 2,736 pairs |
| 1. Joint warmstart | `IntegrationParameters::warmstart_joints = true` | 8.08 | 11.20 | 19.32 cm | 249,491 | −24% max drift; needs PGS/inertia to converge |
| 2. Compound merge + panel filter | Merge intact fixed parts (6 panels, 4 internals, bed, mount) into frame; fold rear hubs into rear arms; drop `TERRAIN` from upper panels, mount and bed | 6.01 | 9.42 | 25.18 cm | 335,009 | 631 bodies (−40%), 570 joints (−42%); intra-vehicle pairs 654 → 57 |
| 3. Arm/hub inertia + parked cargo | Omit 180 hidden arm/hub colliders (removes 0.025 kg·m² sliver inertia); settle-weld resting cargo (0.5 s still → park body & transfer weight; release on >31° tilt or shock) | 5.92 | 6.58 | 4.23 cm | 21 (600t) | 184× fewer drift violations; fixed-joint cargo welds were slower (+0.7 ms) so settled crates park instead |
| 4. 2×2 substep split + conditional CCD + wrapper fast paths | Split 4 substeps into 2 outer × 2 internal; disable automatic CCD when no body sets `ccd: true`; index breakable joints and skip `ContactCollector` when unused; keep suspension mass ratios modest (~33:1, same 1,508 kg total) | 3.75 | 4.42 | 5.01 cm | 13 | Conditional CCD alone cut 2×2 cylinder-wheel cost in half (7.93 → 4.02 ms) |
| 5. Solver tuning (final) | `pgs_iterations = 6`, `stabilization_iterations = 3`, `warmstart_joints = true`, `outer_substeps = 2` | **4.62** | **5.40** | **2.44 cm** | **6** | **−50% p99, −90% max drift, 0 NaN, 0 tunnel, 160 km/h impact PASS** |

### Visuals

![FATE-101 step time percentiles](../assets/img/fate101-percentiles.svg)

![FATE-101 step time series before and after](../assets/img/fate101-timeseries.svg)

![FATE-101 narrow-phase contact pair breakdown](../assets/img/fate101-pairs.svg)

![FATE-101 max joint drift before and after](../assets/img/fate101-drift.svg)

### Contact-pair census (after FATE-101)

| Pair | Before pairs (pts) | After pairs (pts) | Change |
| --- | --- | --- | --- |
| `cargo × chassis-box` | 1,046 (1,217) | 605 (41) | −42% pairs, −97% pts |
| `chassis-box × chassis-box` | 654 (79) | 80 (44) | −88% pairs |
| `cargo × cargo` | 365 (505) | 135 (288) | −63% pairs, −43% pts |
| `chassis-box × terrain-trimesh` | 289 (22) | 49 (0) | −83% pairs |
| `cargo × terrain-trimesh` | 217 (113) | 127 (0) | −41% pairs, −100% pts |
| `wheel-cyl × terrain-trimesh` | 127 (598) | 133 (594) | unchanged (spec cylinders kept) |
| `other` (ramps / cargo × wheel) | 38 (19) | 16 (16) | −58% pairs |
| **Total** | **2,736 (2,553)** | **1,145 (983)** | **−58% pairs, −61% pts** |

### `wasm-release` profile (`opt-level = 3`)

Switching `[profile.wasm-release]` from `opt-level = "s"` to `opt-level = 3` enables LLVM SIMD128 auto-vectorisation:

| Profile | `fate_client_web.wasm` (gzip -9) | `bench.vehicles30` WASI p50 (600 ticks) | WASI p99 (600 ticks) |
| --- | --- | --- | --- |
| `opt-level = "s"` | 2.11 MB (2,209,512 B) | 9.55 ms | 11.02 ms |
| `opt-level = 3` | 2.26 MB (2,372,091 B, +7.4%) | 6.35 ms (−33.5%) | 8.39 ms (−23.9%) |

The +159 KB gzip increase leaves 17.7 MB of headroom under the 20 MB web budget while cutting wasm step time by a third with identical hashes.

## Reproducing

```sh
# Spec run (writes the JSON report the charts read)
cargo run -p fate-sim --release --example vehicles30 -- --label spec-run1 --out bench-results/rapier-macos-aarch64.json
# Variants: --substeps N, --solver-iters N, --internal-substeps, --multibody, --hub-inertia X,
#           diagnostics --ball-wheels, --cargo-per-bed N, --heightfield
cargo bench -p fate-sim --bench vehicles30
# The registered scenario (same hashes) and its golden replay
cargo run --release -p fate-tools --bin fate-sim-run -- --scenario bench.vehicles30 --report text
fate-sim-run --replay tests/golden/bench_vehicles30.fatereplay --check tests/golden/bench_vehicles30.hashes
# Contact-pair census
cargo run -p fate-sim --release --example vehicles30_pairs
# wasm32 determinism (Node's WASI)
rustup target add wasm32-wasip1
cargo build -p fate-sim --release --example vehicles30 --target wasm32-wasip1
node crates/tools/scripts/run_wasi.mjs target/wasm32-wasip1/release/examples/vehicles30.wasm bench-results -- --no-impact --out /out/rapier-wasm32-node.json
# Linux x86_64 determinism without CI (emulated, so ignore its timings)
docker run --rm --platform linux/amd64 -v "$PWD":/src:ro -v "$PWD/bench-results":/out -w /src rust:1.100.1-slim \
  bash -c 'CARGO_TARGET_DIR=/tmp/t cargo build --release -p fate-sim --example vehicles30 && /tmp/t/release/examples/vehicles30 --no-impact --out /out/rapier-linux-x86_64.json'
python3 crates/tools/scripts/plot_physics_bench.py bench-results docs/assets/img
# Jolt (FATE-14): needs a C++17 compiler
cargo run -p fate-sim --release --features jolt --example vehicles30 -- --engine jolt \
  --out bench-results/jolt-macos-aarch64.json --check crates/sim/benches/vehicles30-jolt.hashes
cargo bench -p fate-sim --features jolt --bench vehicles30
```

`bench-results/` is gitignored. The JSON reports belong to CI artefacts once the
bench job exists (FATE-9 and FATE-20).

## Launch yaw asymmetry (FATE-25, fixed in FATE-104)

!!! success "Fixed in FATE-104"
    **It was not the solver's ordering:** swapping the left and right corner
    blocks in the vehicle file flips the order in which bodies and joints are
    created and solved, but the drift keeps its sign. There were two physical
    causes, both ours.

    1. **Mass.** The art pickup had no `frame_com`, so its frame's mass sat
       at the frame hulls' centroid, and the whole pickup sat 6.5 mm left of
       the wheel centreline. On the tyre springs (FATE-113) the left wheels
       carried 52 N more at the front and 38 N more at the rear. The
       load-sensitive tyres turn that, with the toe-in, into a net side
       force. `frame_com` now moves the frame's centre of mass 12.8 mm right,
       in x only (height and length unchanged): the imbalance drops to 6.5 N
       and 5.2 N.
    2. **Drag point.** `step_drivetrain` applied drag at the frame body's
       origin, which on the art pickup sits 8.1 mm left of the centreline.
       That makes a yaw moment proportional to drag, which is why the drift
       "scaled with drive force". Drag now acts on the centreline: at the
       frame origin, minus its offset `pose_vs.x` across the vehicle.

    The yaw moment from the old drag point, with drag $D$ at speed $v$,
    lateral offset $e$, frontal area $C_dA$ and rolling coefficient $C_{rr}$:

    $$
    M = e\,D = e\left(\tfrac12 \rho\, C_dA\, v^2 + C_{rr}\, m g\right)
    $$

    Worked example, the art pickup at 90 km/h ($v = 25$ m/s, $\rho = 1.2$,
    $C_dA = 1.45$ m², $C_{rr} = 0.015$, $m = 1{,}503$ kg, $e = 8.1$ mm):
    $D = 543.8 + 221.2 = 765$ N, so $M = 0.0081 \times 765 \approx 6.2$ N·m,
    the same yaw moment as a 4 N side force on a tyre 1.5 m from the centre
    of mass, held for the whole drive.

    On the repro below (no caster, firm steering hold, trim 0), on the
    FATE-113 tyre springs:

    | | Net side force (25 s) | Drift over 500 m | Rest load, left minus right (front / rear) |
    | --- | --- | --- | --- |
    | Before | −24.6 N | −3.57 m | +51.6 N / +38.4 N |
    | **FATE-104** | **−1.7 N** | **−0.35 m** | **+6.5 N / +5.2 N** |

    ![Net tyre side force and sideways drift over a 25 s full-throttle launch, before and after FATE-104](../assets/img/fate-104/launch-trace.svg)

    The fleet trims were re-solved with `examples/vehicle_trim.rs`: the
    ambulance (was 0.00054 rad, over-correcting once drag acts on the
    centreline) and the city bus (was 0.00009) now drive straight with trim
    0; the police sedan's trim is −0.00002 rad (was −0.00003). The art
    pickup's trim is 0 (was −0.00015).

The original finding: under full-throttle launch, the art pickup carries
about 12 N more lateral tyre force on one side, with zero steering. This
yaws it about 0.3° and drifts it 2.7 m over 500 m.

Evidence (`test.pickup.straight`, M1 Pro, deterministic):

| Change | Drift over 500 m |
| --- | --- |
| Tyre model, firm steering hold (caster 0, `centred_torque_nm` 3000) | 2.69 m |
| Drive torque halved (300 N·m) | 1.48 m (it scales with drive force) |
| Rear wheels driven only / front only | 1.30 m / 0.51 m |
| Zero scrub radius; arms in the wheel plane; battery moved ±0.9 m | 2.0–15 m, not monotonic |
| Shipping: pneumatic and 3 cm caster trail, soft centred hold above 3–8 m/s | **0.18 m** |

To reproduce: in `data/vehicles/pickup_4x4_art.ron`, set `caster_trail_m: 0.0`
and `centred_torque_nm: 3000.0`. Then run
`cargo test --release -p fate-game --test pickup straight -- --nocapture`.
The per-wheel telemetry (`VehicleEntry::tires`) shows the lateral imbalance.
Results near the limit are sensitive to small mass and geometry changes; see
[Tuning vehicles](../guides/tuning-vehicles.md#the-four-acceptance-tests).

## Resolved: bimodal crash joint error (FATE-24, fixed in FATE-106)

!!! success "Fixed by the impact solver boost"
    [ADR 0005](../adr/0005-impact-solver-boost.md): extra solver iterations
    around impacts keep the crash at or under 1.4 mm across a ten-variant
    sweep, checked in CI by `crates/game/tests/crash_sweep.rs`. The text
    below records the original finding.


`test.pickup.crash`'s peak joint error is bimodal. It is either 1–3 mm or
35–80 mm, always on a rear trailing-arm pivot at the moment of impact. Which
one you get depends on small, unrelated changes: the final drive (4.1 gives
1.6 mm, 4.2 gives 45 mm), the art bed's mass (125 kg gives 1.7 mm, 150 kg
gives 52 mm), or the arm geometry. The likely cause is the order in which
the solver meets the arm's revolute constraint during the 80 km/h impulse.
Making the arm joints multibody removes it (3 mm), but it costs 0.32 ms a
step and breaks the tyre tests. That is a follow-up: arm-joint conditioning,
or a crash-specific joint error limit.

To reproduce: set `FINAL` to 4.2 in the data generator (`trans_manual5.ron`
`final_drive: 4.2`), then run
`cargo test --release -p fate-game --test pickup crash -- --nocapture`.

