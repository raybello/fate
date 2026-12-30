# 0005: Impact solver boost

- **Status:** Accepted
- **Date:** 2026-12-26
- **Deciders:** Tiny (lead), under the owner's Phase 1 delegation
- **Plane:** FATE-106

## Context

In an 80 km/h wall impact (`test.pickup.crash`), the pickup's rigid frame
stops within one step. With the default solver effort (6 PGS iterations per
outer step), the impulse does not propagate through the 215 kg bed's fixed
joint and the rear arms' pivots in that step. The peak joint error was
bimodal: 1–2 mm, or 39–59 mm after any small tuning change. The limit is
2 cm (06b §2). Panel breakage and contact ordering are not the cause: with
impact breakage switched off, the spikes are identical.

More solver iterations remove the spike, but a flat increase does not
scale. One extra iteration costs 0.106 ms per pickup, so 30 art pickups
would add about 3 ms against the 8 ms 30-vehicle budget once FATE-109 puts
real vehicles in the bench.

## Options

| Option | For | Against |
| --- | --- | --- |
| A. One extra solver iteration all the time | Simple; 6.9 mm worst case | 0.355 ms per pickup, against a 0.25 ms budget; does not scale |
| B. Keep 0.25 ms and accept the bimodal error | Free | Fragile; damage (FATE-31) builds on crash behaviour |
| C. Raise global solver iterations | Fixes everything | Changes every golden hash and the bench cost |
| **D. Event-driven impact boost** | Costs only around impacts; deterministic; off by default | One additive trait method; a look-ahead shape cast per vehicle per tick |

## Decision

**D.** `PhysicsWorld` gains an additive method,
`set_extra_solver_iterations(body, n)`. It has a no-op default; Rapier maps it
to the body's `additional_solver_iterations`. `BodyDesc` gains a matching
`extra_solver_iterations` field (default 0). The game raises every attached
part of a vehicle to `iterations` (2) for `ticks` (30) when any of these
happens:

- **Look-ahead:** above 8 m/s, a vehicle-sized box swept along the velocity
  for 0.3 s hits terrain face-on (normal within 45° of the travel).
- **Contact:** a frame or bed contact impulse exceeds 1,500 N·s in a substep.
- **Δv:** the frame's velocity changes by more than 3 m/s in one tick.

The boost then drops back to 0. The look-ahead is what makes it work: every
spike happens inside the impact step itself, so a trigger after the fact is
too late. All the numbers live in the vehicle file (`impact_boost`).

## Consequences

- **Steady driving is unchanged** at 0.246 ms per pickup (p50). Through a
  crash, about 80 ticks (1.3 s) run at about 0.5 ms.
- **The trigger is sim state** (contacts, velocities and a shape cast), so
  it is deterministic and replays agree. No golden hash changed.
- **Vehicle-against-vehicle hits** are caught only by the contact and Δv
  triggers, a tick late, because the look-ahead only sees terrain. FATE-109
  revisits this with many vehicles.
- **Jolt** ignores the method; its default solver effort is higher anyway.

## Amendment: the boost in scenes with many vehicles (FATE-131, 2026-12-28)

The boost turned out to cost every vehicle, not one. Rapier 0.36 splits extra
solver iterations per contact or joint group ("substep solve-groups"), but a
scene with any multibody joint was solved as one group at the largest extra
count (`staged_island_solver/init.rs`: "generic tables not group-major yet").
Every vehicle's wheel hubs are multibody revolutes. So in `bench.fleet30`,
one boosted vehicle made all 30 run 1 + 2 = 3 times the substeps, and the step
went from about 7 ms to 19–25 ms once the lanes touched (tick 840 onward).

**Decision:** rapier3d 0.36.1 is vendored under `third_party/rapier3d` with
one patch, through `[patch.crates-io]`. Each generic (multibody) element, which
covers multibody roots, generic joints and generic contacts, is tagged with the
solve-group that owns its bodies and solved in that group's substep loop. A
multibody's links always share one group, since the groups' union-find follows
multibody links. The boost then costs only the boosted vehicle and whatever it
is jointed to or touching. `enhanced-determinism` stays on. A single-group step
is unchanged, bit for bit.

- **Golden:** `pickup_crash` moves from tick 840, the crash. The hood and the
  left fender break off there, and as separate groups they now run the base
  substep count instead of the boosted one. Approved by the owner.
