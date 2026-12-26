//! Physics benchmark scenes (spec 06a §4, FATE-13).
//!
//! [`vehicles30`] builds scenario `bench.vehicles30` through the [`PhysicsWorld`]
//! trait only, so every backend (Rapier now, Jolt in FATE-14) runs the identical
//! scene. [`Scene::drive`] applies the seeded scripted inputs for a tick and
//! [`Scene::probe`] runs the stability checks. Timing is left to the caller so the
//! same code runs on wasm.

mod pickup;

pub use pickup::*;

use fate_core::InputFrame;
use fate_core::rng::{self, SCENARIO, WORLDGEN};
use glam::{Quat, Vec3};
use rand_core::Rng;
use rand_pcg::Pcg64Mcg;

use crate::types::*;
use crate::world::PhysicsWorld;

/// Terrain side length, m.
pub const TERRAIN_SIZE: f32 = 512.0;
/// Terrain chunk size, m.
pub const CHUNK: f32 = 16.0;
/// Terrain grid cell, m.
pub const CELL: f32 = 2.0;
/// Noise amplitude, m.
pub const TERRAIN_AMP: f32 = 4.0;
/// Top wheel speed at full throttle, m/s (54 km/h).
pub const V_MAX: f32 = 15.0;
/// Drive torque per wheel, N·m.
pub const DRIVE_TORQUE: f32 = 600.0;
/// Brake torque per wheel, N·m.
pub const BRAKE_TORQUE: f32 = 2_500.0;
/// Steering motor torque, N·m.
pub const STEER_TORQUE: f32 = 800.0;
/// Maximum steering angle used by the script, rad.
pub const STEER_MAX: f32 = 0.5;

/// Scene parameters. [`Default`] is exactly `bench.vehicles30`.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct SceneParams {
    /// RNG seed for terrain phases, ramps and inputs.
    pub seed: u64,
    /// Grid of vehicles (columns, rows).
    pub grid: (u32, u32),
    /// Grid spacing, m.
    pub spacing: f32,
    /// Cargo boxes per bed.
    pub cargo_per_bed: u32,
    /// How many of them are strapped.
    pub strapped_per_bed: u32,
    /// Number of ramps.
    pub ramps: u32,
    /// Per-pickup tunables.
    pub pickup: PickupParams,
    /// Diagnostic only: heightfield chunks instead of trimesh chunks.
    pub heightfield_terrain: bool,
}

impl Default for SceneParams {
    fn default() -> Self {
        Self {
            seed: 1,
            grid: (6, 5),
            spacing: 12.0,
            cargo_per_bed: 10,
            strapped_per_bed: 5,
            ramps: 20,
            pickup: PickupParams::default(),
            heightfield_terrain: false,
        }
    }
}

/// Uniform f32 in [0, 1).
fn unit(r: &mut Pcg64Mcg) -> f32 {
    (r.next_u64() >> 40) as f32 / (1u64 << 24) as f32
}

/// Uniform f32 in [lo, hi).
fn range(r: &mut Pcg64Mcg, lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * unit(r)
}

/// Gentle analytic terrain: three products of sines, amplitude [`TERRAIN_AMP`].
#[derive(Copy, Clone, Debug)]
pub struct Terrain {
    phase: [f32; 4],
}

impl Terrain {
    /// Terrain with phases drawn from `r`.
    pub fn new(r: &mut Pcg64Mcg) -> Self {
        let mut phase = [0.0; 4];
        for p in &mut phase {
            *p = range(r, 0.0, std::f32::consts::TAU);
        }
        Self { phase }
    }

    /// Height at (x, z).
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let p = self.phase;
        // libm, not std: std's sin is the platform's and differs between targets.
        use libm::sinf;
        let n = 0.45 * sinf(0.05 * x + p[0]) * sinf(0.043 * z + p[1])
            + 0.35 * sinf(0.021 * x + 0.017 * z + p[2])
            + 0.2 * sinf(0.11 * x - 0.09 * z + p[3]);
        TERRAIN_AMP * n
    }
}

/// Per-vehicle scripted driver state.
#[derive(Copy, Clone, Debug)]
pub struct Driver {
    /// Throttle in [0.6, 1.0].
    pub throttle: f32,
    /// Steering in [-1, 1].
    pub steer: f32,
    /// Tick offset of this driver's 2 s and 10 s cycles.
    pub phase: u32,
}

