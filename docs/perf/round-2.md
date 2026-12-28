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

The fleet, before (main with round 2a) and after (this patch), the median of three runs each,
alternated on the same machine. The machine was shared, with a load average of 11 to 18 during the runs.

| `bench.fleet30`, 1,800 ticks | Before | After | Target |
| --- | --- | --- | --- |
| Headless step p99 (`fate-sim-run`) | 24.9 ms (24.6, 24.9, 25.0) | **10.5 ms** (10.2, 10.5, 11.1) | |
| Native frame p99 (in client) | 33.2 ms (27.2, 33.2, 34.4) | **11.5 ms** (11.5, 11.5, 17.5) | ≤ 16.7 ms |
| Native frames > 16.7 ms | 468 (468, 468, 478) | **0** (0, 0, 21) | |
| Native frames > 33 ms | 18 (1, 18, 20) | **0** (0, 0, 0) | 0 |
| Web frame p99 (WebGPU, single thread) | 96.6 ms (round 1) | **12.8 ms** (12.8, 12.9, 12.6) | ≤ 16.7 ms |
| Web frames > 33 ms | 70 (round 1) | **0** (0, 0, 0) | 0 |
| Web missed vsyncs | 83 (round 1) | **2** (2, 2, 2) | |

The fleet now meets the target on native and on the web. The step's p50 does not change (about
7 ms): steady driving was never the cost. The third native "after" run's 21 frames over 16.7 ms
came at the busiest point of the machine's load. The headless runs, alternated with it, show no
such tail.

CI's `bench.fleet30` budget (round 2a: 34 ms on the reference runner) tightens to 16.7 ms with this
round, its target.

Captured with `fate-client-native --features perf --perf-capture` at 1920 × 1080, preset medium, on Apple M1 Pro (Metal), 10 job threads.

### Summary

**Before**

| Scene | Frames | p50 ms | p99 ms | p99.9 ms | Worst ms | > 16.7 ms | > 33 ms | CPU p99 | GPU p99 | Load ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| fleet | 1770 | 8.44 | 33.21 | 39.88 | 45.1 | 468 | 18 | 33.21 | 5.15 | 135 |

**After**

| Scene | Frames | p50 ms | p99 ms | p99.9 ms | Worst ms | > 16.7 ms | > 33 ms | CPU p99 | GPU p99 | Load ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| fleet | 1770 | 8.36 | 11.53 | 12.72 | 14.2 | 0 | 0 | 11.53 | 5.45 | 130 |

### Charts

