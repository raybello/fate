# core

`fate-core` is the base every other crate builds on (FATE-11, spec
[Phase 0 §2](../specs/phase0.md)). It holds:

- the fixed 60 Hz step with its accumulator and interpolation alpha;
- `Tick`;
- the ECS app shell on `bevy_ecs`;
- `Transform` and render interpolation;
- seeded RNG streams;
- stable state hashing;
- the glam math re-exports.

It has no internal dependencies.

| Item | What it is |
| --- | --- |
| `TICK_HZ`, `DT`, `DT_F64` | 60 Hz; `DT = 1/60` s as `f32` for gameplay, `DT_F64` for the accumulator |
| `Tick(u32)` | Tick counter; `next()` wraps, `seconds()` converts. Also an ECS resource holding completed ticks |
| `FixedStep` | Accumulator: `advance(frame_dt) -> u32`, `alpha()`, `tick()`; at most `MAX_STEPS_PER_FRAME = 5` ticks per frame (tunable) |
| `Transform`, `PrevTransform` | Pose components (`pos: Vec3`, `rot: Quat`) |
| `interp(prev, cur, alpha)` | Lerp position, slerp rotation |
| `App` | `world`, `fixed` and `frame` schedules; `run_frame(frame_dt)` and headless `step_ticks(n)` |
| `FrameTime` | Resource for frame systems: `frame_dt`, `alpha`, `ticks_this_frame` |
| `InputFrame`, `CurrentInputs` | One player's quantised input for a tick (throttle, brake, steer, buttons, aim), and the resource holding this tick's inputs |
| `rng::stream(seed, id)` | `Pcg64Mcg` for `(world seed, stream id)` |
| `hash::state_hash`, `StateHasher` | xxh3-64 over canonical little-endian bytes |
| `math`, `Vec3`, `Quat`, … | glam re-exports |

## The loop

```mermaid
flowchart TD
  frame["App::run_frame(frame_dt)"] --> adv["FixedStep::advance(frame_dt)<br/>acc += frame_dt<br/>n = min(⌊acc / DT⌋, 5)"]
  adv --> more{"n ticks left?"}
  more -- yes --> ts["TickStart<br/>PrevTransform ← Transform"]
  ts --> pre["FixedPreUpdate<br/>read input"]
  pre --> upd["FixedUpdate<br/>game rules, then physics"]
  upd --> post["FixedPostUpdate<br/>damage, events"]
  post --> inc["Tick += 1"]
  inc --> more
  more -- no --> ft["FrameTime { alpha = acc / DT }"]
  ft --> fr["Frame schedule<br/>render: interp(prev, cur, alpha)<br/>audio, UI"]
```

Servers and `fate-sim-run` call `step_ticks(n)` instead. It runs the fixed
schedule directly, with no real time and no frame schedule, so a headless run
of N ticks is identical to N ticks driven by frames.

## Schedules

| Schedule / set | Runs | Owner | Contents |
| --- | --- | --- | --- |
| `FixedMain` › `TickStart` | every tick, first | core | Copy `Transform` into `PrevTransform` |
| `FixedMain` › `FixedPreUpdate` | every tick | game, net | Read input frames for this tick |
| `FixedMain` › `FixedUpdate` | every tick | game, sim | Game rules, then the physics step (4 substeps) |
| `FixedMain` › `FixedPostUpdate` | every tick | game | Damage, part loss, events |
| `Frame` | once per frame | render, audio, ui | Interpolated drawing, sound, HUD |

The four fixed sets are chained, so they always run in this order. Within a
set, order systems explicitly with `.before()`, `.after()` or `.chain()`.
The executor is single-threaded: `bevy_ecs` is built without
`multi_threaded`, so a given registration order always runs the same way.

## Accumulator and alpha

Each frame adds real time to the accumulator. Whole ticks are taken out and
the remainder becomes the interpolation fraction:

