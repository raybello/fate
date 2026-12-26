# Phase 0 spec

!!! info "Mirrors Plane"
    This page mirrors Plane page "06a · Spec: Phase 0 (foundation, physics, tools, render bootstrap)" as of 2026-12-26. The text below is unchanged apart from heading levels. Where the repo differs, the difference is listed here so Plane can be updated.

??? success "Differences from Plane: applied to Plane on 2026-12-26 (FATE-21)"
    These were copied into Plane page 06a at the Phase 0 gate and are kept here as the change record.

    - §1: the toolchain is pinned to `1.100.1`. glam is pinned to 0.33 to match rapier 0.36 (FATE-12), bincode to 2 and winit to 0.30. `crates/sim` was created by FATE-12, not FATE-8.
    - §1 and §6: `fate-tools` has a second binary, `fate-tools`, with the `docs-gen` subcommand that page 08 asks for, alongside `fate-sim-run`.
    - §2 (FATE-11): `Tick` is also an ECS resource holding completed ticks. `App` adds a `TickStart` set before `FixedPreUpdate` that copies `PrevTransform`, a `FrameTime` resource (`frame_dt`, `alpha`, `ticks_this_frame`) for frame systems, and `tick()` and `fixed_step()` accessors. `DT_F64` and `MAX_STEPS_PER_FRAME` are public constants. `rng` adds a `SCENARIO` stream id (5) and seeds with xxh3-128 of (seed, stream id). `hash` adds an incremental `StateHasher`. See [core](../architecture/core.md).
    - §6 (FATE-16): `fate-sim-run` adds `--write-hashes [path]` and `--list`. The replay is one zstd frame over the whole layout, with sparse frames and an end-marker frame (see [Replay format](replay-format.md)). The codec lives in `fate_tools::replay`. The tick hash is `xxh3_64(tick ‖ physics.state_hash())`. Golden replays are recorded with seed 1, and `bench.vehicles30` waits for FATE-13.
    - §7 (FATE-20): `perf-budgets.toml` keys the sim budget per scenario (`[sim] <scenario>_p99_ms`). Until FATE-13 the job runs `smoke.pickup1` against a proposed 2.0 ms stand-in budget. Tolerances live in `[tolerance]`, and FATE-20 adds `[docs] build_s = 60`. A budget can be `{ value, enforce = false }` to report and warn without failing. `bench_vehicles30_p99_ms` was unenforced from FATE-13 (12.4 ms on M1, 13.4 ms on CI) until FATE-101 brought p99 to 5.40 ms (3.54 ms on CI) and enforced it again. `wasm-size.sh` enforces the wasm budget with no tolerance. The macOS `test` job is folded into `native (macos-latest)`, and main's results are kept as the `perf-result` artefact for 90 days rather than on a `perf-history` branch.
    - §5: the physics engine ADR is `docs/adr/0002-physics-engine.md`, not 0001. ADR 0001 records the technical conventions (lead decision, 2026-12-26, noted on FATE-15).
    - §7: as built in FATE-9, `test` runs on ubuntu and macos, and `native` builds client-native and both servers on ubuntu, macos and windows. `lint` also runs `fate-tools docs-gen --check`. `golden` and `perf` are skipped placeholders until FATE-16 and FATE-20.
    - §6 (FATE-17): scenarios and the minimal physics glue live in `fate-game` (`crates/game/src/scenarios/`, `fate_game::physics`), not `tools/src/scenarios/`, so the clients can draw them; `fate-tools` re-exports both. `Scenario` is `Send + Sync`, and `scenarios::run_scripted` feeds a scenario's inputs from `FixedPreUpdate` for clients.
    - §8 (FATE-17): `RenderConfig` holds the initial size, a backend preference (`Auto`, or `Gl` to force WebGL2), MSAA and vsync. `Backend` adds `Gl` for native OpenGL. `MeshData` lives in `fate-world` and is re-exported by `fate-render`. `Renderer::capture` reads a frame back for screenshots. The overlay is a built-in bitmap font (`Frame::text`). The dev server is `scripts/devserve.py`, serving `dist/web`. The fallback is forced with `?backend=webgl2`. See [render](../architecture/render.md) and [Clients](../architecture/clients.md).
    - §9 (FATE-18): the ADR is `docs/adr/0003-web-threads.md` (0002 is the physics engine). Decision: the main web build stays single-threaded on stable, and an optional threaded build uses the pinned `nightly-2026-08-21` with `-Z build-std`, because stable cannot enable atomics. CI builds it in a non-required `wasm-threads` job. `JobPool` is in `fate_core::jobs`. The spike is the `threads` feature of `fate-client-web` and `threads.html`, built by `scripts/web-build-bench.sh`. Result: 5.8× (Chromium) and 5.6× (Safari) on 6 workers. SIMD128 only pays off at `opt-level = 3`. See [Threading](../architecture/threading.md).
    - §3 (FATE-12 to FATE-19): `PhysicsWorld` adds `body_exists`, `joint_exists` and `shift_origin`, and `ColliderDesc` adds `contact_event_impulse`. Scene queries see the state as of the last step (an `update_queries` method was removed in FATE-13). `JoltWorld` (feature `jolt`) implements the trait as the fallback. See [sim](../architecture/sim.md).
    - §4 (FATE-13, FATE-101): `bench.vehicles30` is built by `fate_sim::bench` and registered in `fate-game`. Its inputs are quantised `InputFrame`s, one per pickup. Results, the libm determinism fix and the FATE-101 optimisation are in [Physics benchmark](physics-benchmark.md). Golden hashes are in `crates/sim/benches/vehicles30.hashes`.
    - §1 and §9 (FATE-101): `[profile.wasm-release]` uses `opt-level = 3` rather than `"s"`, for SIMD128 auto-vectorisation: wasm step time −33% for +7% gzip size.
    - §10 (FATE-19): the ADR is `docs/adr/0004-large-world-precision.md`. Decision: f32 with a floating origin (`fate_core::origin`, `fate_game::origin`, `PhysicsWorld::shift_origin`). `test.longdrive` drives 20 km. The f64 comparison is `crates/bench-f64`, excluded from the workspace and run weekly by `precision.yml`.
    - §11 (FATE-21): `docs.yml` deploys with `actions/upload-pages-artifact` and `actions/deploy-pages`, because GitHub Pages is set to deploy from Actions. The old `mkdocs gh-deploy` push to `gh-pages` was never served.
    - §11: the install is `pipx install mkdocs` plus `pipx inject mkdocs mkdocs-material mkdocs-charts-plugin`, because current pipx refuses `mkdocs-material` on its own. Mermaid uses the pymdownx.superfences custom fence instead of mkdocs-mermaid2-plugin. Page 08 also adds math (arithmatex with KaTeX), Vega-Lite charts and a Reference section to the nav.

