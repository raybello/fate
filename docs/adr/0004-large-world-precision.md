# 0004: Large-world precision

- **Status:** Accepted (merged with FATE-19)
- **Date:** 2026-12-26
- **Deciders:** Tiny (lead), on behalf of the owner
- **Plane:** FATE-19; spec [Phase 0 §10](../specs/phase0.md); conventions page 05 (units and space)

## Context

Fate's worlds are kilometres across, but the simulation runs in f32. An f32 has a 24-bit
mantissa, so the spacing between representable positions grows with distance from the
origin:

$$
\Delta x(d) = 2^{\lfloor \log_2 d \rfloor - 23}
$$

| Distance from origin | Position spacing (ulp) |
| --- | --- |
| 1 km | 0.06 mm |
| 4 km | 0.24 mm |
| 20 km | 1.95 mm |

Contacts and joints compute differences of world positions, so millimetre spacing at
20 km turns into millimetre errors in joint anchors and contacts. Spec 06a §10 sets the
budgets:

- wheel jitter under 1 mm after a 20 km straight drive;
- an origin shift under 0.5 ms with 1,000 bodies;
- no hash divergence between two runs.

The candidates are a floating origin in f32 (conventions page 05: "re-centres every 1 km")
and double-precision physics with `rapier3d-f64`.

## Options

| Option | For | Against |
| --- | --- | --- |
| **Floating origin, f32** | Positions stay within 1,024 m of the origin, so f32 spacing stays at or below 0.06 mm. No new dependencies. The trait, ECS, renderer and wasm build stay f32. Matches conventions page 05 and the network format (i64 chunks plus an f32 offset) | Every system that keeps sim-space positions must apply shifts on the same tick. Each shift costs a broad-phase refit. Geometry must be authored in chunk-sized pieces |
| **f64 physics (`rapier3d-f64`)** | No shifts. Precision stays fine out to planetary distances | Measured +5% step time and +52% memory on the bench scene. The precision only reaches the game if the trait, ECS components, network and saves also go f64. The renderer still needs camera-relative f32. A second Rapier crate to pin, and its cross-platform determinism is unmeasured |
| Hybrid (f64 physics, f32 everywhere else) | Physics internals stay precise | Everything crossing the f32 seam loses the precision again; this is what the f64 benchmark measured |

## Decision

**Keep f32 with a floating origin.** The world re-centres when the focus body is more
than 1,024 m from the origin, by a whole number of 16 m chunks, on a tick boundary, in
handle order. This confirms conventions page 05 as written.

## Evidence

### `test.longdrive`: 20 km at 108 km/h

The test vehicle is a rigid four-wheel car: a 700 kg frame and four ball wheels on
motorised hinges. The road is stepped 512 m tiles laid along −Z. The full 25-body pickup is
not used here, because its own solver drift is centimetres at speed (FATE-13 and
FATE-101), which would hide millimetre precision effects. Both runs are identical except
for the floating origin. Numbers are from `cargo run -p fate-game --release --example
longdrive`.

| Metric | Floating origin | Fixed origin | Budget |
| --- | --- | --- | --- |
| Distance driven | 20.27 km | 20.29 km | ≥ 20 km |
| Farthest point from the sim origin | 1,024 m | 20,291 m | – |
| Origin shifts | 19 | 0 | – |
| Wheel contact jitter, max (deviation from the 1 s mean, seams excluded) | 0.008 mm | 0.003 mm | < 1 mm ✅ |
| Wheel contact jitter, max over the last km | 0.005 mm | 0.003 mm | < 1 mm ✅ |
| Joint error (hinge anchor separation), first km | 0.43 mm | 0.43 mm | – |
| **Joint error, last km** | **0.82 mm** | **1.98 mm** | < 1 mm (FATE-19 test) |
| Two runs, hashes every 600 ticks | identical | identical | identical ✅ |

Vertical wheel jitter stays in micrometres in both runs, because heights stay near
zero. The precision loss shows in the horizontal geometry. Without the floating origin,
joint error in the last kilometre (1.98 mm) matches the f32 spacing at 20 km (1.95 mm).
With it, joint error stays under 1 mm at 20 km.

Seams: each road tile steps 3 cm below the last. A rolling ball wheel in Rapier runs up
to about 2 cm below the surface at 30 m/s, and at flush seams it caught the next tile's
vertical face and launched the car. The jitter statistics skip the 2 s after each seam
(4,800 of 41,265 cruise ticks).