/// The built scene.
#[derive(Clone)]
pub struct Scene {
    /// Parameters it was built with.
    pub params: SceneParams,
    /// The analytic terrain the trimesh samples.
    pub terrain: Terrain,
    /// All pickups.
    pub vehicles: Vec<Pickup>,
    /// Cargo boxes.
    pub cargo: Vec<BodyHandle>,
    /// Cargo straps.
    pub straps: Vec<JointHandle>,
    /// Body count.
    pub bodies: u32,
    /// Joint count.
    pub joints: u32,
    /// Collider count.
    pub colliders: u32,
    drivers: Vec<Driver>,
    rng: Pcg64Mcg,
}

/// Builds `bench.vehicles30` (or a variant) into `w`.
pub fn vehicles30<W: PhysicsWorld>(w: &mut W, params: &SceneParams) -> Scene {
    // World generation (terrain phases, then ramps) and scripted inputs use the
    // conventions' (seed, stream id) streams from fate-core.
    let mut world_rng = rng::stream(params.seed, WORLDGEN);
    let terrain = Terrain::new(&mut world_rng);
    let mut colliders = 0u32;
    let mut bodies = 0u32;

    // Terrain: one fixed body, 32×32 trimesh chunks.
    let ground = w.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        ..Default::default()
    });
    bodies += 1;
    let tg = CollisionGroups::new(groups::TERRAIN, groups::ALL);
    let n_chunks = (TERRAIN_SIZE / CHUNK) as i32;
    let cells = (CHUNK / CELL) as u32;
    let half = TERRAIN_SIZE * 0.5;
    for cz in 0..n_chunks {
        for cx in 0..n_chunks {
            let x0 = -half + cx as f32 * CHUNK;
            let z0 = -half + cz as f32 * CHUNK;
            if params.heightfield_terrain {
                let n = cells + 1;
                let mut heights = Vec::with_capacity((n * n) as usize);
                for j in 0..n {
                    for i in 0..n {
                        heights.push(terrain.height(x0 + i as f32 * CELL, z0 + j as f32 * CELL));
                    }
                }
                let mut c = ColliderDesc::new(Shape::HeightField {
                    rows: n,
                    cols: n,
                    heights,
                    scale: Vec3::new(CHUNK, 1.0, CHUNK),
                });
                c.offset = Vec3::new(x0 + CHUNK * 0.5, 0.0, z0 + CHUNK * 0.5);
                c.groups = tg;
                c.friction = 0.9;
                w.add_collider(ground, &c);
                colliders += 1;
                continue;
            }
            let mut verts = Vec::with_capacity(((cells + 1) * (cells + 1)) as usize);
            for j in 0..=cells {
                for i in 0..=cells {
                    let x = x0 + i as f32 * CELL;
                    let z = z0 + j as f32 * CELL;
                    verts.push(Vec3::new(x, terrain.height(x, z), z));
                }
            }
            let mut idx = Vec::with_capacity((cells * cells * 2) as usize);
            let row = cells + 1;
            for j in 0..cells {
                for i in 0..cells {
                    let a = j * row + i;
                    let (b, c, d) = (a + 1, a + row, a + row + 1);
                    // Counter-clockwise seen from above (+Y).
                    idx.push([a, c, b]);
                    idx.push([b, c, d]);
                }
            }
            let mut c = ColliderDesc::new(Shape::TriMesh { verts, idx });
            c.groups = tg;
            c.friction = 0.9;
            w.add_collider(ground, &c);
            colliders += 1;
        }
    }
    // Perimeter walls keep the scripted drivers on the map.
    for (pos, h) in [
        (Vec3::new(0.0, 0.0, -half), Vec3::new(half, 8.0, 1.0)),
        (Vec3::new(0.0, 0.0, half), Vec3::new(half, 8.0, 1.0)),
        (Vec3::new(-half, 0.0, 0.0), Vec3::new(1.0, 8.0, half)),
        (Vec3::new(half, 0.0, 0.0), Vec3::new(1.0, 8.0, half)),
    ] {
        let mut c = ColliderDesc::new(Shape::Cuboid(h));
        c.offset = pos;
        c.groups = tg;
        w.add_collider(ground, &c);
        colliders += 1;
    }

    // Ramps: solid wedges (5 m wide, 10 m long, rising to 1.5 m) on a ring outside
    // the spawn grid. The base is buried 3 m so nothing can get underneath, which
    // keeps the wheel-tunnelling raycast free of false positives.
    let wedge: Vec<Vec3> = [-2.5f32, 2.5]
        .iter()
        .flat_map(|&x| {
            [
                Vec3::new(x, -3.0, -5.0),
                Vec3::new(x, -3.0, 5.0),
                Vec3::new(x, 0.0, 5.0),
                Vec3::new(x, 1.5, -5.0),
            ]
        })
        .collect();
    for _ in 0..params.ramps {
        let ang = range(&mut world_rng, 0.0, std::f32::consts::TAU);
        let rad = range(&mut world_rng, 45.0, 150.0);
        let (x, z) = (rad * libm::cosf(ang), rad * libm::sinf(ang));
        let yaw = range(&mut world_rng, 0.0, std::f32::consts::TAU);
        let rot = Quat::from_rotation_y(yaw);
        let mut c = ColliderDesc::new(Shape::ConvexHull(wedge.clone()));
        c.offset = Vec3::new(x, terrain.height(x, z), z);
        c.rot = rot;
        c.groups = tg;
        c.friction = 0.9;
        w.add_collider(ground, &c);
        colliders += 1;
    }

    let mut rng = rng::stream(params.seed, SCENARIO);
    // Pickups on the grid, heading −Z.
    let (gx, gz) = params.grid;
    let mut vehicles = Vec::new();
    let mut cargo = Vec::new();
    let mut straps = Vec::new();
    let mut drivers = Vec::new();
    for vz in 0..gz {
        for vx in 0..gx {
            let x = (vx as f32 - (gx - 1) as f32 * 0.5) * params.spacing;
            let z = (vz as f32 - (gz - 1) as f32 * 0.5) * params.spacing;
            let ground_y = [-1.0f32, 1.0]
                .iter()
                .flat_map(|sx| AXLE_Z.iter().map(move |az| (*sx, *az)))
                .map(|(sx, az)| terrain.height(x + sx * WHEEL_X, z + az))
                .fold(f32::MIN, f32::max);
            let origin = Vec3::new(x, ground_y + RIDE_HEIGHT + 0.05, z);
            let pk = build_pickup(w, origin, Quat::IDENTITY, Vec3::ZERO, &params.pickup);
            bodies += pk.bodies.len() as u32;
            colliders += 25 + 4;
            // Cargo in two columns along the bed.
            let rows = params.cargo_per_bed.div_ceil(2);
            for k in 0..params.cargo_per_bed {
                let col = (k % 2) as f32 * 2.0 - 1.0;
                let rowi = (k / 2) as f32;
                let bed_local = Vec3::new(col * 0.35, 0.0, 1.3 - 1.0 + rowi * (2.0 / rows as f32));
                let p = origin + bed_local + Vec3::Y * (BED_FLOOR_TOP + 0.16);
                let cb = w.add_body(&BodyDesc {
                    pos: p,
                    mass: Some(20.0),
                    ..Default::default()
                });
                let mut c = ColliderDesc::new(Shape::Cuboid(Vec3::new(0.2, 0.15, 0.15)));
                c.groups = CollisionGroups::new(groups::CARGO, groups::ALL);
                c.friction = 0.6;
                w.add_collider(cb, &c);
                bodies += 1;
                colliders += 1;
                cargo.push(cb);
                if k < params.strapped_per_bed {
                    // Strap from the box centre to the bed floor below it.
                    let floor = p - Vec3::Y * 0.16;
                    let bed_pos = origin + Vec3::new(0.0, 0.33, 1.3);
                    let mut d = JointDesc::new(
                        pk.bed,
                        cb,
                        Isometry::from_pos(floor - bed_pos),
                        Isometry::IDENTITY,
                        JointKind::Distance {
                            min: 0.0,
                            max: 0.16 + 0.05,
                        },
                    );
                    d.multibody = false;
                    straps.push(w.add_joint(&d));
                }
            }
            drivers.push(Driver {
                throttle: range(&mut rng, 0.6, 1.0),
                steer: range(&mut rng, -1.0, 1.0),
                phase: (rng.next_u64() % 120) as u32,
            });
            vehicles.push(pk);
        }
    }
    let joints = vehicles.iter().map(|v| v.joints.len() as u32).sum::<u32>() + straps.len() as u32;
    Scene {
        params: *params,
        terrain,
        vehicles,
        cargo,
        straps,
        bodies,
        joints,
        colliders,
        drivers,
        rng,
    }
}