*This is the implementation detail behind FATE-8 to FATE-21. Numbers marked **tunable** are proposals, not measurements. The conventions page (05) applies throughout. Every section has an anchor name, for example "06a §3", that work items link to.*

## §1 Workspace layout (FATE-8)

```text
fate/
  Cargo.toml            # [workspace] members=["crates/*"], resolver="3", [workspace.dependencies] pins
  rust-toolchain.toml   # channel="stable" (pin exact, e.g. 1.9x), targets=["wasm32-unknown-unknown"], components=["rustfmt","clippy"]
  rustfmt.toml  clippy.toml  .cargo/config.toml (wasm32: rustflags = ["-C","target-feature=+simd128,+atomics,+bulk-memory"] behind a cfg alias, see §9)
  crates/core sim world net game render audio ui client-web client-native server-activity server-world tools
  data/  assets/  docs/  tests/golden/  mkdocs.yml  .github/workflows/
```
Pin these shared dependencies once in `[workspace.dependencies]`:

- Engine: glam (serde feature), bevy_ecs (no default features), rapier3d (features simd-stable off, enhanced-determinism on, serde-serialize).
- Rendering and windowing: wgpu, winit.
- Serialisation: serde, ron, bincode 2, zstd.
- Randomness and errors: rand_pcg, rand_core, thiserror, anyhow.
- Logging and testing: tracing, tracing-subscriber, criterion.
- Web: wasm-bindgen, web-sys, js-sys, console_error_panic_hook, tracing-wasm.

