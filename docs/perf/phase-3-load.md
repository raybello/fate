# Phase 3 load: 30 players on one server

FATE-66 asks whether one activity server holds 30 players at 60 Hz, and what it costs. The physics
step now needs 29% less CPU, and no golden moved. With the machine's own noise taken out, the slowest
1% of ticks went from above the 12 ms target to well below it. **The target itself is not proven yet:
that takes a quiet reference machine.**

| `server.yard30`, 30 bots, 5% packet loss | Before | After | Target (07b §12) |
| --- | --- | --- | --- |
| CPU per tick, median, lowest of nine runs | 7.9 ms | **5.1 ms** | |
| CPU per tick, p99, lowest of nine runs | 12.5 ms | **7.6 ms** | 12 ms |
| CPU per tick, slowest of 1,200, lowest of nine runs | 15.1 ms | **11.4 ms** | 16.67 ms |
| The same as a share of one core at 60 Hz | 51% | **33%** | 60% |
| Share of one core, single runs at 60 Hz on the busy machine | 64 to 71% | **46 to 56%** | 60% |
| CPU cycles for 1,200 ticks | 35.0 G | **24.9 G** (−29%) | |
| Instructions for 1,200 ticks | 88.7 G | **75.1 G** (−15%) | |
| Memory | 56 MB | 57 MB | 512 MB |

## How it was measured

On the Mac mini (Apple M1, 4 fast and 4 efficiency cores), release build, 2026-12-29. **The machine
was not quiet:** its load average was 35 to 158 on 8 cores, from CI runners and other builds. macOS
also gives no way to pin a thread to a core. So the time a tick takes on the clock says little here,
and three other measures stand in for it:

- **CPU time of the simulation thread.** It leaves out the time other processes had the core.
- **The lowest of nine runs, tick by tick.** The match is deterministic, so tick 700 does the same
  work in every run. What differs is the kind of core it got and how full the caches were.
- **Cycles and instructions of the whole process,** which repeated to within 2%.

The lowest of nine shows what the work costs on a fast core with nothing in the way. A single run on
this machine is much slower, because the other work takes the fast cores and the caches:

| One run at 60 Hz, load average about 35 to 45 | Before | After |
| --- | --- | --- |
| CPU per tick, p99 | 18.1 ms | 16.8 ms |
| Time on the clock, p99 | 27.2 ms | 24.6 ms |

A five-minute match (18,000 ticks, load average 41 to 110) took 51% of a core. Its ticks cost no
more at the end than at the start.

## What made ticks slow

95% of a tick is the physics step, and its largest part solved the joints that hold wheels,
suspension and panels on. Ticks got slower as vehicles hit each other: a hard contact gives a vehicle
three times the substeps for half a second
([ADR 0005](../adr/0005-impact-solver-boost.md)). That is part of how crashes behave, so it stays.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Mean CPU time per tick by the number of vehicles in an impact boost, before and after",
  "width": "container",
  "height": 260,
  "data": {"values": [
    {"boosted": "none (869 ticks)", "build": "before", "ms": 7.87},
    {"boosted": "none (869 ticks)", "build": "after", "ms": 5.06},
    {"boosted": "1 to 5 (255)", "build": "before", "ms": 9.82},
    {"boosted": "1 to 5 (255)", "build": "after", "ms": 6.33},
    {"boosted": "6 to 10 (76)", "build": "before", "ms": 10.59},
    {"boosted": "6 to 10 (76)", "build": "after", "ms": 6.90}
  ]},
  "mark": {"type": "bar", "tooltip": true},
  "encoding": {
    "x": {"field": "boosted", "type": "nominal", "sort": null, "title": "Vehicles in an impact boost", "axis": {"labelAngle": 0}},
    "xOffset": {"field": "build", "sort": null},
    "y": {"field": "ms", "type": "quantitative", "title": "CPU per tick, ms"},
    "color": {"field": "build", "type": "nominal", "sort": null, "title": null}
  }
}
```

## The fix: four joints at a time

Rapier solves joints one by one unless 64 of them share a colour, which 30 vehicles never reach. Its
wide solver also orders a joint's rows differently, so forcing it on would move every golden.

A patch to the vendored rapier3d keeps the rows and their order, and only solves joints that share no
body together. Each joint gets a level from its two bodies:

$$\text{level}(j) = \max\big(\text{next}(a_j),\ \text{next}(b_j)\big), \qquad
\text{next}(a_j) = \text{next}(b_j) = \text{level}(j) + 1$$

`next` starts at 0 for every body. For example, a chassis with four wheels has its hubs at levels 0,
1, 2 and 3. With 30 vehicles, each level holds 30 hubs that share nothing, so they go through the
processor four at a time.

```mermaid
flowchart LR
  rows["Joint rows,<br/>built one by one as before"] --> load["Copy into<br/>four-wide rows"]
  load --> solve["Solve passes,<br/>level by level"]
  solve --> store["Copy the impulses back<br/>for the next substep"]
  store --> rows
