# Phase 1 spec

!!! info "Mirrors Plane"
    This page mirrors Plane page "06b · Spec: Phase 1 (vehicle, world, render, game slice)" as of 2026-12-26. The text below is unchanged apart from heading levels. Where the repo differs, the difference is listed here so Plane can be updated.

??? warning "Differences from Plane: §5 voxel terrain (FATE-26)"
    The code in `fate-world` differs from the §5 text as follows. Details and numbers are on [world](../architecture/world.md).

    - **`ChunkCoord` uses `i64`**, not `i32`, matching `WorldPos::chunk` (conventions page 05: i64 chunk coordinates plus an f32 offset). An LOD `k` coordinate counts chunks of `16·2ᵏ` m.
    - **`Edit::pos` is a `WorldPos`** (there is no `DVec3Local` type), and `Edit` has a `rot: Quat` so Box, Capsule and Blade brushes can be oriented.
    - **`WorldData::sample` takes a `WorldPos`.** It reads the finest loaded LOD; the material is that of the solid sample nearest the surface among the eight around the point.
    - **`WorldData` holds a `ChunkSource`** (the generator) and the `ChunkEvent` stream; `load` generates a chunk and replays the edit log. `apply` edits loaded chunks at every LOD and its dirty set includes the negative-side neighbours whose meshes read the changed samples.
    - **Residency rings are horizontal** (a column quadtree). When the rings want more than the 3,000-chunk cap, the farthest are dropped: on the test terrain the full rings want 3,794, so LOD 2 reaches about 750 m. To be revisited with real terrain in FATE-28.
    - **Saves** add a column-prediction step before RLE, and zstd is the pure-Rust `ruzstd` (fastest level only). Typical chunks are 3.5 KB; 2.4% of surface chunks on the test terrain are just over 8 KB.

??? warning "Differences from Plane: §6 meshing (FATE-27)"
    - **`surface_nets` takes a `MeshInput`**, not `&Chunk` and an LOD. A chunk alone has no neighbour data, so the input is the chunk plus one row from its positive neighbours (34³), gathered on the main thread. The LOD comes from the chunk coordinate.
    - **LOD chunks are generated at their own spacing** by the chunk source, with the edit log replayed, rather than downsampled from LOD 0. LOD 0 is not resident beyond the inner ring, so there is nothing to downsample from.
    - **Skirts only go on faces whose same-LOD neighbour is missing.** They reach two cells down and one cell outward. Between loaded LOD 0 neighbours the mesh is seamless and needs no skirt.
    - **Blend data** is per triangle: the two dominant materials, plus a per-vertex weight. Mixed triangles get their own vertices so all three carry the same pair.
    - **The client demo uses smaller rings** (96 / 192 / 384 m) until the terrain shader and culling land in FATE-30.