```vegalite
{
  "width": "container", "height": 170,
  "data": {"values": [
    {"run": "Floating origin", "km": "first km", "mm": 0.427},
    {"run": "Floating origin", "km": "last km (20 km out)", "mm": 0.819},
    {"run": "Fixed origin", "km": "first km", "mm": 0.427},
    {"run": "Fixed origin", "km": "last km (20 km out)", "mm": 1.976}
  ]},
  "layer": [
    {
      "mark": {"type": "bar", "cornerRadiusEnd": 3},
      "encoding": {
        "y": {"field": "km", "type": "nominal", "title": null},
        "yOffset": {"field": "run"},
        "x": {"field": "mm", "type": "quantitative", "title": "max joint error (mm)", "scale": {"domain": [0, 2.2]}},
        "color": {"field": "run", "type": "nominal", "scale": {"domain": ["Floating origin", "Fixed origin"], "range": ["#2a78d6", "#eb6834"]}, "legend": {"orient": "top", "title": null}},
        "tooltip": [{"field": "run"}, {"field": "km"}, {"field": "mm", "format": ".2f"}]
      }
    },
    {
      "mark": {"type": "rule", "strokeDash": [4, 3], "color": "#0b0b0b"},
      "data": {"values": [{"budget": 1.0}]},
      "encoding": {"x": {"field": "budget", "type": "quantitative"}}
    }
  ]
}
```

### Shift cost

Measured on `bench.vehicles30`: 1,051 bodies, including the terrain body with 1,028
colliders.

| Measure | Time | Budget |
| --- | --- | --- |
| `shift_origin` call | 0.008 ms median, 0.009 ms max | – |
| Extra cost of the first step after a shift (broad-phase refit of every moved collider) | +0.45 ms median, +0.85 ms worst (3.81 ms against 3.36 ms) | – |
| **Total per shift** | **≈ 0.46 ms median** | < 0.5 ms ✅ (median; worst case 0.86 ms) |

A shift happens about once per kilometre: every 34 s at 108 km/h.

### f64 comparison (`crates/bench-f64`)

`bench.vehicles30` on `rapier3d` (f32) and `rapier3d-f64`, 3,600 ticks on one Apple M1
Pro core, at the origin and with the whole scene moved 20 km out. The f64 backend is the
same wrapper with f32↔f64 conversion at the trait boundary.

| Engine | Scene position | Step p50 | Step p99 | Peak RSS | Max joint drift |
| --- | --- | --- | --- | --- | --- |
| rapier3d (f32) | origin | 4.64 ms | 5.34 ms | 25 MB | 24.4 mm |
| rapier3d (f32) | 20 km out | 4.63 ms | 5.40 ms | 26 MB | 24.3 mm |
| rapier3d-f64 | origin | 4.88 ms | 5.65 ms | 39 MB | 35.4 mm |
| rapier3d-f64 | 20 km out | 4.90 ms | 5.74 ms | 39 MB | 33.1 mm |

```vegalite
{
  "width": "container", "height": 120,
  "data": {"values": [
    {"measure": "step p50", "pct": 5.2},
    {"measure": "step p99", "pct": 5.8},
    {"measure": "peak RSS", "pct": 52.4}
  ]},
  "mark": {"type": "bar", "cornerRadiusEnd": 3, "color": "#eb6834"},
  "encoding": {
    "y": {"field": "measure", "type": "nominal", "title": null, "sort": null},
    "x": {"field": "pct", "type": "quantitative", "title": "rapier3d-f64 cost relative to rapier3d f32 (%)"},
    "tooltip": [{"field": "measure"}, {"field": "pct", "format": ".1f", "title": "+%"}]
  }
}
```

- **Cost:** f64 is about 5% slower at p50, 6% at p99, and uses 52% more memory.
- **Benefit on this scene:** at 20 km, f32 drift is unchanged, because the scene's
  centimetre-scale solver drift dominates. f64 is not more accurate here either.
- **Where f64 would help:** only for millimetre effects, which the floating origin
  already handles at lower cost.

Static renders of both charts, for viewers without the charts plugin:
[joint error](../assets/img/adr-0004-joint-error.svg) and
[f64 cost](../assets/img/adr-0004-f64-cost.svg).

## Consequences

- **Already in place:**
  - `fate_core::origin` provides `CHUNK_SIZE`, `WorldOrigin`, `FloatingOrigin`, `WorldPos` and `chunk_offset`.
  - `fate_game::origin` provides the shift system, `Focus` and `LastShift`.
  - `PhysicsWorld::shift_origin` is part of the trait, with Rapier and Jolt implementations.
  - `test.longdrive` runs in the required test job, and a 4,800-tick golden replay with two shifts runs in the golden job.
- **Shift rules:** shifts happen in `FixedPostUpdate`, after the physics step, and always by
  whole chunks, so chunk-aligned fixed geometry stays bit-exact.
- **Systems with their own positions:** cameras and chunk transforms (FATE-17 renderer,
  world streaming) must subtract `LastShift.offset` on the tick it changes. Large static
  geometry must be built in chunk-sized pieces, because one collider whose local
  coordinates reach kilometres loses precision no matter where the origin is.
- **Networking (Phase 3, out of scope here):** server and clients must shift on the same tick.
  Positions on the wire are already i64 chunks plus an f32 offset (`WorldPos`).
- **The f64 comparison** stays runnable: `crates/bench-f64`, excluded from the workspace,
  runs weekly and on demand in `.github/workflows/precision.yml`.
- **Conventions page 05** needs no change.

## Revisit when

- A design needs precise physics across distances that one world can't re-centre around,
  for example two players simulated together 10 km apart on one server.
- The worst-case refit after a shift (0.86 ms) matters once the full per-tick budget is
  tight. Rapier could refit incrementally, or shifts could be spread across ticks.