Each crate starts as a `lib.rs` with a module doc comment and one passing test. client-native, server-* and tools are binaries with a `main.rs` that prints the version.

## §2 core: fixed step and interpolation (FATE-11)

```text
pub const TICK_HZ: u32 = 60;
pub const DT: f32 = 1.0 / 60.0;
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Default, Serialize, Deserialize)]
pub struct Tick(pub u32);
impl Tick { pub fn next(self) -> Tick; pub fn seconds(self) -> f64; }

pub struct FixedStep { acc: f64, max_steps_per_frame: u32 /* 5, tunable */, tick: Tick }
impl FixedStep {
    pub fn new() -> Self;
    /// feed real frame time; returns number of sim ticks to run now (clamped, drops excess time = "spiral of death" guard)
    pub fn advance(&mut self, frame_dt: f64) -> u32;
    pub fn alpha(&self) -> f32;      // acc / DT in [0,1)
    pub fn tick(&self) -> Tick;
}
#[derive(Component)] pub struct Transform { pub pos: Vec3, pub rot: Quat }
#[derive(Component)] pub struct PrevTransform(pub Transform); // copied at start of each tick
pub fn interp(prev: &Transform, cur: &Transform, alpha: f32) -> Transform; // lerp + slerp (nlerp ok)

pub struct App { pub world: bevy_ecs::world::World, pub fixed: Schedule /* FixedPreUpdate, FixedUpdate, FixedPostUpdate as SystemSets */, pub frame: Schedule }
impl App { pub fn run_frame(&mut self, frame_dt: f64); pub fn step_ticks(&mut self, n: u32); /* headless */ }
pub mod rng { pub fn stream(seed: u64, stream_id: u64) -> rand_pcg::Pcg64Mcg; }
pub mod hash { pub fn state_hash(bytes: &[u8]) -> u64; /* xxh3 or FNV-1a 64, stable */ }
```
Required tests:

- advance(1/30) returns 2.
- advance(1.0) is clamped to 5.
- alpha stays in [0, 1).
- interp at alpha 0 and alpha 1 returns the endpoints.
- rng::stream(1, 2) gives the same first 4 numbers on native and on wasm.

## §3 sim: engine-agnostic physics wrapper (FATE-12)