/// Relative rotation angle of `b` about `a`'s local Y axis.
fn yaw_between(a: Quat, b: Quat) -> f32 {
    let q = a.inverse() * b;
    2.0 * libm::atan2f(q.y, q.w)
}

impl Scene {
    /// The scripted inputs for `tick`, one [`InputFrame`] per pickup, quantised
    /// like replay frames. Throttle 0.6–1.0 and steering are re-rolled every 2 s
    /// and each pickup brakes hard for 1 s every 10 s, at a per-pickup phase.
    /// Stateful: call once per tick, in order.
    pub fn script(&mut self, tick: u32) -> Vec<InputFrame> {
        self.drivers
            .iter_mut()
            .map(|d| {
                let t = tick + d.phase;
                if t.is_multiple_of(120) && tick > 0 {
                    d.throttle = range(&mut self.rng, 0.6, 1.0);
                    d.steer = range(&mut self.rng, -1.0, 1.0);
                }
                let braking = (t % 600) < 60 && tick >= 60;
                InputFrame {
                    throttle: if braking {
                        0
                    } else {
                        InputFrame::axis(d.throttle)
                    },
                    brake: if braking { 255 } else { 0 },
                    steer: InputFrame::axis(d.steer),
                    ..Default::default()
                }
            })
            .collect()
    }