```

Two joints of one level touch different bodies, and two joints on one body keep their order. Every
velocity therefore goes through the same additions in the same order, and the result is the same to
the last bit. The clamp is written out as two comparisons, because processors' own minimum and
maximum instructions disagree about $-0$ and $+0$.

**Checked:** all 23 golden replays match their hashes on the Mac, without re-recording any. CI checks
them on Linux.

## Second pass: multibody dynamics, generic joints and in-place LU

After batching serial impulse joints four at a time, sampling `server.yard30` on an Apple M1 Pro
(10 cores, release build, 2026-12-29) showed that **93% of the tick was still in `physics_step`**,
with over half of all CPU time inside multibody dynamics and generic (multibody-attached) joint
solving:

- `GenericJointConstraint::solve` solved multibody internal and external joints one by one via
  dynamic `DVectorView::dot` and `axpy` (~19% of tick).
- `Multibody::update_mass_matrix`, `update_body_jacobians`, `fill_jacobians`, and
  `update_acceleration` multiplied dense $6 \times N$ Jacobians over all $N$ DoFs even though each
  link only depends on its ancestor DoFs, and allocated two `LU` factorizations plus scratch
  vectors per multibody per substep (~28% of tick).
- `JointBatches::solve` stored `im1` and `im2` redundantly per `WideRow` (432 B/row) and branched
  on `wo_bias`/`warmstart` inside the inner row loop (~16% of tick).

Four bit-identical patches to the vendored `rapier3d` address each cause in turn:

1. **Ancestor-sparse multibody dynamics & workspace reuse** (`multibody.rs`, `multibody_workspace.rs`):
   cache each link's sorted ancestor-plus-self DoF columns, exploit the block-diagonal rigid-body
   mass matrix in `update_mass_matrix` (computing `augmented_mass` and `acc_augmented_mass` in one
   sparse pass), restrict Coriolis and Jacobian updates to active columns, and reuse scratch
   vectors in `update_acceleration` / `free_velocity_energy_guard`.
2. **Four-wide SIMD `GenericJointBatches`** (`generic_joint_batch.rs`): group consecutive
   `GenericJointConstraint` rows sharing the same two bodies/multibodies into a block (gathering
   and scattering velocities once per joint), level-schedule blocks so same-level blocks are
   body-disjoint, and solve four at a time with the exact 8-way unrolled dot order of
   `nalgebra::dot`.
3. **Zero-allocation in-place `FastLu`** (`multibody.rs`): replace per-substep `nalgebra::LU::new`
   allocations with reusable contiguous LU buffers and zero-skipping triangular solves matching
   `nalgebra::LU` operation for operation.
4. **Compact `JointBatches` & branchless 4-lane gather** (`joint_batch.rs`, `generic_joint_batch.rs`):
   hoist `im1`/`im2` from `WideRow` to `JointBatch` (−22% row size, 432 B → 336 B), monomorphize
   `wo_bias`/`warmstart` outside the batch loop, and specialize full 4-lane gathers.

| `server.yard30`, 30 bots, 5% packet loss (Apple M1 Pro, 1,200 ticks) | Baseline (`fate-66-load-test`) | Pass 2 (lowest of 5) | Pass 2 (single paced 60 Hz) | Target (07b §12) |
| --- | --- | --- | --- | --- |
| CPU per tick, p50 | 5.77 ms | **4.58 ms** | **5.06 ms** | |
| CPU per tick, p99 | 9.83 ms | **6.44 ms** | **6.97 ms** | ≤ 12 ms |
| CPU per tick, max | 14.62 ms | **11.69 ms** | **11.44 ms** | ≤ 16.67 ms |
| CPU ticks over 16.67 ms | 0 (0.00%) | **0 (0.00%)** | **0 (0.00%)** | ≤ 0.1% |
| Share of one core at 60 Hz | 37.7% | **29.3%** | **31.7%** | ≤ 60% |
| Instructions for 1,200 ticks | 74.41 G | **60.07 G (−19.3%)** | | |
| Cycles for 1,200 ticks | 20.32 G | **16.68 G (−17.9%)** | | |
| Memory (peak RSS) | 58.0 MB | **58.4 MB** | **58 MB** | ≤ 512 MB |

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Instructions retired for 1,200 ticks of server.yard30 across each pass-2 commit",
  "width": "container",
  "height": 240,
  "data": {"values": [
    {"step": "0. Baseline (load-test)", "instructions_g": 74.41},
    {"step": "1. Sparse multibody", "instructions_g": 69.87},
    {"step": "2. 4-wide generic joints", "instructions_g": 63.38},
    {"step": "3. In-place FastLu", "instructions_g": 61.65},
    {"step": "4. Compact JointBatch", "instructions_g": 60.05}
  ]},
  "mark": {"type": "bar", "tooltip": true},
  "encoding": {
    "x": {"field": "step", "type": "nominal", "sort": null, "title": "Commit", "axis": {"labelAngle": -15}},
    "y": {"field": "instructions_g", "type": "quantitative", "title": "Instructions retired (G)"}
  }
}
```