```text
pub struct BodyHandle(u32); pub struct ColliderHandle(u32); pub struct JointHandle(u32);
pub enum BodyKind { Dynamic, Fixed, Kinematic }
pub struct BodyDesc { pub kind: BodyKind, pub pos: Vec3, pub rot: Quat, pub lin_vel: Vec3, pub ang_vel: Vec3,
                      pub mass: Option<f32>, pub inertia_scale: f32 /* raise light parts, default 1 */, pub ccd: bool, pub user: u64 }
pub enum Shape { Ball(f32), Cuboid(Vec3 /*half*/), Capsule{half_h:f32,r:f32}, Cylinder{half_h:f32,r:f32},
                 ConvexHull(Vec<Vec3>), TriMesh{verts:Vec<Vec3>, idx:Vec<[u32;3]>}, HeightField{..} }
pub struct ColliderDesc { pub shape: Shape, pub offset: Vec3, pub rot: Quat, pub friction: f32, pub restitution: f32,
                          pub density: f32, pub groups: CollisionGroups, pub sensor: bool }
pub enum JointKind { Fixed, Revolute{axis:Vec3, limits:Option<(f32,f32)>}, Prismatic{axis:Vec3, limits:Option<(f32,f32)>},
                     Spring{rest:f32, stiffness:f32, damping:f32}, Spherical, Distance{min:f32,max:f32} }
pub struct JointDesc { pub a: BodyHandle, pub b: BodyHandle, pub anchor_a: Isometry, pub anchor_b: Isometry, pub kind: JointKind,
                       pub motor: Option<Motor> /* velocity target + max force/torque */, pub break_impulse: Option<f32> /* N·s */,
                       pub multibody: bool /* reduced-coordinate when supported */ }
pub struct StepConfig { pub dt: f32 /*1/60*/, pub substeps: u32 /*4*/, pub gravity: Vec3 /*(0,-9.81,0)*/ }
pub enum PhysicsEvent { JointBroken{joint:JointHandle, impulse:f32}, Contact{a:ColliderHandle,b:ColliderHandle, impulse:f32, point:Vec3} }
pub trait PhysicsWorld {
    fn add_body(&mut self, d: &BodyDesc) -> BodyHandle;
    fn add_collider(&mut self, body: BodyHandle, d: &ColliderDesc) -> ColliderHandle;
    fn add_joint(&mut self, d: &JointDesc) -> JointHandle;
    fn remove_body(&mut self, h: BodyHandle); fn remove_joint(&mut self, h: JointHandle);
    fn set_motor(&mut self, j: JointHandle, target_vel: f32, max_torque: f32);
    fn apply_force_at(&mut self, b: BodyHandle, f: Vec3, point: Vec3); fn apply_torque(&mut self, b: BodyHandle, t: Vec3);
    fn body_state(&self, b: BodyHandle) -> BodyState /* pos, rot, lin_vel, ang_vel, sleeping */;
    fn set_body_state(&mut self, b: BodyHandle, s: &BodyState); // for reconciliation later
    fn step(&mut self, cfg: &StepConfig, events: &mut Vec<PhysicsEvent>);
    fn raycast(&self, origin: Vec3, dir: Vec3, max: f32, filter: QueryFilter) -> Option<RayHit>;
    fn shape_cast(&self, ...) -> Option<ShapeHit>;
    fn snapshot(&self) -> Vec<u8>; fn restore(&mut self, bytes: &[u8]); // full state for rewind and determinism hashes
    fn state_hash(&self) -> u64; // hash of all body states in handle order
}
pub struct RapierWorld; // impl PhysicsWorld, feature "rapier" (default)
// later: pub struct JoltWorld; feature "jolt"
```
Breakable joints are checked each substep. If the solver impulse on a joint exceeds `break_impulse`, the joint is removed and a JointBroken event is emitted.

Tests:

- A body under gravity falls 4.905 m in 1 s, ±1%.
- A revolute limit holds.
- A fixed joint breaks at its threshold.
- snapshot followed by restore gives the same state_hash.
- Two runs with the same inputs give the same hash.

## §4 Physics benchmark scene (FATE-13 and FATE-14)
Scenario id `bench.vehicles30`, built only from primitive shapes, with no art. Each 4x4 pickup is 25 bodies:

| Part | Bodies | Shape and mass (kg) | Joint to parent |
| --- | --- | --- | --- |
| Frame | 1 | cuboid 0.9×0.25×2.6 half-extents, 700 | root |
| Body panels and armour | 6 | cuboids, 25 each (hood, roof, 2 doors, 2 fenders) | Fixed, break_impulse 6,000 N·s (tunable) |
| Engine, transmission, battery, core chip | 4 | cuboids, 220 / 80 / 25 / 5 | Fixed, break 15,000 N·s |
| Control arms | 4 | cuboids, 15 each | Revolute (X axis), limits ±0.35 rad |
| Hubs (knuckles) | 4 | ball r 0.12, 12 each, inertia_scale 4 | Front: revolute steering (Y), ±0.6 rad. Rear: fixed |
| Wheels | 4 | cylinder r 0.40, half width 0.14, 25 each | Revolute spin (X), motor |
| Springs and dampers | (joints, not bodies) | k 45,000 N/m, c 4,500 N·s/m, rest 0.45 m (tunable) | Spring from arm to frame |
| Bed and weapon mount | 2 | cuboids, 90 and 30 | Fixed, break 10,000 N·s |

That totals 25 bodies and about 25 joints. Scene contents:

- 30 pickups on a 6×5 grid at 12 m spacing.
- 300 cargo boxes: 10 per bed, cuboid 0.4×0.3×0.3 m at 20 kg, 5 of them strapped with distance joints.
- Terrain: a 512×512 m trimesh heightfield in 16 m chunks with gentle noise (amplitude 4 m), plus 20 ramps.

Scripted inputs from a seeded RNG: throttle 0.6 to 1.0, steering changes every 2 s, and one hard brake every 10 s. Duration is 60 s, which is 3,600 ticks at 60 Hz with 4 substeps.