$$
n = \min\!\left(\left\lfloor \frac{acc + \text{frame\_dt}}{DT} \right\rfloor,\ 5\right),\qquad
acc' = acc + \text{frame\_dt} - n\,DT,\qquad
\alpha = \frac{acc'}{DT} \in [0, 1)
$$

When the cap applies, the excess whole ticks are dropped and only the
fraction is kept. A one-second hitch therefore runs 5 ticks, and the game
resumes in real time instead of trying to catch up.

**Worked example:** on a 144 Hz display each frame is 6.94 ms, which is 0.417
of a tick. Most frames run no tick and about two in five run one, while
alpha saws between 0 and 1, so motion stays smooth at 144 Hz with a 60 Hz sim.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Ticks per frame and interpolation alpha on a 144 Hz display",
  "width": "container",
  "height": 220,
  "data": {"values": [{"frame":1,"ticks":0,"alpha":0.417},{"frame":2,"ticks":0,"alpha":0.833},{"frame":3,"ticks":1,"alpha":0.25},{"frame":4,"ticks":0,"alpha":0.667},{"frame":5,"ticks":1,"alpha":0.083},{"frame":6,"ticks":0,"alpha":0.5},{"frame":7,"ticks":0,"alpha":0.917},{"frame":8,"ticks":1,"alpha":0.333},{"frame":9,"ticks":0,"alpha":0.75},{"frame":10,"ticks":1,"alpha":0.167},{"frame":11,"ticks":0,"alpha":0.583},{"frame":12,"ticks":1,"alpha":-0.0},{"frame":13,"ticks":0,"alpha":0.417},{"frame":14,"ticks":0,"alpha":0.833},{"frame":15,"ticks":1,"alpha":0.25},{"frame":16,"ticks":0,"alpha":0.667},{"frame":17,"ticks":1,"alpha":0.083},{"frame":18,"ticks":0,"alpha":0.5},{"frame":19,"ticks":0,"alpha":0.917},{"frame":20,"ticks":1,"alpha":0.333},{"frame":21,"ticks":0,"alpha":0.75},{"frame":22,"ticks":1,"alpha":0.167},{"frame":23,"ticks":0,"alpha":0.583},{"frame":24,"ticks":1,"alpha":-0.0}]},
  "layer": [
    {"mark": {"type": "bar", "opacity": 0.35, "color": "#7e57c2"},
     "encoding": {"x": {"field": "frame", "type": "ordinal", "title": "Frame (144 Hz)"},
                  "y": {"field": "ticks", "type": "quantitative", "title": "Ticks run this frame", "axis": {"tickMinStep": 1}}}},
    {"mark": {"type": "line", "point": true, "color": "#26a69a", "tooltip": true},
     "encoding": {"x": {"field": "frame", "type": "ordinal"},
                  "y": {"field": "alpha", "type": "quantitative", "title": "alpha", "scale": {"domain": [0, 1]}}}}
  ],
  "resolve": {"scale": {"y": "independent"}}
}
```

These tests in `crates/core/src/time.rs` cover it, as spec 06a §2 requires:

- `advance(1/30)` returns 2.
- `advance(1.0)` is clamped to 5, and the excess is not carried over.
- alpha stays in `[0, 1)` across 10,000 irregular frames.
- 240 frames at 240 Hz give 60 ticks.
- Variable frames conserve time.

The accumulator compares against `DT_F64 = 1/60` with a 1 ns tolerance, so
float rounding in summed frame times never loses a tick.

## Determinism rules

These apply to everything in the fixed schedule (conventions page 05):

| Rule | How core supports it |
| --- | --- |
| Fixed 60 Hz step, 4 physics substeps | `FixedStep`, `App::step_ticks`, `DT` |
| Same results on every platform | f32 math in sim, no fast-math or SIMD intrinsics in gameplay; the cross-platform test runs on native and wasm32 |
| Stable order | Chained sets, single-threaded executor; spawn entities in a stable order |
| No hash-map iteration in sim | Use `BTreeMap` or `IndexMap` |
| All randomness seeded | `rng::stream(world_seed, stream_id)` only |
| Drift is detectable | `hash::StateHasher` hashes floats by bit pattern |

## RNG streams

`rng::stream(seed, id)` seeds a `Pcg64Mcg` with
`xxh3_128(seed.to_le_bytes() ‖ id.to_le_bytes())`. Each subsystem uses its
own stream id, so adding draws in one never shifts another.

| Const | Id | Used for |
| --- | --- | --- |
| `PHYSICS_NOISE` | 1 | Small per-body physics noise |
| `WORLDGEN` | 2 | Procedural generation |
| `LOOT_LOCAL` | 3 | Sandbox and solo loot only; loot that carries over is rolled on the server |
| `AI` | 4 | Drone and enemy decisions |
| `SCENARIO` | 5 | Scripted inputs in the headless runner and benchmarks |

`crates/core/tests/cross_platform.rs` pins the first four outputs of
`stream(1, 2)` and the hash of `b"fate"`. CI runs it natively and in Node
through `wasm-bindgen-test`. If the values ever change, every world seed and
replay changes too, so the change needs the owner's review.

| `stream(1, 2)` output | Value |
| --- | --- |
| 1 | `0x894b0efca2bf273d` |
| 2 | `0xeee6653de7fdf800` |
| 3 | `0x0933bc0e46357af1` |
| 4 | `0x9d4fc57b9c864a09` |

## Performance

The budget is `run_frame` overhead under 0.05 ms with an empty world. In a
release build on an M-series Mac, one frame that runs one tick measures about
0.00007 ms, roughly 700 times under budget. The debug build measures about
0.006 ms. The `empty_run_frame_is_cheap` test keeps a loose 1 ms guard so it
stays reliable on shared CI runners.

## Large-world coordinates

`fate_core::origin` (FATE-19, [ADR 0004](../adr/0004-large-world-precision.md)) defines how
positions far from the start are represented:

| Item | Meaning |
| --- | --- |
| `CHUNK_SIZE` | 16 m: 32 voxels of 0.5 m |
| `WorldOrigin(IVec3)` | where the f32 simulation origin sits, in chunks |
| `FloatingOrigin { threshold }` | shift when the focus is more than 1,024 m out. `shift_for(focus)` rounds each axis to whole chunks |
| `chunk_offset(chunks)` | a shift in metres; exact, because whole 16 m chunks are representable in f32 |
| `WorldPos { chunk: I64Vec3, local: Vec3 }` | absolute position for saves and the network: i64 chunks plus an f32 offset in `[0, 16)` |

The system that applies shifts lives in `fate-game`
([floating origin](game.md#floating-origin)), because it needs the physics world.

## Jobs

`fate_core::jobs` (FATE-18) is the one way game code reaches other threads:
`JobPool::global().spawn(job) -> JobHandle<T>` and
`JobPool::global().map(items, f)` (results in input order). Natively it runs
on rayon. In the threaded browser build it runs on rayon over web workers. In
the single-threaded browser build jobs run inline. Jobs stay outside the
fixed-step sim, so they cannot affect determinism. See
[Threading](threading.md).