```vegalite
{"$schema":"https://vega.github.io/schema/vega-lite/v5.json","title":"Frame-time distribution (steady play)","data":{"values":[{"scene":"fleet","ms":7.5,"share":0.0542,"run":"before"},{"scene":"fleet","ms":8.0,"share":0.4814,"run":"before"},{"scene":"fleet","ms":8.5,"share":0.1254,"run":"before"},{"scene":"fleet","ms":9.0,"share":0.0294,"run":"before"},{"scene":"fleet","ms":9.5,"share":0.0107,"run":"before"},{"scene":"fleet","ms":10.0,"share":0.0028,"run":"before"},{"scene":"fleet","ms":10.5,"share":0.0011,"run":"before"},{"scene":"fleet","ms":11.0,"share":0.0017,"run":"before"},{"scene":"fleet","ms":11.5,"share":0.0011,"run":"before"},{"scene":"fleet","ms":12.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":12.5,"share":0.0006,"run":"before"},{"scene":"fleet","ms":13.5,"share":0.0023,"run":"before"},{"scene":"fleet","ms":14.0,"share":0.0169,"run":"before"},{"scene":"fleet","ms":14.5,"share":0.0062,"run":"before"},{"scene":"fleet","ms":15.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":15.5,"share":0.0006,"run":"before"},{"scene":"fleet","ms":17.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":19.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":19.5,"share":0.0316,"run":"before"},{"scene":"fleet","ms":20.0,"share":0.1226,"run":"before"},{"scene":"fleet","ms":20.5,"share":0.0503,"run":"before"},{"scene":"fleet","ms":21.0,"share":0.0062,"run":"before"},{"scene":"fleet","ms":21.5,"share":0.0017,"run":"before"},{"scene":"fleet","ms":22.0,"share":0.0023,"run":"before"},{"scene":"fleet","ms":22.5,"share":0.0011,"run":"before"},{"scene":"fleet","ms":23.0,"share":0.0028,"run":"before"},{"scene":"fleet","ms":23.5,"share":0.0006,"run":"before"},{"scene":"fleet","ms":24.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":25.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":25.5,"share":0.0006,"run":"before"},{"scene":"fleet","ms":26.0,"share":0.0017,"run":"before"},{"scene":"fleet","ms":26.5,"share":0.0023,"run":"before"},{"scene":"fleet","ms":27.0,"share":0.0011,"run":"before"},{"scene":"fleet","ms":27.5,"share":0.0017,"run":"before"},{"scene":"fleet","ms":28.0,"share":0.004,"run":"before"},{"scene":"fleet","ms":28.5,"share":0.0017,"run":"before"},{"scene":"fleet","ms":29.0,"share":0.0051,"run":"before"},{"scene":"fleet","ms":29.5,"share":0.0028,"run":"before"},{"scene":"fleet","ms":30.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":30.5,"share":0.004,"run":"before"},{"scene":"fleet","ms":31.0,"share":0.0017,"run":"before"},{"scene":"fleet","ms":31.5,"share":0.0023,"run":"before"},{"scene":"fleet","ms":32.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":32.5,"share":0.0023,"run":"before"},{"scene":"fleet","ms":33.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":33.5,"share":0.0028,"run":"before"},{"scene":"fleet","ms":34.0,"share":0.0017,"run":"before"},{"scene":"fleet","ms":34.5,"share":0.0006,"run":"before"},{"scene":"fleet","ms":35.0,"share":0.0011,"run":"before"},{"scene":"fleet","ms":36.5,"share":0.0006,"run":"before"},{"scene":"fleet","ms":39.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":39.5,"share":0.0023,"run":"before"},{"scene":"fleet","ms":40.0,"share":0.0006,"run":"before"},{"scene":"fleet","ms":7.5,"share":0.0701,"run":"after"},{"scene":"fleet","ms":8.0,"share":0.5554,"run":"after"},{"scene":"fleet","ms":8.5,"share":0.1514,"run":"after"},{"scene":"fleet","ms":9.0,"share":0.0469,"run":"after"},{"scene":"fleet","ms":9.5,"share":0.1164,"run":"after"},{"scene":"fleet","ms":10.0,"share":0.0305,"run":"after"},{"scene":"fleet","ms":10.5,"share":0.0073,"run":"after"},{"scene":"fleet","ms":11.0,"share":0.0102,"run":"after"},{"scene":"fleet","ms":11.5,"share":0.0102,"run":"after"},{"scene":"fleet","ms":12.5,"share":0.0006,"run":"after"},{"scene":"fleet","ms":13.0,"share":0.0006,"run":"after"},{"scene":"fleet","ms":14.0,"share":0.0006,"run":"after"}]},"facet":{"field":"scene","type":"nominal","title":null},"columns":4,"spec":{"width":170,"height":110,"layer":[{"mark":{"type":"bar","opacity":0.75,"width":3},"encoding":{"x":{"field":"ms","type":"quantitative","title":"frame time, ms (0.5 ms bins, 40+ in the last)","scale":{"domain":[0,40]}},"y":{"field":"share","type":"quantitative","title":"share of frames","axis":{"format":"%"}},"color":{"field":"run","type":"nominal","title":null}}},{"mark":{"type":"rule","strokeDash":[4,3],"color":"#d33"},"encoding":{"x":{"datum":16.666666666666668}}}]},"resolve":{"scale":{"y":"independent"}}}
```