Measurements:

- Step time p50, p95 and p99 in ms on one core. Use a criterion bench `sim/benches/vehicles30.rs` for one step, plus `fate-sim-run --scenario bench.vehicles30 --report json` for the full run.
- Peak memory.
- Stability: no NaN, no body faster than 120 m/s, no joint drift above 2 cm, and no wheel tunnelling (counted with raycasts).
- Determinism: the state_hash every 60 ticks must match across 2 runs on macOS arm64, 2 on Linux x86_64 in CI, and 1 on wasm32 (Chrome, headless).
- A high-speed test: one pickup at 160 km/h hits a 1 m step, and no body may blow up.

Pass condition: p99 under 8 ms on one core of the CI machine and the M-series dev machine, all stability checks green, and identical hashes on all three platforms.

Output: `docs/specs/physics-benchmark.md` with a results table, and the JSON report kept as a CI artefact.

## §5 Jolt comparison (FATE-14)
Run the same scene through `JoltWorld`, which implements the §3 trait over Jolt's C API. Prefer the maintained `joltc-sys` or `jolt-physics-rs` crates; otherwise write a thin cbindgen wrapper behind a `jolt` feature. Record the same metrics, plus:

- wasm feasibility: an Emscripten build, or linking wasm32-unknown-unknown through JoltPhysics.js.
- Build time.
- Lines of binding code.

The decision (FATE-15) is an ADR, `docs/adr/0001-physics-engine.md`, that weighs perf, stability, determinism, browser support and maintenance. The default is Rapier unless Jolt is 30% or more faster at p99 or clearly more stable (tunable rule).

## §6 Headless runner and replays (FATE-16)

```text
fate-sim-run --scenario <id> [--seed N] [--ticks N] [--record out.fatereplay] [--replay in.fatereplay] [--hash-every 60] [--report json|text] [--check golden.hashes]
```
Scenarios are registered in `tools/src/scenarios/`; Phase 0 has `bench.vehicles30`, `smoke.drop` and `smoke.pickup1`.

Replay byte layout, before zstd:

- `b"FATEREPL"` (8 bytes)
- u16 format version (1)
- u16 header length
- header, bincode-encoded: build_hash [u8; 20] (git sha), seed u64, scenario String, tick_rate u16, start_tick u32, player_count u8
- u32 frame count
- frames, bincode-encoded: tick u32 delta-varint, then per player an InputFrame: throttle i8 (−127..127), brake u8, steer i8, buttons u32 bitfield, aim yaw i16, aim pitch i16

The whole body is zstd level 9.

The hash file `<name>.hashes` is text with one line per 60 ticks, `tick hex64`.

CI job `golden`: run every replay in `tests/golden/` and diff the hashes. A mismatch fails the build and prints the first diverging tick. To regenerate the hashes, run `fate-sim-run --replay x --write-hashes`; the PR then needs the owner's review, signalled by the `needs-owner` label on the Plane item and in the PR body.

## §7 CI (FATE-9) and perf budgets (FATE-20)
- `.github/workflows/ci.yml` runs on push and PR:
    - fmt --check
    - clippy --workspace --all-targets -D warnings
    - test --workspace
    - build wasm32 of client-web (release) and its gzip size check
    - build native on ubuntu-latest, macos-latest and windows-latest
    - golden replays
    - bench smoke: `fate-sim-run --scenario bench.vehicles30 --ticks 600 --report json`, compared with `perf-budgets.toml`
- Cache with Swatinem/rust-cache.
- `.github/workflows/docs.yml` runs `mkdocs build --strict` on PR and `mkdocs gh-deploy` on main.
- `perf-budgets.toml`: `[sim] bench_vehicles30_p99_ms = 8.0`, `[web] wasm_gz_mb = 20`, `[mem] runner_rss_mb = 1024`. CI timing on shared runners is noisy, so a budget fails only when exceeded by more than 15%, and a regression of more than 10% against main's last artefact adds a warning annotation (tunable).

## §8 Renderer bootstrap (FATE-17)

