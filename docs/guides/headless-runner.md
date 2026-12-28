# Headless runner

`fate-sim-run` runs a scenario without a window at the fixed 60 Hz step. It
records and replays inputs, hashes the state every 60 ticks, and checks the
hashes against golden files. Agents use it to test physics, netcode and
balance changes without a screen (FATE-16, spec [Phase 0 §6](../specs/phase0.md)).

```text
fate-sim-run --scenario <id> [--seed N] [--ticks N] [--record out.fatereplay]
             [--replay in.fatereplay] [--hash-every 60] [--report json|text]
             [--check golden.hashes] [--write-hashes [path]] [--list]
```

```mermaid
flowchart LR
  scenario["scenario id + seed"] --> build["Scenario::build<br/>world into App"]
  replay[(".fatereplay<br/>sparse input frames")] -->|"--replay"| inputs
  script["Scenario::inputs(tick)<br/>seeded script"] --> inputs["CurrentInputs<br/>for this tick"]
  build --> loop
  inputs --> loop["App::step_ticks(1)<br/>FixedUpdate: drive → physics"]
  loop -->|"every 60 ticks"| hash["tick hash"]
  loop -->|"--record"| rec[(".fatereplay")]
  hash -->|"--write-hashes"| hfile[(".hashes")]
  hash -->|"--check"| cmp{"match?"}
  cmp -- no --> fail["exit 1<br/>first diverging tick<br/>needs owner review"]
  loop --> report["--report text|json<br/>p50/p95/p99, speed, final hash"]
```

## Common commands

```sh
# List scenarios
cargo run -p fate-tools --bin fate-sim-run -- --list

# Run and print a report
cargo run --release -p fate-tools --bin fate-sim-run -- --scenario smoke.pickup1 --report text

# Record a run and write its hashes
fate-sim-run --scenario smoke.pickup1 --seed 1 --record run.fatereplay --write-hashes

# Replay and check against a golden file (what CI does)
fate-sim-run --replay tests/golden/smoke_pickup1.fatereplay --check tests/golden/smoke_pickup1.hashes

# Regenerate a golden file (needs owner review)
fate-sim-run --replay tests/golden/smoke_pickup1.fatereplay --write-hashes
```

Exit codes: 0 for success, 1 for a golden mismatch, and 2 for a usage or I/O
error.

## Scenarios

| Id | Default ticks | What it does |
| --- | --- | --- |
| `smoke.drop` | 600 | 12 balls and boxes, at seeded positions, dropped on a slab. Exercises contacts and sleeping |
| `smoke.pickup1` | 1200 | A primitive pickup: a 700 kg frame and four motorised 0.4 m wheels, skid-steering on flat ground. Scripted inputs: throttle 0.6–1.0 and new steering every 2 s, with a 0.5 s hard brake every 10 s |
| `test.longdrive` | 41800 | FATE-19 precision test: a rigid 4-wheel car (700 kg frame, ball wheels) drives 20 km straight at 108 km/h on stepped 512 m road tiles, with a guidance rig and the floating origin (19 shifts). Golden replay: the first 4,800 ticks (two shifts). See [ADR 0004](../adr/0004-large-world-precision.md) |
| `bench.vehicles30` | 3600 | FATE-13 physics benchmark: 30 jointed 25-body pickups (30 players), 300 cargo boxes, 512 m terrain and 20 ramps. Each pickup re-rolls throttle (0.6–1.0) and steering every 2 s and brakes hard for 1 s every 10 s. Golden replay: the first 600 ticks. See [Physics benchmark](../specs/physics-benchmark.md) |
| `test.assembly` | 360 | FATE-22: the primitive 25-body pickup, assembled from `data/parts` and `data/vehicles/pickup_4x4.ron`, dropped 1 m onto flat ground. The settled joint error is 0.93 mm, against a 10 mm limit. See [Part data format](../specs/part-data-format.md) |
| `smoke.pickup_art` | 1200 | FATE-22: the FATE-95 art pickup (`pickup_4x4_art.ron`), assembled from the glb's part nodes and anchors, driving straight at full throttle on a temporary wheel-motor drive. It covers 224 m in 20 s |
| `test.pickup.straight` | 2400 | FATE-23: the art pickup at full throttle with the wheel straight. 100 km/h in 8.0 s, 0.18 m drift over 500 m |
| `test.pickup.slalom` | 1800 | FATE-23: about 50 km/h, steering left and right every 2 s. 0.3 mm joint error. Golden replay `pickup_slalom`. See [Tuning vehicles](tuning-vehicles.md) |
| `test.pickup.jump` | 300 | FATE-23: dropped from 2 m. Settles 0.48 s after landing |
| `test.tire.skidpad` | 3600 | FATE-25: street tyres at half steering lock, the speed cap rising slowly. Peak lateral 0.91 g |
| `test.tire.braking` | 1200 | FATE-25: street tyres, full brake from 137 km/h. 100–0 km/h in 43.8 m |
| `test.tire.mud_hill_mud`, `test.tire.mud_hill_street` | 1500 | FATE-25: mud tyres and street tyres up a 25° mud slope, 21 m high. Mud reaches the top, street stalls at 6.4 m |
| `test.pickup.accel` | 4200 | FATE-24: the stock inline-4 and five-speed at full throttle on a 3 km road. 0–100 km/h in 11.95 s, top speed 156 km/h |
| `test.tire.parked` | 3720 | FATE-25: brakes on, parked on a 20° asphalt slope. 2.4 mm creep in 60 s |
| `test.pickup.crash` | 1200 | FATE-23: into a wall at 84 km/h. 3 panels break off; the running gear stays on |