**Checked:** all 23 golden replays match their hashes byte-for-byte, and `server_yard30` matches on
1, 2, and 8 Rayon threads (`RAYON_NUM_THREADS=1/2/8`).

## Activity servers at 30 bots (Quarry Rush and Scrapyard Brawl)

With the pass-2 Rapier patches merged in, both MVP activities were profiled at 30 bots for 7,200
ticks (2 minutes, unpaced release build, Apple M1 Pro, 2026-12-29): `bench.quarry.rush30` (Quarry
Rush with terrain deformation and Hollow waves) and `bench.brawl30` (Scrapyard Brawl with live
combat, destructible wreck shells, and respawns).

Both activities still exceeded the 12 ms p99 budget before pass 3, for three distinct reasons outside
the joint solver:

1. **Terrain collider scans (`crates/world/src/colliders.rs`, ~10.8% of `bench.quarry.rush30`).**
   `ColliderManager::wanted` scanned one bounding box covering all 154 focus bodies (30 vehicles × 5
   bodies + nests) against every focus body each tick (~250,000 `chunk_distance` calls), then
   `update` re-scanned `keep` and called `stale_list` three times per tick — each calling
   `input_version` (8 `BTreeMap` lookups per wanted chunk). Replacing the scan with a reusable flat
   grid over per-focus neighbourhoods and caching `world.chunk` / `input_version` once per tick cuts
   `bench.quarry.rush30` cycles by **−13.5%** and drops CPU p99 from **13.31 ms → 10.10 ms**
   (0 ticks over 16.67 ms), bit-for-bit identical.
2. **Unused `Pickup` sensor intersections (`crates/game/src/scavenge.rs`, ~24.9% of `bench.brawl30`).**
   Every broken prop and detached vehicle part spawned a `Pickup` sensor ball with default
   `CollisionGroups::ALL`, driving thousands of GJK `ConvexPolyhedron`-vs-`Ball` intersection tests
   in `NarrowPhase::compute_intersections` even though `scavenge` collects pickups by ECS distance
   and nothing reads Rapier intersection events. Setting `CollisionGroups::new(groups::SENSOR, 0)`
   eliminates those intersection pairs, cutting `bench.brawl30` cycles by **−42.3%**
   (core **89.2% → 51.2%**) with bit-identical output.