```vegalite
{"$schema":"https://vega.github.io/schema/vega-lite/v5.json","title":"Spike timeline","data":{"values":[{"scene":"fleet","t":0.0,"ms":112.7,"run":"before"},{"scene":"fleet","t":0.2,"ms":12.4,"run":"before"},{"scene":"fleet","t":0.5,"ms":9.7,"run":"before"},{"scene":"fleet","t":0.8,"ms":8.4,"run":"before"},{"scene":"fleet","t":1.0,"ms":8.5,"run":"before"},{"scene":"fleet","t":1.2,"ms":8.5,"run":"before"},{"scene":"fleet","t":1.5,"ms":19.1,"run":"before"},{"scene":"fleet","t":1.8,"ms":10.1,"run":"before"},{"scene":"fleet","t":2.0,"ms":9.1,"run":"before"},{"scene":"fleet","t":2.2,"ms":8.4,"run":"before"},{"scene":"fleet","t":2.5,"ms":8.4,"run":"before"},{"scene":"fleet","t":2.8,"ms":8.7,"run":"before"},{"scene":"fleet","t":3.0,"ms":8.4,"run":"before"},{"scene":"fleet","t":3.2,"ms":8.4,"run":"before"},{"scene":"fleet","t":3.5,"ms":8.8,"run":"before"},{"scene":"fleet","t":3.8,"ms":8.8,"run":"before"},{"scene":"fleet","t":4.0,"ms":8.8,"run":"before"},{"scene":"fleet","t":4.2,"ms":8.9,"run":"before"},{"scene":"fleet","t":4.5,"ms":9.6,"run":"before"},{"scene":"fleet","t":4.8,"ms":8.7,"run":"before"},{"scene":"fleet","t":5.0,"ms":8.9,"run":"before"},{"scene":"fleet","t":5.2,"ms":8.5,"run":"before"},{"scene":"fleet","t":5.5,"ms":8.5,"run":"before"},{"scene":"fleet","t":5.8,"ms":8.4,"run":"before"},{"scene":"fleet","t":6.0,"ms":9.4,"run":"before"},{"scene":"fleet","t":6.2,"ms":8.8,"run":"before"},{"scene":"fleet","t":6.5,"ms":8.4,"run":"before"},{"scene":"fleet","t":6.8,"ms":8.4,"run":"before"},{"scene":"fleet","t":7.0,"ms":8.8,"run":"before"},{"scene":"fleet","t":7.2,"ms":11.5,"run":"before"},{"scene":"fleet","t":7.5,"ms":9.4,"run":"before"},{"scene":"fleet","t":7.8,"ms":9.1,"run":"before"},{"scene":"fleet","t":8.0,"ms":11.9,"run":"before"},{"scene":"fleet","t":8.2,"ms":8.4,"run":"before"},{"scene":"fleet","t":8.5,"ms":8.4,"run":"before"},{"scene":"fleet","t":8.8,"ms":8.2,"run":"before"},{"scene":"fleet","t":9.0,"ms":9.0,"run":"before"},{"scene":"fleet","t":9.2,"ms":8.3,"run":"before"},{"scene":"fleet","t":9.5,"ms":8.6,"run":"before"},{"scene":"fleet","t":9.8,"ms":26.0,"run":"before"},{"scene":"fleet","t":10.0,"ms":8.3,"run":"before"},{"scene":"fleet","t":10.2,"ms":8.7,"run":"before"},{"scene":"fleet","t":10.5,"ms":8.3,"run":"before"},{"scene":"fleet","t":10.8,"ms":8.3,"run":"before"},{"scene":"fleet","t":11.0,"ms":17.1,"run":"before"},{"scene":"fleet","t":11.2,"ms":12.3,"run":"before"},{"scene":"fleet","t":11.5,"ms":8.5,"run":"before"},{"scene":"fleet","t":11.8,"ms":8.5,"run":"before"},{"scene":"fleet","t":12.0,"ms":8.3,"run":"before"},{"scene":"fleet","t":12.2,"ms":8.4,"run":"before"},{"scene":"fleet","t":12.5,"ms":8.4,"run":"before"},{"scene":"fleet","t":12.8,"ms":8.7,"run":"before"},{"scene":"fleet","t":13.0,"ms":8.4,"run":"before"},{"scene":"fleet","t":13.2,"ms":9.2,"run":"before"},{"scene":"fleet","t":13.5,"ms":8.4,"run":"before"},{"scene":"fleet","t":13.8,"ms":20.8,"run":"before"},{"scene":"fleet","t":14.0,"ms":21.5,"run":"before"},{"scene":"fleet","t":14.2,"ms":21.8,"run":"before"},{"scene":"fleet","t":14.5,"ms":15.5,"run":"before"},{"scene":"fleet","t":14.8,"ms":21.0,"run":"before"},{"scene":"fleet","t":15.0,"ms":20.5,"run":"before"},{"scene":"fleet","t":15.2,"ms":14.4,"run":"before"},{"scene":"fleet","t":15.5,"ms":14.8,"run":"before"},{"scene":"fleet","t":15.8,"ms":21.1,"run":"before"},{"scene":"fleet","t":16.0,"ms":20.4,"run":"before"},{"scene":"fleet","t":16.2,"ms":20.5,"run":"before"},{"scene":"fleet","t":16.5,"ms":8.5,"run":"before"},{"scene":"fleet","t":16.8,"ms":20.3,"run":"before"},{"scene":"fleet","t":17.0,"ms":20.9,"run":"before"},{"scene":"fleet","t":17.2,"ms":20.4,"run":"before"},{"scene":"fleet","t":17.5,"ms":8.7,"run":"before"},{"scene":"fleet","t":17.8,"ms":8.7,"run":"before"},{"scene":"fleet","t":18.0,"ms":8.6,"run":"before"},{"scene":"fleet","t":18.2,"ms":8.9,"run":"before"},{"scene":"fleet","t":18.5,"ms":8.6,"run":"before"},{"scene":"fleet","t":18.8,"ms":20.3,"run":"before"},{"scene":"fleet","t":19.0,"ms":20.5,"run":"before"},{"scene":"fleet","t":19.2,"ms":21.5,"run":"before"},{"scene":"fleet","t":19.5,"ms":22.1,"run":"before"},{"scene":"fleet","t":19.8,"ms":22.1,"run":"before"},{"scene":"fleet","t":20.0,"ms":21.4,"run":"before"},{"scene":"fleet","t":20.2,"ms":20.2,"run":"before"},{"scene":"fleet","t":20.5,"ms":20.5,"run":"before"},{"scene":"fleet","t":20.8,"ms":20.6,"run":"before"},{"scene":"fleet","t":21.0,"ms":20.1,"run":"before"},{"scene":"fleet","t":21.2,"ms":8.7,"run":"before"},{"scene":"fleet","t":21.5,"ms":9.1,"run":"before"},{"scene":"fleet","t":21.8,"ms":10.6,"run":"before"},{"scene":"fleet","t":22.0,"ms":24.4,"run":"before"},{"scene":"fleet","t":22.2,"ms":21.0,"run":"before"},{"scene":"fleet","t":22.5,"ms":20.3,"run":"before"},{"scene":"fleet","t":22.8,"ms":9.0,"run":"before"},{"scene":"fleet","t":23.0,"ms":20.9,"run":"before"},{"scene":"fleet","t":23.2,"ms":21.1,"run":"before"},{"scene":"fleet","t":23.5,"ms":20.4,"run":"before"},{"scene":"fleet","t":23.8,"ms":20.5,"run":"before"},{"scene":"fleet","t":24.0,"ms":32.8,"run":"before"},{"scene":"fleet","t":24.2,"ms":21.1,"run":"before"},{"scene":"fleet","t":24.5,"ms":39.9,"run":"before"},{"scene":"fleet","t":24.8,"ms":45.1,"run":"before"},{"scene":"fleet","t":25.0,"ms":39.7,"run":"before"},{"scene":"fleet","t":25.2,"ms":35.2,"run":"before"},{"scene":"fleet","t":25.5,"ms":34.3,"run":"before"},{"scene":"fleet","t":25.8,"ms":34.3,"run":"before"},{"scene":"fleet","t":26.0,"ms":28.9,"run":"before"},{"scene":"fleet","t":26.2,"ms":9.1,"run":"before"},{"scene":"fleet","t":26.5,"ms":9.4,"run":"before"},{"scene":"fleet","t":26.8,"ms":9.3,"run":"before"},{"scene":"fleet","t":27.0,"ms":10.7,"run":"before"},{"scene":"fleet","t":27.2,"ms":11.2,"run":"before"},{"scene":"fleet","t":27.5,"ms":23.7,"run":"before"},{"scene":"fleet","t":27.8,"ms":23.4,"run":"before"},{"scene":"fleet","t":28.0,"ms":20.4,"run":"before"},{"scene":"fleet","t":28.2,"ms":8.5,"run":"before"},{"scene":"fleet","t":28.5,"ms":8.5,"run":"before"},{"scene":"fleet","t":28.8,"ms":8.7,"run":"before"},{"scene":"fleet","t":29.0,"ms":8.6,"run":"before"},{"scene":"fleet","t":29.2,"ms":8.7,"run":"before"},{"scene":"fleet","t":29.5,"ms":8.7,"run":"before"},{"scene":"fleet","t":29.8,"ms":8.5,"run":"before"},{"scene":"fleet","t":0.0,"ms":87.7,"run":"after"},{"scene":"fleet","t":0.2,"ms":11.9,"run":"after"},{"scene":"fleet","t":0.5,"ms":8.1,"run":"after"},{"scene":"fleet","t":0.8,"ms":9.4,"run":"after"},{"scene":"fleet","t":1.0,"ms":9.2,"run":"after"},{"scene":"fleet","t":1.2,"ms":8.7,"run":"after"},{"scene":"fleet","t":1.5,"ms":8.8,"run":"after"},{"scene":"fleet","t":1.8,"ms":8.5,"run":"after"},{"scene":"fleet","t":2.0,"ms":9.8,"run":"after"},{"scene":"fleet","t":2.2,"ms":9.1,"run":"after"},{"scene":"fleet","t":2.5,"ms":8.7,"run":"after"},{"scene":"fleet","t":2.8,"ms":8.9,"run":"after"},{"scene":"fleet","t":3.0,"ms":8.7,"run":"after"},{"scene":"fleet","t":3.2,"ms":9.1,"run":"after"},{"scene":"fleet","t":3.5,"ms":8.9,"run":"after"},{"scene":"fleet","t":3.8,"ms":8.8,"run":"after"},{"scene":"fleet","t":4.0,"ms":8.5,"run":"after"},{"scene":"fleet","t":4.2,"ms":8.5,"run":"after"},{"scene":"fleet","t":4.5,"ms":8.8,"run":"after"},{"scene":"fleet","t":4.8,"ms":9.3,"run":"after"},{"scene":"fleet","t":5.0,"ms":10.9,"run":"after"},{"scene":"fleet","t":5.2,"ms":8.5,"run":"after"},{"scene":"fleet","t":5.5,"ms":8.7,"run":"after"},{"scene":"fleet","t":5.8,"ms":8.5,"run":"after"},{"scene":"fleet","t":6.0,"ms":8.6,"run":"after"},{"scene":"fleet","t":6.2,"ms":8.9,"run":"after"},{"scene":"fleet","t":6.5,"ms":8.7,"run":"after"},{"scene":"fleet","t":6.8,"ms":8.6,"run":"after"},{"scene":"fleet","t":7.0,"ms":8.7,"run":"after"},{"scene":"fleet","t":7.2,"ms":9.1,"run":"after"},{"scene":"fleet","t":7.5,"ms":8.6,"run":"after"},{"scene":"fleet","t":7.8,"ms":9.2,"run":"after"},{"scene":"fleet","t":8.0,"ms":8.9,"run":"after"},{"scene":"fleet","t":8.2,"ms":9.2,"run":"after"},{"scene":"fleet","t":8.5,"ms":9.6,"run":"after"},{"scene":"fleet","t":8.8,"ms":9.2,"run":"after"},{"scene":"fleet","t":9.0,"ms":14.2,"run":"after"},{"scene":"fleet","t":9.2,"ms":8.4,"run":"after"},{"scene":"fleet","t":9.5,"ms":8.3,"run":"after"},{"scene":"fleet","t":9.8,"ms":8.4,"run":"after"},{"scene":"fleet","t":10.0,"ms":8.7,"run":"after"},{"scene":"fleet","t":10.2,"ms":8.3,"run":"after"},{"scene":"fleet","t":10.5,"ms":8.4,"run":"after"},{"scene":"fleet","t":10.8,"ms":8.2,"run":"after"},{"scene":"fleet","t":11.0,"ms":8.3,"run":"after"},{"scene":"fleet","t":11.2,"ms":8.2,"run":"after"},{"scene":"fleet","t":11.5,"ms":8.2,"run":"after"},{"scene":"fleet","t":11.8,"ms":10.1,"run":"after"},{"scene":"fleet","t":12.0,"ms":8.4,"run":"after"},{"scene":"fleet","t":12.2,"ms":8.7,"run":"after"},{"scene":"fleet","t":12.5,"ms":8.5,"run":"after"},{"scene":"fleet","t":12.8,"ms":8.5,"run":"after"},{"scene":"fleet","t":13.0,"ms":8.3,"run":"after"},{"scene":"fleet","t":13.2,"ms":8.5,"run":"after"},{"scene":"fleet","t":13.5,"ms":8.4,"run":"after"},{"scene":"fleet","t":13.8,"ms":10.2,"run":"after"},{"scene":"fleet","t":14.0,"ms":10.0,"run":"after"},{"scene":"fleet","t":14.2,"ms":9.9,"run":"after"},{"scene":"fleet","t":14.5,"ms":9.3,"run":"after"},{"scene":"fleet","t":14.8,"ms":10.2,"run":"after"},{"scene":"fleet","t":15.0,"ms":10.2,"run":"after"},{"scene":"fleet","t":15.2,"ms":9.8,"run":"after"},{"scene":"fleet","t":15.5,"ms":9.1,"run":"after"},{"scene":"fleet","t":15.8,"ms":10.4,"run":"after"},{"scene":"fleet","t":16.0,"ms":10.8,"run":"after"},{"scene":"fleet","t":16.2,"ms":10.1,"run":"after"},{"scene":"fleet","t":16.5,"ms":8.8,"run":"after"},{"scene":"fleet","t":16.8,"ms":8.6,"run":"after"},{"scene":"fleet","t":17.0,"ms":10.1,"run":"after"},{"scene":"fleet","t":17.2,"ms":10.1,"run":"after"},{"scene":"fleet","t":17.5,"ms":10.0,"run":"after"},{"scene":"fleet","t":17.8,"ms":8.9,"run":"after"},{"scene":"fleet","t":18.0,"ms":8.5,"run":"after"},{"scene":"fleet","t":18.2,"ms":8.6,"run":"after"},{"scene":"fleet","t":18.5,"ms":8.5,"run":"after"},{"scene":"fleet","t":18.8,"ms":8.6,"run":"after"},{"scene":"fleet","t":19.0,"ms":9.0,"run":"after"},{"scene":"fleet","t":19.2,"ms":12.5,"run":"after"},{"scene":"fleet","t":19.5,"ms":8.5,"run":"after"},{"scene":"fleet","t":19.8,"ms":8.4,"run":"after"},{"scene":"fleet","t":20.0,"ms":8.5,"run":"after"},{"scene":"fleet","t":20.2,"ms":8.6,"run":"after"},{"scene":"fleet","t":20.5,"ms":8.5,"run":"after"},{"scene":"fleet","t":20.8,"ms":8.4,"run":"after"},{"scene":"fleet","t":21.0,"ms":9.0,"run":"after"},{"scene":"fleet","t":21.2,"ms":8.5,"run":"after"},{"scene":"fleet","t":21.5,"ms":8.4,"run":"after"},{"scene":"fleet","t":21.8,"ms":8.9,"run":"after"},{"scene":"fleet","t":22.0,"ms":10.0,"run":"after"},{"scene":"fleet","t":22.2,"ms":10.2,"run":"after"},{"scene":"fleet","t":22.5,"ms":10.1,"run":"after"},{"scene":"fleet","t":22.8,"ms":8.8,"run":"after"},{"scene":"fleet","t":23.0,"ms":11.0,"run":"after"},{"scene":"fleet","t":23.2,"ms":11.1,"run":"after"},{"scene":"fleet","t":23.5,"ms":10.9,"run":"after"},{"scene":"fleet","t":23.8,"ms":8.8,"run":"after"},{"scene":"fleet","t":24.0,"ms":8.7,"run":"after"},{"scene":"fleet","t":24.2,"ms":10.1,"run":"after"},{"scene":"fleet","t":24.5,"ms":10.0,"run":"after"},{"scene":"fleet","t":24.8,"ms":10.1,"run":"after"},{"scene":"fleet","t":25.0,"ms":11.9,"run":"after"},{"scene":"fleet","t":25.2,"ms":11.9,"run":"after"},{"scene":"fleet","t":25.5,"ms":11.6,"run":"after"},{"scene":"fleet","t":25.8,"ms":8.6,"run":"after"},{"scene":"fleet","t":26.0,"ms":8.4,"run":"after"},{"scene":"fleet","t":26.2,"ms":8.6,"run":"after"},{"scene":"fleet","t":26.5,"ms":8.9,"run":"after"},{"scene":"fleet","t":26.8,"ms":9.0,"run":"after"},{"scene":"fleet","t":27.0,"ms":13.4,"run":"after"},{"scene":"fleet","t":27.2,"ms":11.9,"run":"after"},{"scene":"fleet","t":27.5,"ms":9.1,"run":"after"},{"scene":"fleet","t":27.8,"ms":9.5,"run":"after"},{"scene":"fleet","t":28.0,"ms":8.5,"run":"after"},{"scene":"fleet","t":28.2,"ms":9.5,"run":"after"},{"scene":"fleet","t":28.5,"ms":10.2,"run":"after"},{"scene":"fleet","t":28.8,"ms":9.2,"run":"after"},{"scene":"fleet","t":29.0,"ms":10.0,"run":"after"},{"scene":"fleet","t":29.2,"ms":10.2,"run":"after"},{"scene":"fleet","t":29.5,"ms":9.6,"run":"after"},{"scene":"fleet","t":29.8,"ms":10.8,"run":"after"}]},"facet":{"field":"scene","type":"nominal","title":null},"columns":2,"spec":{"width":380,"height":110,"layer":[{"mark":{"type":"line","strokeWidth":1},"encoding":{"x":{"field":"t","type":"quantitative","title":"play time, s"},"y":{"field":"ms","type":"quantitative","title":"worst frame in the bucket, ms","scale":{"type":"log","domain":[1,2000],"clamp":true},"axis":{"values":[1,4,16.7,33,100,500,2000]}},"color":{"field":"run","type":"nominal","title":null}}},{"mark":{"type":"rule","strokeDash":[4,3],"color":"#d33"},"encoding":{"y":{"datum":16.666666666666668}}}]},"resolve":{"scale":{"x":"independent"}}}
```