??? warning "Differences from Plane: §13 asset pipeline (FATE-95)"
    - **§13 (FATE-95):** `asset-check` validates the glb against the manifest
      `assets/vehicles/pickup/pickup.ron`, which the Blender script writes,
      rather than against `data/vehicles/pickup_4x4.ron`. That file and the
      part RON files come with the FATE-22 schema. `smoke.pickup_art` moves to
      FATE-22 too. Wheels use cylinders, not hulls. Hubs are generated meshes.
      `ANCHOR_spring_*` and `ANCHOR_steer_fl/fr` are added. See
      [Asset pipeline](asset-pipeline.md).
    - **§1 (FATE-22):** anchors carry an optional part-local `pos` and `axis`,
      and `joint` is optional. Names take `{s}` suffixes, and mounts can mirror
      in X. `VehicleDef` adds `model`, `frame_at` and `links` (springs), and
      `MountDef` adds `suffix`, `mirror` and `node`. `detach` returns
      `Debris { part, body, carried }`. The centre of mass follows the
      colliders. The core chip is 12 kg and tyres are 0.375 m. See
      [Part data format](part-data-format.md).
    - **§2 (FATE-23):**
      - *Multibody:* only the hub → wheel spin joint is multibody. A full
        multibody chain costs 0.35 ms a step, over the 0.25 ms budget.
      - *Wheels* collide as spheres of the tyre radius, because cylinders hop
        above 20 m/s on Rapier.
      - *CCD* is a tyre-file flag, off by default: switching it on above
        30 m/s needs a trait change.
      - *Straight test:* 100 km/h comes in 8.0 s on the temporary wheel drive.
        FATE-24 re-checks it with the stock inline-4. Since FATE-25 the
        tyres' self-aligning torque, a 3 cm caster trail and a soft centred
        steering hold keep drift at 0.18 m over 500 m. FATE-23's driver aids
        are removed.
      - *Crash:* panels break by an impact rule (a frame contact over
        3,000 N·s breaks panels within 1.6 m) until FATE-31's damage model.
        Panel joints keep 6,000 N·s.
      - *Arms and hubs* are 20 kg and 14 kg: FATE-101 conditioning set 40 kg
        and 30 kg, and FATE-107 lightened them to keep the wheels on the ground
        over bumps.
    - **FATE-107:** Ackermann steering, wheel alignment (toe, camber, caster,
      kingpin inclination), bump steer, a steering damper, progressive springs
      with a ride preload, two-rate bump and rebound damping, and bump and
      droop stops. The bump-course contact bar is 95%, except the kerb-side
      wheels on the 90 km/h kerb strike, which needed 93% with rigid sphere
      tyres; FATE-113's tyre springs raise that to 95% too. See
      [the sim architecture](../architecture/sim.md#steering-geometry-fate-107).
      - See [Tuning vehicles](../guides/tuning-vehicles.md).
    - **FATE-109 (first PR):** the ten drivable pack vehicles get the
      pickup's physics and tests: any number of axles with a driven-axle
      list, drive reaction per vehicle (`Axle` for the pickup's live axles,
      `Chassis` for the fleet), a tie-rod toe hold, a frame centre of mass
      set from the class's centre-of-mass height, per-tyre nominal load,
      per-corner preload and a steering trim capped at 0.5°. The second PR
      adds the trailer and its fifth-wheel coupling (breakable, 80° limit,
      air-brake lag), walking beams on the semi's tandem and per-class tyre
      grip; the jackknife test waits on FATE-121. The bus is
      timed 0-80 km/h. The third PR adds the props and FATE-113's tyre
      springs. See [The fleet](../architecture/sim.md#the-fleet-fate-109)
      and the [fleet reference](../reference/fleet.md).
    - **FATE-113:** each tyre is a ray spring of about 150 kN/m to 2 MN/m (the
      pickup's 250 kN/m) cast at each of the two outer substeps, not a force
      held for the tick, with the sphere collider kept as the rim's
      backstop. The spring is preloaded so ride height does not change.
      Every wheel keeps 95% contact on the bump course at 90 km/h, the
      kerb side included. See
      [Tyre springs](../architecture/sim.md#tyre-springs-fate-113).
    - **§4 (FATE-25):** the tyre model runs once per tick with dead-beat
      limits, because forces last a whole tick in `PhysicsWorld`. Load comes
      from the corner spring. Self-aligning torque and a caster trail are
      added. Flat test ground maps bodies to surfaces. The skidpad uses half
      lock. See [sim: tyre model](../architecture/sim.md#tyre-model).
    - **§3 (FATE-24):** the drivetrain runs once per tick: the clutch is
      locked or slipping with a dead-beat limit. The auto-clutch holds
      `launch_rpm`. Auto shifting reads the slowest wheel with a 1 s hold, at a
      point that follows the throttle (playtest finding 10), and the engine cools.
      Gearbox clutch fields and `aero` drag are added. Rated power from the
      curve is 106 kW. The cell file is `battery_lead_acid.ron`. See
      [sim: drivetrain](../architecture/sim.md#drivetrain) and
      [Power cell](power-cell.md).

??? warning "Differences from Plane: §8 edits and colliders (FATE-29)"
    - **Swaps are deterministic by count, not time, in headless runs.** The 1.5 ms per-frame limit depends on the machine, so in the runner and golden replays only the 2-per-tick limit decides; time is measured and checked by the `perf` job instead. Clients can use the time limit (`SwapMode::Live`) and log their swaps, and a replay follows the log (`SwapMode::Follow`).
    - **Colliders are picked one tick and swapped the next** in deterministic mode, so the main thread never waits for meshing. Their BVHs are built in the job through a new `fate_sim::PreparedCollider`.
    - **Colliders follow every dynamic body the game registers** (the vehicle frame, its wheels, soil clumps), within 48 m, and are freed beyond 56 m (an 8 m margin, from `data/terrain_edits.ron`).
    - **Soil clumps** are boxes (they don't roll), at most 0.15 m³ each and 36 alive at once. An explosion's soil beyond 12 clumps is scattered, not conserved. A shovel dig only throws clumps when it removes more than 0.5 m³.
    - **Replays** use format version 2, with terrain events in a block after the frames, rather than a new frame type.
    - **`test.dig.drive`** started on a primitive pickup and moved to the FATE-23 pickup in FATE-28.

??? warning "Differences from Plane: §7 procedural generation (FATE-28)"
    - **The module is `world::worldgen`**, not `world::gen`: `gen` is a reserved keyword in Rust 2024.
    - **The Dead Town's roads are generated, not stamped as edits.** The asphalt grid is part of the generator's output, a pure function of the seed. That keeps the edit log for changes made in play, so "a world is a seed plus its edits" still holds.
    - **Rivers** are channels along the zero lines of a noise field, not traced downhill. One placed river crosses the settlement road at the ford. The renderer has drawn its water since FATE-137 ([Water](../architecture/water.md)).
    - **Prefabs** are boxes listed in `data/prefabs/*.ron`, with mass and break impulse per piece. Placement records are emitted (`Generator::placements_in`), but spawning the pieces as bodies comes with the salvage and mission items.
    - **Residency cap:** it stays at 3,000. On generated terrain the full rings want about 2,700 chunks, and about 400 MB resident at the cap is under half the 1 GB budget. See [world, Residency](../architecture/world.md#the-cap-3000-chunks-decided-in-fate-28).
    - **Tyre surface:** roads are `Material::Asphalt`, which `data/materials.ron` maps to the `Asphalt` tyre surface. When a wheel's ray hits a terrain collider, the tyre model (FATE-25) reads the voxel material just under the hit point, because a chunk collider covers many materials. `crates/game/tests/worldgen_road.rs` drives the check: the pickup's tyres report `Asphalt` on the town road and `Dirt` on grass.

*This page is the implementation detail behind FATE-22 to FATE-40 and the new Phase 1 items. Numbers marked **tunable** are proposals. Page 06a is the base it builds on, and the conventions in page 05 apply.*

## §1 Part definitions and vehicle assembly (FATE-22)

```text
// crates/sim/src/vehicle/part.rs
pub enum PartKind { Frame, Panel, Engine, Transmission, Differential, Suspension, Tire, Wheel, Brake, Battery, CoreChip, Cooling, Utility, WeaponMount, Bed }
pub struct PartDef { pub id: String, pub kind: PartKind, pub mesh: String /* glb path#node */, pub hulls: Vec<String> /* COL_ nodes */,
                     pub mass: f32, pub inertia_scale: f32, pub health: f32, pub anchors: Vec<AnchorDef>, pub stats: PartStats, pub perk_slots: u8 }
pub struct AnchorDef { pub name: String /* ANCHOR_ node */, pub joint: JointTemplate /* kind, limits, break_impulse, spring */ }
pub struct VehicleDef { pub id: String, pub class: VehicleClass, pub frame: String, pub mounts: Vec<MountDef> /* anchor -> part id */ }
pub struct VehicleAssembly { pub root: BodyHandle, pub parts: Vec<AssembledPart> /* part id, body, joint, health */, pub wheels: [WheelRef; 4] }
pub fn assemble(world: &mut dyn PhysicsWorld, def: &VehicleDef, parts: &PartLibrary, at: Isometry) -> Result<VehicleAssembly>;
pub fn detach(world: &mut dyn PhysicsWorld, v: &mut VehicleAssembly, part: PartIdx) -> Debris;
```
RON example, `data/parts/tire_all_terrain.ron`:

```text
(version: 1, id: "tire.all_terrain", kind: Tire, mesh: "assets/parts/tires/all_terrain.glb#Tire", hulls: [],
 mass: 22.0, inertia_scale: 1.0, health: 600.0, anchors: [], perk_slots: 0,
 stats: Tire(( asphalt_grip: 65, offroad_traction: 65, durability: 60, radius_m: 0.40, width_m: 0.28,
   surfaces: { Asphalt: (mu_peak: 1.00, mu_slide: 0.85, cs: 90000.0, ca: 80000.0),
               Dirt: (mu_peak: 0.80, mu_slide: 0.70, cs: 60000.0, ca: 55000.0),
               Sand: (mu_peak: 0.55, mu_slide: 0.50, cs: 35000.0, ca: 30000.0),
               Mud:  (mu_peak: 0.50, mu_slide: 0.40, cs: 30000.0, ca: 28000.0),
               Rock: (mu_peak: 0.90, mu_slide: 0.75, cs: 80000.0, ca: 70000.0) } )))
```
Tire archetypes follow the plan's table. Numbers are tunable.

| Archetype | Asphalt μ | Off-road μ (dirt / mud) | Durability | Mass (kg) |
| --- | --- | --- | --- | --- |
| Street | 1.05 | 0.55 / 0.30 | 50 | 18 |
| All-terrain | 1.00 | 0.80 / 0.50 | 60 | 22 |
| Mud | 0.85 | 0.85 / 0.75 | 65 | 26 |
| Sand paddle | 0.60 | 0.65 / 0.55, sand 0.95 | 45 | 20 |
| Solid industrial | 0.80 | 0.70 / 0.55 | 95 | 40 |

Vehicle example, `data/vehicles/pickup_4x4.ron`:

```text
(version: 1, id: "vehicle.pickup_4x4", class: Pickup4x4, frame: "frame.ladder_pickup",
 mounts: [ (anchor: "ANCHOR_engine", part: "engine.inline4_rusted"), (anchor: "ANCHOR_trans", part: "trans.manual5"),
           (anchor: "ANCHOR_diff_r", part: "diff.open"), (anchor: "ANCHOR_wheel_fl", part: "tire.street"), ... ,
           (anchor: "ANCHOR_bed", part: "bed.pickup_std"), (anchor: "ANCHOR_mount_bed", part: "mount.heavy_bed") ])
```

## §2 The 4x4 pickup body layout (FATE-23)
Use the 25-body layout from 06a §4, with real meshes from the asset pipeline (§13).

- Suspension: each corner is a control arm on a revolute joint to the frame, with a spring-damper from arm to frame. The front hub has a steering revolute joint, and the wheel spins on a revolute joint with a motor.
- Where Rapier supports it, use a multibody joint chain (frame → arm → hub → wheel) with multibody: true.
- Stability rules:
    - mass ratio between any two joined bodies ≤ 1:60
    - hub and wheel inertia_scale 4
    - 4 substeps
    - CCD on wheels above 30 m/s
- Steering: max angle 0.6 rad, rate 2.5 rad/s, with speed-sensitive reduction to 0.25 rad at 120 km/h (tunable).
- Acceptance tests in the headless runner:
    - `test.pickup.straight`: reaches 100 km/h in under 12 s with the stock inline-4, and drifts sideways less than 0.5 m over 500 m.
    - `test.pickup.slalom`: no body separation, and no joint error above 2 cm.
    - `test.pickup.jump`: a 2 m drop, then it settles within 1.5 s.
    - `test.pickup.crash`: hitting a wall at 80 km/h breaks panels but never the frame joints.

## §3 Drivetrain (FATE-24)

```text
pub struct EngineDef { pub torque_curve: Vec<(f32 /*rpm*/, f32 /*N·m*/)>, pub idle_rpm: f32, pub redline_rpm: f32, pub inertia: f32, pub engine_brake: f32, pub heat_per_kw: f32 }
pub struct GearboxDef { pub ratios: Vec<f32>, pub reverse: f32, pub final_drive: f32, pub shift_time_s: f32, pub efficiency: f32 }
pub enum DiffKind { Open, LimitedSlip{ preload_nm: f32, lock_ratio: f32 }, Locking, Active }
pub struct Drivetrain { pub rpm: f32, pub gear: i8, pub clutch: f32 /*0..1*/, pub throttle: f32 }
impl Drivetrain { pub fn step(&mut self, dt: f32, wheel_omegas: [f32;4], input: &DriveInput) -> [f32;4] /* wheel torques N·m */; }
```
- The engine and gearbox run as a 1D model once per substep.
- Engine torque: T_e = curve(rpm)·throttle − engine_brake·(1−throttle)·rpm/redline.
- Clutch: it transmits T_c = clamp(k_c·(ω_e − ω_g·ratio), ±T_max·clutch). Auto-clutch is fully open below 1.2·idle and closes over 0.3 s.
- Gearbox output: T_out = T_c·ratio·final·efficiency.
- Diffs:
    - Open: splits T_out 50/50.
    - LSD: transfers up to preload + lock_ratio·|T_in| toward the slower wheel.
    - Locking: equalises wheel ω, modelled as a stiff coupling torque k·(ω_l − ω_r).
- The 4x4 has a centre diff (open, or locked in low range).
- Auto shift: up at 0.92·redline, down at 0.45·redline, blocked during shift_time.
- Stock engine "inline4_rusted": curve (1000, 140), (2500, 190), (4000, 210), (5500, 185), (6500, 150) N·m; redline 6,500; about 95 kW.
- Stock gearbox "manual5": ratios [3.6, 2.1, 1.4, 1.0, 0.8], reverse 3.4, final drive 4.1, shift 0.35 s, efficiency 0.9. All tunable.
- The output torque is applied with set_motor or apply_torque on the wheel bodies. Gears are not simulated bodies.

## §4 Tire model (FATE-25)
Each substep, every wheel raycasts (or shape-casts) from the hub along −up for radius + 0.05 m to find the contact point, normal and surface material.

- Normal load: Fz = the spring/contact force estimate, clamped ≥ 0.
- Slip ratio: κ = (ω·r − v_x)/max(|v_x|, 0.5).
- Slip angle: α = atan2(v_y, |v_x| + 0.5).
- Brush model with combined slip: σ = sqrt(σx² + σy²), where σx = κ/(1+κ) and σy = tanα/(1+κ).
- Force magnitude: F = μ·Fz·f(θσ), where θ = C/(3μFz), f(s) = 3s − 3s² + s³ for s &lt; 1, and f = 1 when sliding. μ blends from mu_peak to mu_slide as slide speed rises.
- Direction: split by σx/σ and σy/σ.
- Apply Fx and Fy at the contact patch, on the wheel body for longitudinal force and the hub body for lateral force. The rigid cylinder collider gets friction 0, so the tire model owns grip.
- Low-speed fix: below 1 m/s, blend to a damped static-friction constraint so parked vehicles don't creep.
- Surface ids come from voxel material: asphalt and concrete map to Asphalt, dirt to Dirt, sand to Sand, rock to Rock, and wet dirt to Mud.
- Tests:
    - Skidpad: steady-state lateral g on asphalt is 0.8 to 0.95 for street tires.
    - Braking from 100 km/h stops in 38 to 45 m on asphalt.
    - Mud tires beat street tires on a mud hill climb.

## §5 Voxel terrain (FATE-26)

```text
pub const VOXEL: f32 = 0.5; pub const CHUNK: usize = 32; // 16 m cube
#[derive(Copy,Clone,Eq,PartialEq,Ord,PartialOrd,Hash)] pub struct ChunkCoord { pub x: i32, pub y: i32, pub z: i32, pub lod: u8 }
pub struct Chunk { pub sdf: Box<[i8; 33*33*33]> /* distance in voxel units ×(127/2) clamped, 1-voxel apron */, pub mat: Box<[u8; 33*33*33]>, pub version: u32 }
#[repr(u8)] pub enum Material { Air=0, Dirt, Rock, Sand, Asphalt, Concrete, Grass, Mud, OreIron, OreCopper, OreBauxite, SilicaSand, LithiumBrine, RareEarth }
pub struct Edit { pub brush: Brush /* Sphere, Box, Capsule, Blade{w,h,d} */, pub size: Vec3, pub pos: DVec3Local, pub material: Material, pub op: EditOp /* Add, Remove, Smooth, Paint */, pub seq: u64 }
pub struct WorldData { pub seed: u64, chunks: BTreeMap<ChunkCoord, Chunk>, pub edits: Vec<Edit> }
impl WorldData { pub fn apply(&mut self, e: &Edit) -> SmallVec<[ChunkCoord; 8]> /* dirty */; pub fn sample(&self, p: Vec3) -> (f32, Material); pub fn mined_yield(&self, e: &Edit) -> Vec<(Material, f32 /*kg*/)>; }
```
- Storage is 33³ with a shared apron, so neighbouring chunks mesh without seams.
- An edit Remove returns the mined yield: removed volume × density (dirt 1,500 kg/m³, rock 2,600, ore at 30% purity), tunable.
- Chunk residency: keep chunks within 256 m loaded at LOD0, 512 m at LOD1 and 1,024 m at LOD2. Keep at most 3,000 chunks resident, with LRU eviction.

## §6 Meshing (FATE-27)
- Surface nets: one vertex per surface-crossing cell at the average of the edge crossings, with normals from the SDF gradient. Output is `MeshData` plus a per-vertex material id. Two dominant materials per triangle feed the render blend weights.
- LOD: each level doubles voxel size and halves resolution (sampled from LOD0 at max). Seams between LODs are handled with skirts.
- Jobs run on a worker pool (native rayon, web pool from 06a §9). The main thread only uploads results.
- Budgets (tunable):
    - Mesh one LOD0 chunk in ≤ 1.0 ms native and ≤ 2.5 ms in wasm, single core.
    - Remesh after an edit is visible in under 50 ms.

## §7 Procedural generation (FATE-28)
- Layers:
    1. Continent noise: fBm, 4 octaves, scale 4 km.
    2. Mountains: ridged noise, scale 1 km, amplitude 120 m.
    3. Rivers: flow along noise valleys, carved 3 m deep.
    4. Biomes: from temperature and moisture noise. Phase 1 has temperate plains and rocky hills only.
    5. Ore veins: 3D noise threshold under 4 m depth.
    6. Ruins: a rule-placed Dead Town at the spawn region.
- Dead Town: a road grid of asphalt strips 12 m wide, 6 to 10 prefab houses, a gas station, and 8 wrecked cars as salvage nodes.
- Structures are prefab glTF objects made of breakable rigid pieces, not voxels.
- Generation is deterministic from (seed, ChunkCoord) and produces identical chunks on every platform, checked by a hash test over 64 chunks.
- Generation budget: ≤ 2 ms per chunk native.

## §8 Edits and collider budget (FATE-29)

```text
pub struct ColliderBudget { pub max_rebuilds_per_frame: u32 /*2*/, pub max_ms_per_frame: f32 /*1.5*/, pub radius_m: f32 /*48*/ }
```
- Trimesh colliders exist only for LOD0 chunks within 48 m of any dynamic vehicle body.
- Rebuild order:
    1. Chunks under a wheel.
    2. Then by distance.
- The old collider stays live until the new one is ready, so it is swapped atomically between ticks. The swap tick is recorded, which keeps the sim deterministic.
- Brushes for Phase 1:
    - Shovel: a debug tool, sphere r 1 m.
    - Explosion: sphere r 2 m, Remove.
    - Bulldozer blade: comes later, but the API supports Blade now.
- Moved material:
    1. Removed volume over 0.5 m³ spawns up to 12 small "soil clump" bodies.
    2. Once they rest for 2 s, they re-voxelise with an Add edit at their position.

## §9 Renderer features (FATE-30)

??? warning "Differences from Plane: §9 renderer (FATE-30)"
    - **Decals** are evaluated in the forward shaders, not drawn as deferred
      boxes. This works with MSAA and on WebGL2.
    - **GPU particles** are moved by the vertex shader in closed form, not by
      compute shaders. WebGL2 keeps the CPU-fed path.
    - **Presets** add a High tier. Medium is the spec's 3 × 2048² cascades
      out to 150 m. The numbers live in `data/graphics.ron`.
    - **Height fog** is added to distance fog. Bloom and a post-process slot
      are added for FATE-105. Lighting presets live in `data/lighting.ron`.
    - **Terrain textures** are generated from the material colours.

    See [render](../architecture/render.md) for the details and measurements.

- Terrain: triplanar texturing with 2-material blend weights and stylized flat-ish albedo (texture arrays, 512² per material).
- Instanced vehicle parts: one draw per mesh per material.
- Cascaded shadow maps: 3 cascades, 2048², up to 150 m.
- PBR-lite: metallic/roughness, plus sky ambient from a gradient sky.
- Distance fog.
- Decals for damage and dirt: deferred-style projected boxes, up to 64.
- Particles for dust and sparks: GPU billboards, or CPU-fed on WebGL2.
- Distance LOD for parts: LOD1 merges parts beyond 60 m.
- Budgets (tunable): 60 fps at 1080p on an M1 in browser WebGPU, ≤ 1,500 draw calls, ≤ 1.5 M triangles.

## §10 Damage and part loss (FATE-31)

!!! abstract "Status: FATE-31"
    Implemented in `fate_game::damage`; see the [Damage model](damage-model.md)
    for the formulas, the differences from this section, and the tests.

- Every part has health. Damage per contact is max(0, impulse − 1,500 N·s)·0.02 for blunt impact, and weapon damage applies directly (Phase 2).
- A part at 0 health either:
    - stops working (engine: torque ×0; tire: puncture, so grip ×0.4 and radius −15%), or
    - breaks off, if its joint has a break_impulse.
- Broken-off parts become Debris: dynamic for 20 s (tunable), then despawn into a Salvage pickup worth the part's material bill × 30%.
- Wrecked: the frame is at 0 health, or 3 or more vital parts (engine, transmission, two wheels) are destroyed. Phase 1 respawns the player at the camp with a fresh pickup. The permanent-wreck rule lands in Phase 2 (FATE-46).
- Panel deformation is cosmetic: vertex offsets in the shader from a per-part dent map, 8 dent slots.

## §11 Cargo in the bed (FATE-32)
- Cargo items are rigid bodies, optionally held by straps (distance joints, max 0.05 m slack) to tie-down anchors.
- Settle-weld: weld an item with a temporary Fixed joint when its relative velocity to the bed is under 0.05 m/s and relative angular velocity is under 0.1 rad/s for 0.5 s.
- Release the weld when either:
    - a contact impulse on the item or bed is over 400 N·s (tunable), or
    - bed tilt passes the item's friction angle, atan(μ), with μ 0.6 giving 31°.
- Manifest: `Vec<CargoEntry{item_id, local_pos, local_rot, strapped}>`, always kept current. Far away, or once the vehicle is parked for more than 30 s, cargo bodies despawn into the manifest and respawn from it.
- Test `test.cargo.offroad`: 10 crates, 2 minutes off-road at 40 km/h. Strapped crates stay in, the sleeping or welded count is ≥ 80% while cruising, and the step-time increase over an empty bed is ≤ 10%.
- *As built (FATE-32):* the weld is compound (the item's collider joins the bed's body) rather than a Fixed joint, and it also releases when the bed's apparent gravity tilts past atan(μ) under braking or in turns, or drops under 0.25 g over a bump. See [Cargo in the bed](../architecture/sim.md#cargo-in-the-bed-fate-32).

## §12 Vehicle stats from parts (FATE-33)
Every stat is computed from physical values and shown on a 0 to 100 scale, s = clamp(100·(x − x_min)/(x_max − x_min)). Constants are tunable and live in `data/stats.ron`.

| Stat | Physical quantity x | x_min | x_max |
| --- | --- | --- | --- |
| Top speed | Simulated v_max from power, drag (½ρCdA v³) and gearing | 60 km/h | 300 km/h |
| Acceleration | 1 / (0–100 km/h time) | 1/25 s | 1/3 s |
| Handling | 0.5·norm(steer rate) + 0.3·norm(1/CoG height) + 0.2·norm(roll stiffness) | see file | see file |
| Grip | Asphalt mu_peak × load sensitivity | 0.5 | 1.3 |
| Traction | Mean off-road μ × diff factor (open 1.0, LSD 1.1, locking 1.2) | 0.3 | 1.1 |
| Durability | Frame health + armour health + Σ break_impulse/1000 | 500 | 8000 |
| Payload | Min(spring capacity, frame rating, bed volume × 800 kg/m³) | 0 kg | 20 t |
| Efficiency | 1 / (kWh per km at 60 km/h) | 1/1.0 | 1/0.08 |
| Resonance | Core chip energy capacity | 0 | 100 |

The physical values are computed analytically in `game::stats::compute(&VehicleAssembly) -> VehicleStats`. A headless test checks Top speed and Acceleration against a simulated run, within ±8%.

Implemented in FATE-33: see [Vehicle stats](vehicle-stats.md) for the estimators, the generated constants and the stats of every vehicle.

## §13 Asset pipeline: part-level pickup (FATE-95)
Source: `assets/source/source_engine_vehicles.glb` (moved from `assets/`). It holds 17 textured vehicles from Sketchfab, one mesh per vehicle. The licence is under review with the owner, so treat it as prototype art only (see FATE-96).

1. Run a headless Blender script `tools/blender/inventory.py` that renders a 1024px preview of each of the 17 meshes into `assets/source/previews/`, then picks the pickup-like mesh (about 5 to 6 m long, open bed).
2. Run a headless Blender script `tools/blender/split_pickup.py`:
    1. Re-orient to Y-up with −Z forward, and scale to real size (5.3 m long).
    2. Separate the 4 wheels by loose parts or bounding regions, and centre each on its hub.
    3. Separate the hood, doors, bed and bumpers where the topology allows. Otherwise keep the body as one panel part.
    4. Generate convex hulls `COL_*` for each part with Blender's convex hull, decimated to ≤ 64 verts.
    5. Place `ANCHOR_*` empties: wheel_fl/fr/rl/rr, susp_*, engine, trans, diff_f/r, bed, mount_bed, mount_hood, seat.
    6. Export `assets/vehicles/pickup/pickup.glb` with textures packed, kept under 30k tris and 2k textures.
3. Write `data/vehicles/pickup_4x4.ron` and the part RON files to match the node names.
4. Validate with `fate-tools asset-check assets/vehicles/pickup/pickup.glb data/vehicles/pickup_4x4.ron`: every referenced node exists, hull vert counts are within limits, and anchor axes are orthonormal.

The scripts are committed so any vehicle in the pack can be processed the same way later.

Implemented in FATE-95: see [Asset pipeline](asset-pipeline.md) for what was built, the previews and the generated tables.

## §14 Scavenging and inventory (FATE-34)
- Salvage nodes are wrecks and ruins. Hold Interact for 2.5 s within 4 m to get loot from a node table, for example a wreck gives 8 to 15 scrap steel, 2 to 5 rubber, 0 to 2 copper wire and a 10% chance of glass.
- Mining voxels yields materials via `mined_yield`.
- Pickups are trigger sensors that are auto-collected within 3 m.
- Local inventory: `Inventory{ materials: BTreeMap<MaterialId, u32 /*grams*/>, items: Vec<ItemInstance> }`, capped at 5 t per material in Phase 1.
- Phase 1 saves locally to `save/slot0.ron` (native) and IndexedDB (web). It has no server; Phase 2 moves it to SpacetimeDB behind the meta interface.

Implemented in FATE-34: see [Item model](item-model.md) for the shapes, loot tables, the yield guard, saves and the differences from this section.

## §15 Workbench crafting (FATE-35)

```text
(version: 1, id: "recipe.tire.all_terrain.common", output: "tire.all_terrain", rarity: Common, station: Workbench,
 inputs: [("mat.rubber", 6000), ("mat.scrap_steel", 1500), ("mat.polymer", 500)], time_s: 8.0, requires_pattern: false)
```
- Workbench UI: pick a recipe, see the inputs you own, then Craft. A crafted item goes to inventory.
- Garage action: swap a part on the vehicle. This only happens at the workbench, within 10 m; the vehicle reassembles with the new part.
- The item instance carries a Common fixed perk and no rolls.
- Test: craft all-terrain tires, fit them, and the traction stat goes up.

Implemented in FATE-35: see [Recipes](recipes.md) for the format, swaps, repair and the differences from this section.

## §16 Possession (FATE-36)
- Target: a possessable machine within 15 m and line of sight, such as an abandoned vehicle, a pump station or a turret. The target is highlighted.
- Hold Possess for 1 s. The camera transitions over 0.6 s with a spark VFX travelling between the machines.
- Vehicle possession: control transfers fully. Leaving the old vehicle parks it with the handbrake on.
- Machine possession: a timed control of 20 s, cooldown 30 s. Machines expose an `Possessable` component with a `verbs` list such as "pump on" and "rotate", used by mission scripts.
- Phase 1 scope: possessing vehicles and the pump. Turrets and drones arrive in Phase 2.

Implemented in FATE-36: see [Possession](possession.md) for the rules, the state diagram and the differences from this section.

## §17 Mission 1 "First Host" (FATE-37)
Data file `data/missions/m1_first_host.ron` holds a list of beats. Each beat has a trigger, a set of objectives, and events such as cutscene, spawn, dialogue text or unlock.

1. **Cutscene "Spark fall"** (25 s), timeline `data/cutscenes/m1_intro.ron`:
    - Camera keys: a spline with fov and look-at.
    - Event keys: the spark particle falling at t = 3 s, the impact flash at t = 9 s, and the rusted pickup headlights flickering on at t = 14 s.
    - Subtitle keys. The cutscene can be skipped.
2. **Wake up.** A tutorial overlay covers throttle, steer and brake. Objective: drive 50 m.
3. **Find tires.** A waypoint marks the gas-station wreck. Scavenge 2 wrecks (salvage tutorial). A tire set (Common street) drops.
4. **Fit tires.** A garage prompt appears; equip them (part swap tutorial, using a field toolkit allowed in this mission).
5. **Reach the settlement site,** 1.2 km away over a dirt road and a river ford. On arrival a short 8 s cutscene shows the crystal seed.
6. **Possession tutorial.** Possess an abandoned forklift to lift a crate onto the bed, using the Possession verb on the forklift.
7. **Unlocks.** Settlement camp, workbench (Common crafting) and Possession. The mission is complete, and the save marks `m1_complete`.

Fail and retry: if the vehicle is wrecked, respawn at the last beat checkpoint. Target completion time is 15 to 20 minutes.

Implemented in FATE-37: see [Mission and cutscene format](mission-format.md) for the schemas and the differences from this section, and [Mission 1, "First Host"](../design/mission-1.md) for the beat sheet as built.

## §18 Input, HUD and menus (FATE-38)

??? warning "Differences from Plane: §18 input, HUD and menus (FATE-38)"
    - **egui-wgpu** isn't used: it targets wgpu 30, so `fate-render` has its own egui painter for wgpu 31.
    - **The HUD adds a combat layer** by the lead's FATE-38 scope: a radar, weapons, abilities and super, a boss bar, hit numbers and a feed. Its values are representative until the combat items land. See [UI and HUD design](../design/ui-hud.md).
    - **Tap and hold.** Gamepad Y switches weapon on a tap and possesses on a hold. View opens the inventory on a tap and is the map on a hold (the map screen came with FATE-146).
    - **The damage silhouette** is the vehicle rendered from above, with per-part regions, not a drawn outline.
    - **Inventory, workbench and garage** show representative data until FATE-33 and FATE-34 merge.
    - **Settings** live in `fate_core::settings`, so the tools can generate the [controls tables](../guides/controls.md).

| Action | Keyboard and mouse | Gamepad |
| --- | --- | --- |
| Throttle / brake-reverse | W / S | RT / LT |
| Steer | A / D | Left stick X |
| Handbrake | Space | A / Cross |
| Camera | Mouse | Right stick |
| Interact / scavenge | E (hold) | X / Square (hold) |
| Possess | F (hold) | Y / Triangle (hold) |
| Shift up / down (manual) | Shift / Ctrl | RB / LB |
| Map, Inventory, Pause | M, Tab, Esc | View, Menu (hold for map) |

- Bindings are rebindable in `settings.ron`.
- Input frames match the replay InputFrame (06a §6), so the runner can replay real play.
- HUD: speedometer (km/h), rpm and gear, power-cell charge, a vehicle damage silhouette with per-part health colours, a compass with waypoint, an objective text block, a possession prompt and a pickup toast.
- Menus: title, settings (graphics preset, audio, bindings), pause, inventory, workbench, garage.
- Immediate-mode UI drawn by render, using egui with egui-wgpu.

## §19 Audio (FATE-39)
- The engine is `kira` or a small custom mixer on cpal, with a WebAudio backend on web.
- Sounds:
    - Engine: a granular or looped rpm-layer blend, with 4 layers (idle, low, mid, high) crossfaded by rpm and pitched by load.
    - Tire squeal by slip.
    - Gravel and dirt roll by surface.
    - Impacts by impulse, in 3 tiers.
    - Part break-off and scavenge.
    - UI clicks.
    - Ambient wind.
    - Possession whoosh.
    - Cutscene stingers.
- Assets are free CC0 sources, recorded in CREDITS.md, stored as Ogg Vorbis in `assets/audio/`.
- Budget: ≤ 32 voices and ≤ 1 ms per audio callback.

Implemented in FATE-39: see [audio](../architecture/audio.md) for the mixer, the synthesis, the captures and the differences from this section.

## §20 LOD tiers in single player
- The player's vehicle runs at tier 0 (full).
- Other vehicles: parked or AI vehicles within 150 m are tier 1 with full parts, 150 to 600 m are tier 2 with the chassis and raycast wheels, and beyond that tier 3 is a kinematic pose only.
- Switching tiers keeps the pose and velocities. Part health is kept in the component, never lost.

Implemented: see [LOD tiers](lod-tiers.md) for the tiers, the tier 2 chassis, the cost and the differences from this section.

## §21 Phase 1 gate (FATE-40)
Before the owner playtests, Tiny checks that:

- the slice runs end to end in browser and desktop
- perf budgets pass
- golden replays cover m1
- docs are current

The owner then plays Mission 1 and approves the slice as fun, or lists changes.