3. **Un-cleared wreck husks in Scrapyard Brawl (`crates/game/src/brawl.rs`, on `fate-62-scrapyard-brawl`).**
   Without calling `activity::clear_wrecks` in `brawl_respawn`, replaced wrecks accumulated from 30
   to 73 vehicles over 2 minutes, driving `bench.brawl30` CPU from 5.76 ms mean at tick 600 to
   30.20 ms by tick 7,200. Calling `activity::clear_wrecks(world, ticks(20.0))` (matching Quarry
   Rush's `wreck_clear_s: 20.0`) caps live vehicles at ~36 and brings `bench.brawl30` to **6.44 ms
   mean / 8.47 ms p99** (38.6% core, 0 ticks over 16.67 ms).

| Activity (30 bots, 7,200 ticks, M1 Pro) | Stage | CPU mean | Core % (≤60%) | CPU p50 | CPU p99 (≤12 ms) | CPU max | > 16.67 ms (≤0.1%) | Cycles | Peak RSS (≤512 MB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `server.yard30` (1,200 ticks) | Pass 2 (PR #246) | 4.88 ms | **29.3%** | 4.58 ms | **6.44 ms** | 11.69 ms | **0 (0.00%)** | 16.7 G | 58 MB |
| `bench.quarry.rush30` | Pre-246 (`quarry-rush.md`) | 12.37 ms | 74.2% | 11.70 ms | 17.80 ms | 48.30 ms | 199 (2.80%) | — | — |
| `bench.quarry.rush30` | With PR #246 | 8.34 ms | 50.0% | 7.98 ms | 13.31 ms | 28.68 ms | 6 (0.08%) | 172.4 G | 388 MB |
| `bench.quarry.rush30` | **Pass 3 (`colliders` + `scavenge`)** | **7.11 ms** | **42.7%** | **6.80 ms** | **10.10 ms** | **15.45 ms** | **0 (0.00%)** | **149.1 G (−13.5%)** | **434 MB** |
| `bench.brawl30` | With PR #246 | 14.86 ms | 89.2% | 12.88 ms | 34.39 ms | 42.41 ms | 2,706 (37.58%) | 283.3 G | 69 MB |
| `bench.brawl30` | + `scavenge` sensor groups | 8.53 ms | 51.2% | 7.68 ms | 20.33 ms | 31.59 ms | 175 (2.43%) | 163.4 G (−42.3%) | 88 MB |
| `bench.brawl30` | **+ `clear_wrecks(20 s)`** | **6.44 ms** | **38.6%** | **6.46 ms** | **8.47 ms** | **13.22 ms** | **0 (0.00%)** | **124.4 G (−56.1%)** | **77 MB** |

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "30-bot activity server CPU tick p99 before and after pass 3 against the 12 ms budget",
  "width": "container",
  "height": 260,
  "layer": [
    {
      "data": {"values": [
        {"activity": "server.yard30", "stage": "Before pass 3", "p99_ms": 6.44},
        {"activity": "server.yard30", "stage": "After pass 3", "p99_ms": 6.44},
        {"activity": "bench.quarry.rush30", "stage": "Before pass 3", "p99_ms": 13.31},
        {"activity": "bench.quarry.rush30", "stage": "After pass 3", "p99_ms": 10.10},
        {"activity": "bench.brawl30", "stage": "Before pass 3", "p99_ms": 34.39},
        {"activity": "bench.brawl30", "stage": "After pass 3", "p99_ms": 8.47}
      ]},
      "mark": {"type": "bar", "tooltip": true},
      "encoding": {
        "x": {"field": "activity", "type": "nominal", "sort": null, "title": "30-bot activity", "axis": {"labelAngle": 0}},
        "xOffset": {"field": "stage", "sort": null},
        "y": {"field": "p99_ms", "type": "quantitative", "title": "CPU tick p99 (ms)"},
        "color": {"field": "stage", "type": "nominal", "sort": null, "title": null}
      }
    },
    {
      "data": {"values": [{"budget": 12.0}]},
      "mark": {"type": "rule", "color": "#d62728", "strokeDash": [6, 4], "strokeWidth": 2},
      "encoding": {"y": {"field": "budget", "type": "quantitative"}}
    }
  ]
}
```

**Checked:** all 24 golden replays (including `test_quarry_rush6`) match their hashes byte-for-byte,
and both `server_yard30` and `test_quarry_rush6` match on 1, 2, and 8 Rayon threads
(`RAYON_NUM_THREADS=1/2/8`).

## Waiting for the first player (FATE-56)

The server polls for joins at 60 Hz. Before the first player takes a slot, the lobby
counts down while the simulation stays at tick zero. An empty free run has no deadline.
The first join starts physics that same interval. A later disconnect still runs the
simulation through the reconnect window. Parked vehicles in an occupied match keep
their usual suspension and contacts.

| Scenario and arguments | Before (% of one core) | After | Budget |
| --- | ---: | ---: | ---: |
| Empty lobby, `activity.yard_skirmish --bots 0` | 23.57% | <0.01% | 1% |
| Parked yard, `server.yard30 --bots 0` | 23.73% | <0.01% | 1% |
| Driving, `server.yard30 --bots 30 --loss-pct 5` | 29.65% | 28.26% | 60% |

One release run per case on the M1 Pro, 2026-12-30. Run
`fate-server-activity --unpaced --ticks 1200 --tick-log ticks.csv --activity`
followed by the scenario and arguments above. The mean simulation-thread CPU time
(column two) at 60 Hz gives the core share. For example, the empty lobby used
$0.000202\,\mathrm{ms} \times 60 / 1000 \times 100 = 0.00121\%$.
This excludes startup and transport. Both idle cases sent zero snapshots, down
from 600. Treat the loaded difference as noise. The loaded replay and hash files
matched byte for byte before and after with 1, 2 and 8 Rayon threads.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "title": "Simulation-thread CPU before the first join",
  "layer": [
    {
      "data": {"values": [
        {"scenario": "Empty lobby", "build": "Before", "core": 23.57},
        {"scenario": "Empty lobby", "build": "After (upper bound)", "core": 0.01},
        {"scenario": "Parked yard", "build": "Before", "core": 23.73},
        {"scenario": "Parked yard", "build": "After (upper bound)", "core": 0.01}
      ]},
      "mark": "point",
      "encoding": {
        "x": {"field": "core", "type": "quantitative", "title": "One core (%)", "scale": {"type": "log"}},
        "y": {"field": "scenario", "type": "nominal", "title": null},
        "color": {"field": "build", "type": "nominal", "title": null}
      }
    },
    {
      "data": {"values": [{"budget": 1}]},
      "mark": {"type": "rule", "strokeDash": [4, 4]},
      "encoding": {"x": {"field": "budget", "type": "quantitative"}}
    }
  ]
}
```

The dashed line marks the 1% budget.

## Ten minutes of each at 30 bots (2027-01-01)

One run of each at 60 Hz for 36,000 ticks (10 minutes), 30 bots and 5% packet loss. This used the
release `fate-server-activity` of `main` at 1e1f3009 (#329 and #351 in). The Mac mini is an Apple M1
with 4 fast and 4 efficiency cores. Each run was started with `nice -n 10`, and the load average was
1.2 to 3.0. The yard ran through `scripts/ci/server-load.sh`, and the two activities as their bench
scenarios with `--activity bench.brawl30` and `--activity bench.quarry.rush30`. Peak memory comes
from `/usr/bin/time -l`. The tick rate is 36,000 ticks over the time on the clock.

| 30 bots, 10 min at 60 Hz | Core % (≤60%) | Tick rate | CPU mean | CPU p50 | CPU p99 (≤12 ms) | Slowest tick, CPU | Ticks over 16.67 ms (≤0.1%) | Peak RSS (≤512 MB) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `server.yard30` | **30.6%** | 59.99 Hz | 5.10 ms | 3.96 ms | **10.63 ms** | 15.03 ms | **0 (0.00%)** | 82 MB |
| `bench.quarry.rush30` | **50.7%** | 59.97 Hz | 8.45 ms | 8.36 ms | **10.64 ms** | 12.81 ms | **0 (0.00%)** | 338 MB |
| `bench.brawl30`, paced | **54.1%** | 59.89 Hz | 9.02 ms | 8.75 ms | 15.94 ms ✗ | 31.58 ms | 572 (1.59%) ✗ | 363 MB |
| `bench.brawl30`, unpaced, the same match | 45.6% | – | 7.59 ms | 7.63 ms | **9.68 ms** | 12.60 ms | **0 (0.00%)** | 408 MB |

The yard and Quarry Rush meet every budget. The paced Scrapyard Brawl run did not. Its p99 was
15.9 ms, 572 ticks went over 16.67 ms, and the clock skipped 45 late deadlines. The simulation still
ran all 36,000 ticks.

**This is not the match's own work.** The slow ticks come in bursts of a few hundred ticks, in
minutes 3, 4, 7 and 8. Inside a burst every tick costs more, about 11.7 ms against 9.6 ms outside
one. Impact-boosted vehicles are the same inside and outside the bursts: 3.4 on average.

The bench is deterministic, so the run was repeated unpaced on the same build. It played the same
match: 605 parts damaged, 106 lost and 1,279 aim snaps, the same as the paced run. It had no burst
anywhere. The ticks that were slow in the paced run cost what their neighbours cost, and no
minute has a p99 above 10.3 ms:

| Minute | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced, CPU p99, ms | 9.52 | 11.32 | 11.70 | **20.72** | **16.95** | 11.82 | 11.27 | **17.26** | **17.66** | 9.82 |
| Unpaced, CPU p99, ms | 7.96 | 9.42 | 9.53 | 9.96 | 9.77 | 9.65 | 9.18 | 10.22 | 9.48 | 9.32 |

The likely cause is the scheduler, though it was not traced. macOS tends to move a low-priority
thread that sleeps between ticks to the efficiency cores, and to let the clocks drop. On those cores
the same tick takes longer in CPU time as well as on the clock. That would also explain why every
paced minute costs 15 to 25% more CPU than the unpaced run.
The activity servers run on Linux hosts, where this does not apply. So nothing in the code was
changed. The number to trust is the reference machine's run, which is still open.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "bench.brawl30 CPU tick p99 by minute, paced at nice 10 and unpaced, against the 12 ms budget",
  "width": "container",
  "height": 240,
  "layer": [
    {
      "data": {"values": [
        {"minute": 0, "run": "Paced", "p99_ms": 9.52}, {"minute": 1, "run": "Paced", "p99_ms": 11.32},
        {"minute": 2, "run": "Paced", "p99_ms": 11.70}, {"minute": 3, "run": "Paced", "p99_ms": 20.72},
        {"minute": 4, "run": "Paced", "p99_ms": 16.95}, {"minute": 5, "run": "Paced", "p99_ms": 11.82},
        {"minute": 6, "run": "Paced", "p99_ms": 11.27}, {"minute": 7, "run": "Paced", "p99_ms": 17.26},
        {"minute": 8, "run": "Paced", "p99_ms": 17.66}, {"minute": 9, "run": "Paced", "p99_ms": 9.82},
        {"minute": 0, "run": "Unpaced", "p99_ms": 7.96}, {"minute": 1, "run": "Unpaced", "p99_ms": 9.42},
        {"minute": 2, "run": "Unpaced", "p99_ms": 9.53}, {"minute": 3, "run": "Unpaced", "p99_ms": 9.96},
        {"minute": 4, "run": "Unpaced", "p99_ms": 9.77}, {"minute": 5, "run": "Unpaced", "p99_ms": 9.65},
        {"minute": 6, "run": "Unpaced", "p99_ms": 9.18}, {"minute": 7, "run": "Unpaced", "p99_ms": 10.22},
        {"minute": 8, "run": "Unpaced", "p99_ms": 9.48}, {"minute": 9, "run": "Unpaced", "p99_ms": 9.32}
      ]},
      "mark": {"type": "line", "point": true, "tooltip": true},
      "encoding": {
        "x": {"field": "minute", "type": "ordinal", "title": "Minute of the match"},
        "y": {"field": "p99_ms", "type": "quantitative", "title": "CPU tick p99 (ms)"},
        "color": {"field": "run", "type": "nominal", "title": null}
      }
    },
    {
      "data": {"values": [{"budget": 12.0}]},
      "mark": {"type": "rule", "color": "#d62728", "strokeDash": [6, 4], "strokeWidth": 2},
      "encoding": {"y": {"field": "budget", "type": "quantitative"}}
    }
  ]
}
```

**CPU per instance.** At 30 bots one instance takes a third of an M1 fast core in the yard. Quarry
Rush and Scrapyard Brawl each take about half of one, 46 to 54% at 60 Hz. That fits the rule of
one core per instance and one spare below. The bots are in the server's process, so the network's
share is not in these numbers.

## What it means for hosting

One instance needs a third of an M1 fast core at best and about half of one on a busy machine, and
can use most of a tick when many vehicles crash at once. So the plan's rule of **one core per instance and one spare** stays:

$$\text{machines} = \left\lceil \frac{\lceil P / 30 \rceil}{c - 1} \right\rceil$$

For $P = 1{,}000$ players on machines with $c = 8$ cores that is $\lceil 34 / 7 \rceil = 5$ machines.
A price needs the reference machine, which is not chosen yet.

## Quarry Rush memory (FATE-63)

The Quarry keeps the whole playable area resident. Many columns on the flat
pit floor and plateau have identical voxel samples. Quarry Rush shares a
chunk allocation when the signed distances, materials, water and version
are equal. The first edit copies the shared allocation for that coordinate.
Each coordinate keeps its own residency, collider and replay identity.

One 7,200-tick release run per build on the M1 Pro using `bench.quarry.rush30`
with 30 bots, seed 1, `--unpaced`, `--tick-log` and `--record`. Peak RSS is
the maximum resident set size reported by `/usr/bin/time -l`, in decimal MB.

| Metric | Before | After | Budget |
| --- | ---: | ---: | ---: |
| Peak RSS | 445.3 MB | 316.0 MB | 512 MB |
| Headroom | 66.7 MB | 196.0 MB | |
| CPU share of one core | 41.86% | 41.10% | 60% |
| CPU tick p99 | 9.95 ms | 9.79 ms | 12 ms |
| CPU ticks over 16.67 ms | 0 | 0 | 0.1% |
| Wall-clock ticks over 16.67 ms | 5 (0.07%) | 15 (0.21%) | |

After sharing, headroom is $512 - 316.0 = 196.0\,\mathrm{MB}$. The replay
and all 120 hash entries matched byte for byte. CPU tick percentiles use the
second column of the tick log. Wall-clock overruns rose during this unpaced
comparison. A paced run is needed to assess the deadline rate.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "title": "Peak RSS with 30 Quarry Rush bots",
  "layer": [
    {
      "data": {"values": [
        {"build": "Before", "rss": 445.3},
        {"build": "After", "rss": 316.0}
      ]},
      "mark": {"type": "bar", "tooltip": true},
      "encoding": {
        "y": {"field": "build", "type": "nominal", "sort": ["Before", "After"], "title": null},
        "x": {"field": "rss", "type": "quantitative", "title": "Peak RSS (MB)", "scale": {"domain": [0, 550]}}
      }
    },
    {
      "data": {"values": [{"budget": 512}]},
      "mark": {"type": "rule", "strokeDash": [4, 4]},
      "encoding": {"x": {"field": "budget", "type": "quantitative"}}
    }
  ]
}
```

The dashed line marks the 512 MB budget.

## The nightly check

`.github/workflows/load.yml` runs the five-minute match every night, then the last good night's build
on the same runner. It fails when the new build needs over 10% more CPU per tick. How to run it by
hand is in [Load testing](../guides/load-testing.md).

## Still open

- **The network.** The bots are in the server's process, so bandwidth, snapshot encoding and the
  cost of 30 connections are not in these numbers. `fate-tools bot-swarm` needs the server on
  the transport (FATE-55).
- **The reference server.** An x86_64 cloud machine, its ADR, and a ten-minute run of each activity
  on it.
- **A little more speed.** Building with fat link-time optimisation saved another 3% of the
  instructions with the same golden. It is not switched on, since it makes the build slower.

!!! info "Differences from Plane (FATE-66)"
    - **The nightly job compares with the last good night on the same runner,** not with a stored
      number. GitHub's runners differ from each other by more than the 10% it looks for.
    - **The absolute budgets are reported, not enforced,** until the reference server exists.
    - **A slow creep of under 10% a night is not caught.** The numbers of each night are in the run's
      summary.