```vegalite
{"$schema":"https://vega.github.io/schema/vega-lite/v5.json","title":"Per-system cost (mean per frame, main thread)","data":{"values":[{"scene":"fleet","what":"physics::physics_step","ms":7.185},{"scene":"fleet","what":"render encode+submit","ms":1.042},{"scene":"fleet","what":"vehicle::apply_vehicle_controls","ms":0.196},{"scene":"fleet","what":"client draw_list","ms":0.106},{"scene":"fleet","what":"sim (outside systems)","ms":0.039},{"scene":"fleet","what":"client meshes","ms":0.026},{"scene":"fleet","what":"vehicle::impact_boost","ms":0.023},{"scene":"fleet","what":"physics::sync_transforms","ms":0.009},{"scene":"fleet","what":"client props_vfx","ms":0.009},{"scene":"fleet","what":"fleet30::govern","ms":0.004},{"scene":"fleet","what":"app::copy_prev_transforms","ms":0.004},{"scene":"fleet","what":"scenarios::scripted_inputs","ms":0.003}]},"facet":{"field":"scene","type":"nominal","title":null},"columns":2,"spec":{"width":230,"height":{"step":13},"mark":{"type":"bar","color":"#4c78a8"},"encoding":{"y":{"field":"what","type":"nominal","sort":"-x","title":null},"x":{"field":"ms","type":"quantitative","title":"mean ms per frame"}}},"resolve":{"scale":{"y":"independent","x":"independent"}}}
```

