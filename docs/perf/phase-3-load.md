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

## What it means for hosting

One instance needs a third of an M1 fast core at best and about half of one on a busy machine, and
can use most of a tick when many vehicles crash at once. So the plan's rule of **one core per instance and one spare** stays:

$$\text{machines} = \left\lceil \frac{\lceil P / 30 \rceil}{c - 1} \right\rceil$$

For $P = 1{,}000$ players on machines with $c = 8$ cores that is $\lceil 34 / 7 \rceil = 5$ machines.
A price needs the reference machine, which is not chosen yet.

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
- **An empty server** still steps the physics of every parked vehicle, so it costs as much as a full
  one (44% of a core against a target of 1%). The orchestrator (FATE-60) only starts a server for
  players who are on their way, so this lasts for the join wait, 60 s at most.
- **A little more speed.** Building with fat link-time optimisation saved another 3% of the
  instructions with the same golden. It is not switched on, since it makes the build slower.

!!! info "Differences from Plane (FATE-66)"
    - **The nightly job compares with the last good night on the same runner,** not with a stored
      number. GitHub's runners differ from each other by more than the 10% it looks for.
    - **The absolute budgets are reported, not enforced,** until the reference server exists.
    - **A slow creep of under 10% a night is not caught.** The numbers of each night are in the run's
      summary.
