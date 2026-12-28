# Round 2: the fleet's physics

FATE-131's second round. It targets round 0's second finding: 30 part-level vehicles in
`bench.fleet30`. Round 2a ran the CI benchmark over the scenario's full 1,800 ticks, which exposed
the cost. Round 2b removes it with a patch to the vendored rapier3d. Measured as before
([the profiler](index.md)), against the 16.7 ms p99 and missed vsyncs, as the median of three runs.

## What the fleet cost

`bench.fleet30` drives 30 vehicles (697 bodies, 666 joints) in 12 m lanes with a weave from tick
240. The lanes begin to touch at about tick 840. From then on the step time is bimodal:

| Ticks | Step p50 | Step p99 |
| --- | --- | --- |
| 0–600 | 6.8 ms | 7.1 ms |
| 0–1,800 | 6.9 ms | 24.6–25.0 ms |
| 0–1,800, impact boost off (diagnosis only) | 6.9 ms | 8.9 ms |

Rapier's own counters put the difference in the velocity solver: 2.6 ms becomes 8.6 ms per outer
substep, while collision detection stays under 0.2 ms. The trigger is the impact boost
([ADR 0005](../adr/0005-impact-solver-boost.md)): a vehicle that hits something gets 2 extra
solver iterations for 30 ticks.

Rapier 0.36 sorts awake bodies into **substep solve-groups** by their extra iteration count, and
each group runs its own number of substeps. Coupled bodies (joints or contacts) share a group. In
a scene with any **multibody** joint, though, it solved everything as one group at the largest
count. Every vehicle's wheel hubs are multibody revolute joints, so one boosted vehicle made all
30 take $1 + 2 = 3$ times the substeps.

The cost model, as a worked example: with $n$ vehicles of base solver cost $c$ and one boosted by
$k$ extra substeps,

$$
t_\text{before} = n\,c\,(1 + k), \qquad t_\text{after} = n\,c + c\,k ,
$$

so for $n = 30$ and $k = 2$, $t_\text{before} = 3\,n\,c$, three times the unboosted step, while
$t_\text{after} = (1 + k/n)\,n\,c \approx 1.07\,n\,c$. That matches the measured 7 ms → 19–25 ms
before, and about 7 ms → 8–9 ms with the boost confined.

## The fix: per-group substeps in multibody scenes

rapier3d 0.36.1 is vendored under `third_party/rapier3d`. The pristine import is one commit, and
Fate's patch is the next one: six files, +276/−43, all in the staged island solver
(`src/dynamics/solver/staged_island_solver`) plus two accessors on the generic joint builder. It
works as follows:

- **A multibody belongs to one group.** The groups' union-find already follows multibody links, so
  a multibody never spans groups. Its per-step precompute (mass matrix, accelerations) uses its own
  group's substep dt instead of the first group's.
- **Every generic (multibody) element is tagged with its group**: multibody roots, generic joint
  constraints (and the constraint rows each builder writes), and generic contacts. A constraint's
  group is the highest group among its bodies' slots, the rule Rapier already uses for contacts.
- **Each group's substep loop** applies the generic velocity increments, updates, warmstarts and
  solves the generic constraints, integrates the multibodies, and applies restitution only for its
  own tagged elements.
- **With one group, every tag is 0**, and iteration order and arithmetic are unchanged: a
  single-group step is bit-identical to unpatched 0.36.1.

```mermaid
flowchart LR
  subgraph before["Before: one group"]
    A1["boosted pickup"] --- S1["3 substeps"]
    B1["29 other vehicles"] --- S1
  end
  subgraph after["After: per-group"]
    A2["boosted pickup"] --- S2["3 substeps"]
    B2["29 other vehicles"] --- S3["1 substep"]
  end
```

It stays deterministic and leaves only one golden moved:

- `enhanced-determinism` stays on, and the step is single-threaded, as before. `bench.fleet30`'s
  state hashes are identical on repeat runs and with `RAYON_NUM_THREADS` 1, 2 and 8.
- `crates/game/tests/solver_groups.rs` checks the property itself. With two pickups in separate
  lanes, a permanent boost on the first leaves the second bit-identical to a run with no boost at
  all. Pristine 0.36.1 fails it (the second pickup ends 15 cm off); the patch passes.
- **One golden moves: `pickup_crash`, from tick 840** (the crash), to its end at tick 1,140. The
  hood and left fender break off at the crash; as separate groups they now run the base substep
  count instead of the pickup's boosted one. The owner approved the change. Every other golden is
  unchanged.

## Results

RESULTS_PLACEHOLDER

!!! info "Differences from Plane (FATE-131)"
    - **The fix is in Rapier, not in Fate's job system.** The fleet's cost was the solver doing
      three times the work, not work waiting on a thread, so no amount of parallelism would have
      removed it. Rapier's own `parallel` feature was tried and is slower here (step p50 10.4 ms
      against 6.9 ms).
    - **Rapier is vendored, not depended on from crates.io**, and the patch stays in this
      repository only (the owner's decision: it is not offered upstream). If a rapier3d release
      solves multibody scenes per group, drop it: remove the `[patch.crates-io]` entry and
      `third_party/rapier3d`, then run the goldens (see `third_party/rapier3d/VENDORED.md`).