    /// Applies one input frame per pickup (missing frames count as idle): wheel
    /// velocity motors for throttle and brake, and a proportional steering motor.
    pub fn apply<W: PhysicsWorld>(&self, w: &mut W, inputs: &[InputFrame]) {
        for (k, v) in self.vehicles.iter().enumerate() {
            let i = inputs.get(k).copied().unwrap_or_default();
            for &j in &v.wheel_joints {
                if !w.joint_exists(j) {
                    continue;
                }
                if i.brake > 0 {
                    w.set_motor(j, 0.0, BRAKE_TORQUE * i.brake_f32());
                } else {
                    // Forward is −Z; rolling that way spins the wheel about −X.
                    w.set_motor(j, -i.throttle_f32() * V_MAX / WHEEL_R, DRIVE_TORQUE);
                }
            }
            let target = i.steer_f32() * STEER_MAX;
            for (s, &j) in v.steer_joints.iter().enumerate() {
                if !w.joint_exists(j) {
                    continue;
                }
                let (arm, hub) = v.steer_bodies[s];
                let angle = yaw_between(w.body_state(arm).rot, w.body_state(hub).rot);
                let vel = ((target - angle) * 8.0).clamp(-4.0, 4.0);
                w.set_motor(j, vel, STEER_TORQUE);
            }
        }
    }

    /// [`script`](Self::script) then [`apply`](Self::apply) for `tick`.
    pub fn drive<W: PhysicsWorld>(&mut self, w: &mut W, tick: u32) {
        let inputs = self.script(tick);
        self.apply(w, &inputs);
    }

    /// Runs the stability probes and accumulates them into `s`.
    pub fn probe<W: PhysicsWorld>(&self, w: &W, s: &mut Stability) {
        s.ticks += 1;
        let mut tick_nan = 0;
        let mut max_speed = 0.0f32;
        let mut over = 0;
        let check = |st: &BodyState, nan: &mut u32, over: &mut u32, max_speed: &mut f32| {
            let finite = st.pos.is_finite()
                && st.rot.is_finite()
                && st.lin_vel.is_finite()
                && st.ang_vel.is_finite();
            if !finite {
                *nan += 1;
                return;
            }
            let v = st.lin_vel.length();
            *max_speed = max_speed.max(v);
            if v > 120.0 {
                *over += 1;
            }
        };
        for v in &self.vehicles {
            for &b in &v.bodies {
                check(&w.body_state(b), &mut tick_nan, &mut over, &mut max_speed);
            }
            for rj in &v.rigid {
                if !w.joint_exists(rj.joint) {
                    continue;
                }
                let (a, b) = (w.body_state(rj.a), w.body_state(rj.b));
                let pa = a.pos + a.rot * rj.anchor_a;
                let pb = b.pos + b.rot * rj.anchor_b;
                let drift = pa.distance(pb);
                if drift.is_finite() {
                    s.max_joint_drift_m = s.max_joint_drift_m.max(drift);
                    if drift > 0.02 {
                        s.joint_drift_violations += 1;
                    }
                }
            }
            for &wheel in &v.wheels {
                let st = w.body_state(wheel);
                if !st.pos.is_finite() {
                    continue;
                }
                let filter = QueryFilter {
                    groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
                    ..Default::default()
                };
                if let Some(hit) = w.raycast(st.pos + Vec3::Y * 20.0, -Vec3::Y, 40.0, filter) {
                    // Wheel centre more than half a radius below the surface it sits on.
                    if st.pos.y < hit.point.y - WHEEL_R * 0.5 {
                        s.wheel_tunnelling += 1;
                    }
                }
            }
        }
        for &b in &self.cargo {
            check(&w.body_state(b), &mut tick_nan, &mut over, &mut max_speed);
        }
        s.nan_bodies += tick_nan;
        s.overspeed_bodies += over;
        s.max_speed_ms = s.max_speed_ms.max(max_speed);
    }
}