- **Test:** `crates/game/tests/solver_groups.rs`. A pickup in another lane is
  bit-identical with and without a boost on the first, and the run repeats
  exactly. Pristine 0.36.1 fails it.
- **To drop the patch:** once a rapier3d release solves multibody scenes in
  per-group substeps, remove the `[patch.crates-io]` entry and
  `third_party/rapier3d`, then run `scripts/ci/golden.sh`. The patch stays in
  this repository; the owner chose not to offer it upstream.

## Amendment: cheaper joints, same results (FATE-66, 2026-12-29)

The boost triples the substeps of a vehicle that hits something hard, so on the 30-player server
the slow ticks were the ones with boosted vehicles. The boost stays. Its cost came down instead:
a second patch to the vendored rapier3d solves the serial joints four at a time.

- **Rapier's own wide joints do not help here.** They start at 64 joints of one colour, and they
  order a joint's rows differently, which gives another result.
- **The patch keeps the scalar rows and their order.** It gives each joint a level, one above the
  highest level already used by its two bodies. Joints of one level share no body, so solving four
  of them together does the same arithmetic on every body in the same order.
- **Golden:** none moves. The numbers are in [the load report](../perf/phase-3-load.md).

## Evidence

The ten-variant crash sweep (`crates/game/tests/crash_sweep.rs`, run in CI):

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "test.pickup.crash: peak joint error across ten small tuning changes, without and with the impact solver boost",
  "width": "container",
  "height": 260,
  "data": {"values": [
{"variant": "base", "run": "without boost", "mm": 1.6},
{"variant": "base", "run": "with boost (shipping)", "mm": 0.34},
{"variant": "final 3.9", "run": "without boost", "mm": 1.2},
{"variant": "final 3.9", "run": "with boost (shipping)", "mm": 0.37},
{"variant": "final 4.0", "run": "without boost", "mm": 1.3},
{"variant": "final 4.0", "run": "with boost (shipping)", "mm": 0.7},
{"variant": "final 4.2", "run": "without boost", "mm": 45.3},
{"variant": "final 4.2", "run": "with boost (shipping)", "mm": 1.03},
{"variant": "final 4.3", "run": "without boost", "mm": 1.6},
{"variant": "final 4.3", "run": "with boost (shipping)", "mm": 1.26},
{"variant": "bed −25 kg", "run": "without boost", "mm": 1.3},
{"variant": "bed −25 kg", "run": "with boost (shipping)", "mm": 0.61},
{"variant": "bed +25 kg", "run": "without boost", "mm": 39.3},
{"variant": "bed +25 kg", "run": "with boost (shipping)", "mm": 0.34},
{"variant": "bed +50 kg", "run": "without boost", "mm": 59.3},
{"variant": "bed +50 kg", "run": "with boost (shipping)", "mm": 1.27},
{"variant": "arms 35 kg", "run": "without boost", "mm": 42.3},
{"variant": "arms 35 kg", "run": "with boost (shipping)", "mm": 1.27},
{"variant": "arms 45 kg", "run": "without boost", "mm": 47.2},
{"variant": "arms 45 kg", "run": "with boost (shipping)", "mm": 1.43}
  ]},
  "layer": [
    {"mark": {"type": "bar", "tooltip": true},
     "encoding": {"x": {"field": "variant", "type": "nominal", "sort": null, "title": null, "axis": {"labelAngle": -30}},
                  "xOffset": {"field": "run"},
                  "y": {"field": "mm", "type": "quantitative", "title": "Peak joint error (mm)"},
                  "color": {"field": "run", "type": "nominal", "title": null}}},
    {"mark": {"type": "rule", "strokeDash": [4, 4], "color": "#c0392b"}, "encoding": {"y": {"datum": 20}}}
  ]
}
```

Step time per tick through the crash. The boost runs from tick 775 (look-ahead)
to 889:

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "test.pickup.crash: step time per tick through the wall impact (median of 5 runs)",
  "width": "container",
  "height": 240,
  "data": {"values": [
{"tick": 700, "ms": 0.248, "boosted": false},
{"tick": 701, "ms": 0.247, "boosted": false},
{"tick": 702, "ms": 0.247, "boosted": false},
{"tick": 703, "ms": 0.246, "boosted": false},
{"tick": 704, "ms": 0.246, "boosted": false},
{"tick": 705, "ms": 0.246, "boosted": false},
{"tick": 706, "ms": 0.246, "boosted": false},
{"tick": 707, "ms": 0.246, "boosted": false},
{"tick": 708, "ms": 0.249, "boosted": false},
{"tick": 709, "ms": 0.246, "boosted": false},
{"tick": 710, "ms": 0.252, "boosted": false},
{"tick": 711, "ms": 0.246, "boosted": false},
{"tick": 712, "ms": 0.246, "boosted": false},
{"tick": 713, "ms": 0.246, "boosted": false},
{"tick": 714, "ms": 0.247, "boosted": false},
{"tick": 715, "ms": 0.247, "boosted": false},
{"tick": 716, "ms": 0.246, "boosted": false},
{"tick": 717, "ms": 0.249, "boosted": false},
{"tick": 718, "ms": 0.248, "boosted": false},
{"tick": 719, "ms": 0.248, "boosted": false},
{"tick": 720, "ms": 0.246, "boosted": false},
{"tick": 721, "ms": 0.246, "boosted": false},
{"tick": 722, "ms": 0.246, "boosted": false},
{"tick": 723, "ms": 0.246, "boosted": false},
{"tick": 724, "ms": 0.246, "boosted": false},
{"tick": 725, "ms": 0.246, "boosted": false},
{"tick": 726, "ms": 0.246, "boosted": false},
{"tick": 727, "ms": 0.247, "boosted": false},
{"tick": 728, "ms": 0.247, "boosted": false},
{"tick": 729, "ms": 0.246, "boosted": false},
{"tick": 730, "ms": 0.248, "boosted": false},
{"tick": 731, "ms": 0.246, "boosted": false},
{"tick": 732, "ms": 0.246, "boosted": false},
{"tick": 733, "ms": 0.246, "boosted": false},
{"tick": 734, "ms": 0.246, "boosted": false},
{"tick": 735, "ms": 0.246, "boosted": false},
{"tick": 736, "ms": 0.246, "boosted": false},
{"tick": 737, "ms": 0.246, "boosted": false},
{"tick": 738, "ms": 0.246, "boosted": false},
{"tick": 739, "ms": 0.248, "boosted": false},
{"tick": 740, "ms": 0.249, "boosted": false},
{"tick": 741, "ms": 0.249, "boosted": false},
{"tick": 742, "ms": 0.246, "boosted": false},
{"tick": 743, "ms": 0.246, "boosted": false},
{"tick": 744, "ms": 0.246, "boosted": false},
{"tick": 745, "ms": 0.249, "boosted": false},
{"tick": 746, "ms": 0.249, "boosted": false},
{"tick": 747, "ms": 0.246, "boosted": false},
{"tick": 748, "ms": 0.248, "boosted": false},
{"tick": 749, "ms": 0.246, "boosted": false},
{"tick": 750, "ms": 0.249, "boosted": false},
{"tick": 751, "ms": 0.247, "boosted": false},
{"tick": 752, "ms": 0.248, "boosted": false},
{"tick": 753, "ms": 0.248, "boosted": false},
{"tick": 754, "ms": 0.246, "boosted": false},
{"tick": 755, "ms": 0.246, "boosted": false},
{"tick": 756, "ms": 0.248, "boosted": false},
{"tick": 757, "ms": 0.246, "boosted": false},
{"tick": 758, "ms": 0.248, "boosted": false},
{"tick": 759, "ms": 0.248, "boosted": false},
{"tick": 760, "ms": 0.248, "boosted": false},
{"tick": 761, "ms": 0.246, "boosted": false},
{"tick": 762, "ms": 0.246, "boosted": false},
{"tick": 763, "ms": 0.248, "boosted": false},
{"tick": 764, "ms": 0.249, "boosted": false},
{"tick": 765, "ms": 0.248, "boosted": false},
{"tick": 766, "ms": 0.249, "boosted": false},
{"tick": 767, "ms": 0.249, "boosted": false},
{"tick": 768, "ms": 0.247, "boosted": false},
{"tick": 769, "ms": 0.249, "boosted": false},
{"tick": 770, "ms": 0.248, "boosted": false},
{"tick": 771, "ms": 0.248, "boosted": false},
{"tick": 772, "ms": 0.248, "boosted": false},
{"tick": 773, "ms": 0.249, "boosted": false},
{"tick": 774, "ms": 0.249, "boosted": false},
{"tick": 775, "ms": 0.265, "boosted": true},
{"tick": 776, "ms": 0.471, "boosted": true},
{"tick": 777, "ms": 0.466, "boosted": true},
{"tick": 778, "ms": 0.465, "boosted": true},
{"tick": 779, "ms": 0.462, "boosted": true},
{"tick": 780, "ms": 0.463, "boosted": true},
{"tick": 781, "ms": 0.466, "boosted": true},
{"tick": 782, "ms": 0.468, "boosted": true},
{"tick": 783, "ms": 0.460, "boosted": true},
{"tick": 784, "ms": 0.465, "boosted": true},
{"tick": 785, "ms": 0.462, "boosted": true},
{"tick": 786, "ms": 0.463, "boosted": true},
{"tick": 787, "ms": 0.463, "boosted": true},
{"tick": 788, "ms": 0.461, "boosted": true},
{"tick": 789, "ms": 0.460, "boosted": true},
{"tick": 790, "ms": 0.463, "boosted": true},
{"tick": 791, "ms": 0.463, "boosted": true},
{"tick": 792, "ms": 0.459, "boosted": true},
{"tick": 793, "ms": 0.469, "boosted": true},
{"tick": 794, "ms": 0.463, "boosted": true},
{"tick": 795, "ms": 0.466, "boosted": true},
{"tick": 796, "ms": 0.729, "boosted": true},
{"tick": 797, "ms": 0.655, "boosted": true},
{"tick": 798, "ms": 0.603, "boosted": true},
{"tick": 799, "ms": 0.584, "boosted": true},
{"tick": 800, "ms": 0.560, "boosted": true},
{"tick": 801, "ms": 0.529, "boosted": true},
{"tick": 802, "ms": 0.522, "boosted": true},
{"tick": 803, "ms": 0.512, "boosted": true},
{"tick": 804, "ms": 0.516, "boosted": true},
{"tick": 805, "ms": 0.509, "boosted": true},
{"tick": 806, "ms": 0.494, "boosted": true},
{"tick": 807, "ms": 0.486, "boosted": true},
{"tick": 808, "ms": 0.470, "boosted": true},
{"tick": 809, "ms": 0.462, "boosted": true},
{"tick": 810, "ms": 0.467, "boosted": true},
{"tick": 811, "ms": 0.466, "boosted": true},
{"tick": 812, "ms": 0.466, "boosted": true},
{"tick": 813, "ms": 0.469, "boosted": true},
{"tick": 814, "ms": 0.461, "boosted": true},
{"tick": 815, "ms": 0.469, "boosted": true},
{"tick": 816, "ms": 0.458, "boosted": true},
{"tick": 817, "ms": 0.454, "boosted": true},
{"tick": 818, "ms": 0.457, "boosted": true},
{"tick": 819, "ms": 0.450, "boosted": true},
{"tick": 820, "ms": 0.450, "boosted": true},
{"tick": 821, "ms": 0.457, "boosted": true},
{"tick": 822, "ms": 0.455, "boosted": true},
{"tick": 823, "ms": 0.464, "boosted": true},
{"tick": 824, "ms": 0.486, "boosted": true},
{"tick": 825, "ms": 0.454, "boosted": true},
{"tick": 826, "ms": 0.454, "boosted": false},
{"tick": 827, "ms": 0.253, "boosted": false},
{"tick": 828, "ms": 0.248, "boosted": false},
{"tick": 829, "ms": 0.247, "boosted": false},
{"tick": 830, "ms": 0.246, "boosted": false},
{"tick": 831, "ms": 0.249, "boosted": false},
{"tick": 832, "ms": 0.250, "boosted": false},
{"tick": 833, "ms": 0.248, "boosted": false},
{"tick": 834, "ms": 0.248, "boosted": false},
{"tick": 835, "ms": 0.254, "boosted": false},
{"tick": 836, "ms": 0.246, "boosted": false},
{"tick": 837, "ms": 0.246, "boosted": false},
{"tick": 838, "ms": 0.237, "boosted": false},
{"tick": 839, "ms": 0.240, "boosted": false},
{"tick": 840, "ms": 0.236, "boosted": false},
{"tick": 841, "ms": 0.239, "boosted": false},
{"tick": 842, "ms": 0.243, "boosted": false},
{"tick": 843, "ms": 0.243, "boosted": false},
{"tick": 844, "ms": 0.240, "boosted": false},
{"tick": 845, "ms": 0.241, "boosted": false},
{"tick": 846, "ms": 0.243, "boosted": false},
{"tick": 847, "ms": 0.240, "boosted": false},
{"tick": 848, "ms": 0.238, "boosted": false},
{"tick": 849, "ms": 0.242, "boosted": false},
{"tick": 850, "ms": 0.240, "boosted": false},
{"tick": 851, "ms": 0.242, "boosted": false},
{"tick": 852, "ms": 0.242, "boosted": false},
{"tick": 853, "ms": 0.240, "boosted": false},
{"tick": 854, "ms": 0.243, "boosted": false},
{"tick": 855, "ms": 0.240, "boosted": false},
{"tick": 856, "ms": 0.240, "boosted": false},
{"tick": 857, "ms": 0.248, "boosted": false},
{"tick": 858, "ms": 0.249, "boosted": false},
{"tick": 859, "ms": 0.242, "boosted": false},
{"tick": 860, "ms": 0.249, "boosted": true},
{"tick": 861, "ms": 0.447, "boosted": true},
{"tick": 862, "ms": 0.447, "boosted": true},
{"tick": 863, "ms": 0.452, "boosted": true},
{"tick": 864, "ms": 0.452, "boosted": true},
{"tick": 865, "ms": 0.444, "boosted": true},
{"tick": 866, "ms": 0.448, "boosted": true},
{"tick": 867, "ms": 0.452, "boosted": true},
{"tick": 868, "ms": 0.451, "boosted": true},
{"tick": 869, "ms": 0.450, "boosted": true},
{"tick": 870, "ms": 0.444, "boosted": true},
{"tick": 871, "ms": 0.451, "boosted": true},
{"tick": 872, "ms": 0.442, "boosted": true},
{"tick": 873, "ms": 0.442, "boosted": true},
{"tick": 874, "ms": 0.443, "boosted": true},
{"tick": 875, "ms": 0.442, "boosted": true},
{"tick": 876, "ms": 0.442, "boosted": true},
{"tick": 877, "ms": 0.435, "boosted": true},
{"tick": 878, "ms": 0.434, "boosted": true},
{"tick": 879, "ms": 0.435, "boosted": true},
{"tick": 880, "ms": 0.434, "boosted": true},
{"tick": 881, "ms": 0.435, "boosted": true},
{"tick": 882, "ms": 0.437, "boosted": true},
{"tick": 883, "ms": 0.438, "boosted": true},
{"tick": 884, "ms": 0.441, "boosted": true},
{"tick": 885, "ms": 0.434, "boosted": true},
{"tick": 886, "ms": 0.437, "boosted": true},
{"tick": 887, "ms": 0.439, "boosted": true},
{"tick": 888, "ms": 0.436, "boosted": true},
{"tick": 889, "ms": 0.438, "boosted": true},
{"tick": 890, "ms": 0.431, "boosted": false},
{"tick": 891, "ms": 0.235, "boosted": false},
{"tick": 892, "ms": 0.231, "boosted": false},
{"tick": 893, "ms": 0.235, "boosted": false},
{"tick": 894, "ms": 0.230, "boosted": false},
{"tick": 895, "ms": 0.230, "boosted": false},
{"tick": 896, "ms": 0.234, "boosted": false},
{"tick": 897, "ms": 0.232, "boosted": false},
{"tick": 898, "ms": 0.232, "boosted": false},
{"tick": 899, "ms": 0.232, "boosted": false}
  ]},
  "layer": [
    {"mark": {"type": "bar", "tooltip": true},
     "encoding": {"x": {"field": "tick", "type": "quantitative", "title": "Tick (impact at about 793)"},
                  "y": {"field": "ms", "type": "quantitative", "title": "Step time (ms)"},
                  "color": {"field": "boosted", "type": "nominal", "title": "Boosted"}}},
    {"mark": {"type": "rule", "strokeDash": [4, 4], "color": "#c0392b"}, "encoding": {"y": {"datum": 0.25}}}
  ]
}
```