### Inside the systems

Spans inside systems (already counted in their system above): the mean and the worst frame, ms.

| Span | Scene | Mean ms | Worst ms |
| --- | --- | --- | --- |
| `physics rapier step` | fleet | 7.089 | 10.8 |
| `physics ray springs` | fleet | 0.086 | 0.2 |

### Where the time goes

The largest main-thread costs per scene: the mean over every steady frame, and the mean over the frames above 16.7 ms.

**fleet** (0 frames over budget)

| What | Mean ms | Mean ms in spikes |
| --- | --- | --- |
| `physics::physics_step` | 7.185 | – |
| `render encode+submit` | 1.042 | – |
| `vehicle::apply_vehicle_controls` | 0.196 | – |
| `client draw_list` | 0.106 | – |
| `sim (outside systems)` | 0.039 | – |
| `client meshes` | 0.026 | – |
| `vehicle::impact_boost` | 0.023 | – |
| `physics::sync_transforms` | 0.009 | – |
| `client props_vfx` | 0.009 | – |
| `fleet30::govern` | 0.004 | – |

### Spike sources

Every steady frame above 16.7 ms, grouped by its largest cost.

| Largest cost | Frames | Scenes | Its mean ms | Worst frame ms |
| --- | --- | --- | --- | --- |

<details><summary>Every frame over budget</summary>

| Scene | Frame | Tick | Cost ms | Top three |
| --- | --- | --- | --- | --- |

</details>


!!! info "Differences from Plane (FATE-131)"
    - **The fix is in Rapier, not in Fate's job system.** The fleet's cost was the solver doing
      three times the work, not work waiting on a thread, so no amount of parallelism would have
      removed it. Rapier's own `parallel` feature was tried and is slower here (step p50 10.4 ms
      against 6.9 ms).
    - **Rapier is vendored, not depended on from crates.io**, and the patch stays in this
      repository only (the owner's decision: it is not offered upstream). If a rapier3d release
      solves multibody scenes per group, drop it: remove the `[patch.crates-io]` entry and
      `third_party/rapier3d`, then run the goldens (see `third_party/rapier3d/VENDORED.md`).