A report from `smoke.pickup1` on an M-series Mac in a release build:

```text
scenario   smoke.pickup1
seed       1
ticks      1200 (20.0 s simulated)
step ms    p50 0.045  p95 0.055  p99 0.058  max 0.435
speed      355x real time (0.06 s wall)
final hash ad60f3b9dd121847
```

The budget is at least 20× real time on `smoke.pickup1`.

## Adding a scenario

1. Add a file under `crates/game/src/scenarios/` (shared with the clients,
   which draw the same scenes) with a type that implements `Scenario`:

    ```rust
    pub trait Scenario: Send + Sync {
        fn id(&self) -> &'static str;           // "smoke.mything", recorded in replays
        fn description(&self) -> &'static str;  // one line for --list
        fn default_ticks(&self) -> u32;
        fn players(&self) -> u8 { 1 }
        fn build(&mut self, app: &mut App, seed: u64);   // world + systems
        fn inputs(&mut self, tick: Tick) -> Vec<InputFrame>; // scripted inputs
    }
    ```

2. In `build`, call `physics::install(app)` to get the `Physics` resource and
   its step in `FixedUpdate`. Add any driving systems with
   `.in_set(FixedUpdate).before(PhysicsStep)`. They read `CurrentInputs`.
   Call `physics::track(app, body, kind, shapes)` for every body the clients
   should draw; tracking never touches the physics state, so it does not
   change hashes.
3. List the factory in the module's own `scenarios()` function:
   `pub(super) fn scenarios() -> Vec<super::Factory> { vec![|| Box::new(MyScenario)] }`.
   The build script finds every file in `crates/game/src/scenarios/`, declares
   it and adds its `scenarios()` to the registry (FATE-134), so no shared file
   changes. If the clients should frame it with the chase camera or a set
   orbit, override `Scenario::view`.
4. If it should guard determinism, record a golden replay:
   `fate-sim-run --scenario <id> --seed 1 --record tests/golden/<id_with_underscores>.fatereplay --write-hashes`.

!!! warning "Keep scenarios bit-deterministic"
    Draw randomness only from `fate_core::rng`. Don't use `sin`, `cos` or
    `sqrt` on computed values in scenario code, because libm results can
    differ between platforms. Use exact constants instead, such as
    `FRAC_1_SQRT_2` for a 90° rotation. Spawn bodies in a fixed order. The
    golden job runs on Linux x86_64 against hashes recorded on macOS arm64,
    so any platform-dependent float shows up straight away.

## The tick hash

Every `--hash-every` ticks the runner records
`xxh3_64(completed_ticks as u32 LE ‖ physics.state_hash() as u64 LE)`.
`physics.state_hash()` covers every live body's handle, position, rotation and
velocities, by bit pattern, in handle order. See [core](../architecture/core.md)
and [sim](../architecture/sim.md).

## Golden replays

`tests/golden/` holds `smoke_drop` and `smoke_pickup1`, each a `.fatereplay`
next to its `.hashes`. The CI `golden` job replays each one with a release
build and fails on the first mismatch. For example, changing the pickup's
drive torque from 400 to 401 N·m gives:

```text
GOLDEN MISMATCH: tests/golden/smoke_pickup1.hashes diverges at tick 60: expected 28cf71ecca533f87, got e9df1086c293b7d4.
Changing golden hashes needs owner review. If the change is intended, regenerate with
  fate-sim-run --replay <file>.fatereplay --write-hashes
and add the needs-owner label to the Plane item and the PR.
```

The job also writes a table to the run summary. Run it locally with
`scripts/ci/golden.sh`.

## `bench.vehicles30`

The FATE-13 physics benchmark is a registered scenario: 30 pickups, one player
each (30 input frames per tick), 300 cargo boxes and the 512 m terrain. The scene
code lives in `fate_sim::bench`; the scenario wraps it.

```sh
cargo run --release -p fate-tools --bin fate-sim-run -- --scenario bench.vehicles30 --report text
```

For step-time percentiles, stability probes, the 160 km/h impact test and the
JSON report behind the charts, use the benchmark's own runner:

```sh
cargo run -p fate-sim --release --example vehicles30 -- \
  --out bench-results/rapier-macos-aarch64.json \
  --check crates/sim/benches/vehicles30.hashes
```

Both apply the same quantised inputs, so they produce the same state hashes. See
[Physics benchmark](../specs/physics-benchmark.md).