/// Accumulated stability counters (06a §4).
#[derive(Copy, Clone, Default, PartialEq, Debug)]
pub struct Stability {
    /// Ticks probed.
    pub ticks: u32,
    /// Body-ticks with a non-finite state.
    pub nan_bodies: u32,
    /// Body-ticks faster than 120 m/s.
    pub overspeed_bodies: u32,
    /// Fastest body seen, m/s.
    pub max_speed_ms: f32,
    /// Largest anchor separation on a non-spring joint, m.
    pub max_joint_drift_m: f32,
    /// Joint-ticks with drift above 2 cm.
    pub joint_drift_violations: u32,
    /// Wheel-ticks with the wheel centre below the terrain surface.
    pub wheel_tunnelling: u32,
}

impl Stability {
    /// Whether every check passed.
    pub fn pass(&self) -> bool {
        self.nan_bodies == 0
            && self.overspeed_bodies == 0
            && self.joint_drift_violations == 0
            && self.wheel_tunnelling == 0
    }
}

/// Result of the 160 km/h impact test.
#[derive(Copy, Clone, Default, PartialEq, Debug)]
pub struct ImpactResult {
    /// Stability counters over the run.
    pub stability: Stability,
    /// Joints broken by the impact.
    pub joints_broken: u32,
    /// Frame speed just before impact, m/s.
    pub speed_before_ms: f32,
}

impl ImpactResult {
    /// No NaN and no body above 120 m/s. Drift is expected once joints break.
    pub fn pass(&self) -> bool {
        self.stability.nan_bodies == 0 && self.stability.overspeed_bodies == 0
    }
}

/// One pickup at 160 km/h drives into a 1 m step on flat ground (06a §4).
pub fn high_speed_impact<W: PhysicsWorld>(
    w: &mut W,
    cfg: &StepConfig,
    p: &PickupParams,
) -> ImpactResult {
    let ground = w.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        ..Default::default()
    });
    let tg = CollisionGroups::new(groups::TERRAIN, groups::ALL);
    let mut floor = ColliderDesc::new(Shape::Cuboid(Vec3::new(50.0, 0.5, 200.0)));
    floor.offset = Vec3::new(0.0, -0.5, -100.0);
    floor.groups = tg;
    floor.friction = 0.9;
    w.add_collider(ground, &floor);
    // The step: a 1 m high block across the road, 30 m ahead.
    let mut step = ColliderDesc::new(Shape::Cuboid(Vec3::new(20.0, 0.5, 5.0)));
    step.offset = Vec3::new(0.0, 0.5, -35.0);
    step.groups = tg;
    w.add_collider(ground, &step);

    let v = 160.0 / 3.6;
    let pk = build_pickup(
        w,
        Vec3::new(0.0, RIDE_HEIGHT, 0.0),
        Quat::IDENTITY,
        Vec3::new(0.0, 0.0, -v),
        p,
    );
    let scene = Scene {
        params: SceneParams::default(),
        terrain: Terrain::new(&mut rng::stream(0, WORLDGEN)),
        vehicles: vec![pk.clone()],
        cargo: Vec::new(),
        straps: Vec::new(),
        bodies: 26,
        joints: pk.joints.len() as u32,
        colliders: 0,
        drivers: Vec::new(),
        rng: rng::stream(0, SCENARIO),
    };
    let mut out = ImpactResult::default();
    let mut ev = Vec::new();
    for t in 0..240u32 {
        for &j in &pk.wheel_joints {
            if w.joint_exists(j) {
                w.set_motor(j, -v / WHEEL_R, DRIVE_TORQUE);
            }
        }
        if t == 30 {
            out.speed_before_ms = w.body_state(pk.frame).lin_vel.length();
        }
        w.step(cfg, &mut ev);
        let mut s = out.stability;
        // Wheel tunnelling against a flat floor is not meaningful once parts fly off;
        // count NaN and speed only.
        scene.probe(w, &mut s);
        out.stability = s;
    }
    out.joints_broken = ev
        .iter()
        .filter(|e| matches!(e, PhysicsEvent::JointBroken { .. }))
        .count() as u32;
    out
}