```text
pub struct Renderer { .. }
impl Renderer {
  pub async fn new(target: SurfaceTarget /* winit window or web canvas */, cfg: RenderConfig) -> Result<Self>;
  pub fn resize(&mut self, w: u32, h: u32);
  pub fn upload_mesh(&mut self, m: &MeshData) -> MeshId; pub fn remove_mesh(&mut self, id: MeshId);
  pub fn upload_material(&mut self, m: &MaterialDesc) -> MaterialId;
  pub fn begin_frame(&mut self, cam: &Camera) -> Frame; // Frame::draw(mesh, material, transform), draw_instanced(mesh, mat, &[Mat4])
  pub fn end_frame(&mut self, f: Frame);
  pub fn backend(&self) -> Backend; // WebGpu | WebGl2 | Vulkan | Metal | Dx12
}
pub struct MeshData { pub positions: Vec<[f32;3]>, pub normals: Vec<[f32;3]>, pub uvs: Vec<[f32;2]>, pub material_ids: Option<Vec<u8>>, pub indices: Vec<u32> }
```
- Shading: Lambert plus a simple GGX specular, one directional light and hemisphere ambient. Shadows and other features come in FATE-30.
- The demo binary `client-native --scene smoke.pickup1` draws a primitive pickup driving on a flat plane, with sim interpolation via §2.
- Web: `client-web` uses wasm-bindgen and a canvas. `tools/devserve` is a tiny Rust static server, or `tools/devserve.py` without a venv, that sends COOP `same-origin` and COEP `require-corp`.
- wgpu requests WebGPU first and falls back to WebGL2, with compute shaders disabled on WebGL2.
- Acceptance: it runs in Chrome (WebGPU), in Chrome with `--disable-features=WebGPU` (WebGL2), in Safari, and natively on macOS. The on-screen overlay shows the backend name and frame time.

## §9 Browser threading spike (FATE-18)
Thread plan:

- The main thread handles input, the frame loop and render submit.
- A worker pool of navigator.hardwareConcurrency − 1 workers, capped at 6, runs physics step jobs, terrain gen and meshing, packet decode and audio mixing (AudioWorklet).

Implementation:

- Build with nightly `-Z build-std=panic_abort,std` and `+atomics,+bulk-memory`, or use `wasm-bindgen-rayon`.
- The spike measures meshing 64 chunks single-threaded against the pool.
- Record whether stable Rust can do this. If it needs nightly, the main build stays single-threaded stable and an optional threaded build uses a pinned nightly. Write this up in an ADR, `docs/adr/0002-web-threads.md`.
- SIMD128 is on for wasm.

Acceptance: a demo page shows the speed-up, and it runs only when `crossOriginIsolated === true`.

## §10 Large-world precision (FATE-19)
- Floating origin: every tick, if the player's vehicle is more than 1,024 m from the origin, shift every body, the camera and chunk transforms by −offset (snapped to chunk size), and add the offset to `WorldOrigin: IVec3 chunk units`.
- Physics shifts by calling `set_body_state` on all bodies in handle order, which is deterministic. It must happen on the same tick on server and client (later phases).
- Test: drive 20 km in a straight line. Wheel jitter must stay below 1 mm and no hash may diverge between two runs.
- Compare with rapier `f64`, built as a separate crate with feature `dim3-f64`: step cost on the bench scene.
- The decision goes in ADR `0003-large-world-precision.md`.

## §11 MkDocs site (FATE-10)
The tool is `mkdocs-material`, installed once with `pipx install mkdocs-material` plus `pipx inject mkdocs-material mkdocs-mermaid2-plugin`; it is never vendored. The nav is:

- Home
- Design (the plan, split by section)
- Architecture (one page per crate, with diagrams in mermaid)
- Specs (mirrors Plane pages 06a and 06b)
- ADRs
- Guides (build, run web and native, headless runner, assets and Blender, contributing, agent workflow)
- Roadmap (links to Plane)

`mkdocs build --strict` must pass. The site URL is `https://raybello.github.io/fate/`.

## §12 Phase 0 gate (FATE-21)
The gate is the checklist in the FATE-21 item. Tiny verifies it, links the evidence (CI run, bench JSON, docs URL) in the item, and closes it.
