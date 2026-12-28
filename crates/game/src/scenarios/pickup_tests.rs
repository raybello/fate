//! The 4x4 pickup acceptance scenarios: spec 06b §2 (FATE-23) and the tyre
//! tests of §4 (FATE-25). Each one drives the art pickup
//! (`vehicle.pickup_4x4_art`) through the
//! [`VehicleController`](crate::vehicle::VehicleController), and
//! [`PickupProbe`] records what the tests in `tests/pickup.rs` and
//! `tests/tires.rs` check.
//!
//! | Id | What happens |
//! | --- | --- |
//! | `test.pickup.straight` | Full throttle, wheel straight, 40 s on flat ground |
//! | `test.pickup.slalom` | About 50 km/h through a gate every 30 m, steering left and right |
//! | `test.pickup.jump` | Dropped from 2 m, no input |
//! | `test.pickup.crash` | Into a concrete wall at 80 km/h |
//! | `test.tire.skidpad` | Street tyres, fixed steering, speed rising slowly on asphalt |
//! | `test.tire.braking` | Street tyres, full brake from above 100 km/h on asphalt |
//! | `test.tire.mud_hill_mud` | Mud tyres up a 25° mud slope |
//! | `test.tire.mud_hill_street` | Street tyres up the same slope |
//! | `test.tire.parked` | Brakes on, parked on a 20° asphalt slope for 62 s |
//! | `test.pickup.accel` | Stock drivetrain, full throttle on a 3 km road (FATE-24) |
//! | `test.pickup.turn_circle` | Full lock left at 2.5 m/s on asphalt (FATE-107) |
//! | `test.pickup.bumps_30`, `_60`, `_90` | The bump course at 30, 60 and 90 km/h (FATE-107) |
//!
//! Since the drivetrain (FATE-24), throttle no longer caps speed, so the
//! slalom, crash and skidpad hold their target speed with a [`SpeedGovernor`]:
//! a scenario system that lowers the driver's throttle above the target.

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::{Surface, VehicleDef};
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape,
    groups,
};

use super::Scenario;
use crate::content;
use crate::physics::{self, Physics, PhysicsStep};
use crate::vehicle::{self, DriverInput, GroundSurfaces, Vehicles};

/// The vehicle every pickup test drives.
pub const PICKUP: &str = "vehicle.pickup_4x4_art";
/// 100 km/h in m/s.
pub const KMH_100: f32 = 100.0 / 3.6;
/// 80 km/h in m/s.
pub const KMH_80: f32 = 80.0 / 3.6;
/// Distance from the start to the crash wall's face, m.
pub const WALL_AT: f32 = 200.0;
/// Tick at which `test.tire.braking` brakes.
pub const BRAKE_TICK: u32 = 840;
/// Height of the top of the mud hill above the flat ground, m.
pub const MUD_HILL_TOP: f32 = 21.1;

/// Rotation about X by 25° (up the mud hill toward −Z), exact constants.
const TILT_25: Quat = Quat::from_xyzw(0.216_439_6, 0.0, 0.0, 0.976_296);
/// Rotation about X by 20°, exact constants.
const TILT_20: Quat = Quat::from_xyzw(0.173_648_18, 0.0, 0.0, 0.984_807_7);

/// Turn-circle test speed, m/s.
pub const TURN_SPEED: f32 = 2.5;
/// Bump course: distance from the start to the speed hump, m. The pickup
/// drives toward −Z, so a distance `d` is at `z = −d`.
pub const HUMP_AT: f32 = 250.0;
/// Speed hump length and height, m.
pub const HUMP: (f32, f32) = (1.2, 0.06);
/// Kerb under the right wheels: from, to (distance, m) and height, m.
pub const KERB: (f32, f32, f32) = (320.0, 330.0, 0.10);
/// Washboard: from, to (distance, m), wavelength and amplitude, m.
pub const WASHBOARD: (f32, f32, f32, f32) = (400.0, 440.0, 0.75, 0.015);
/// Potholes (left wheels, then right): start distances, m.
pub const POTHOLES: [f32; 2] = [520.0, 560.0];
/// Pothole length and depth, m.
pub const POTHOLE: (f32, f32) = (0.8, 0.06);
/// Bump course end: the last feature is behind by here, m.
pub const COURSE_END: f32 = 640.0;

/// Skidpad steering input.
const STEER: f32 = 0.5;

/// Which test.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PickupTestKind {
    /// `test.pickup.straight`.
    Straight,
    /// `test.pickup.slalom`.
    Slalom,
    /// `test.pickup.jump`.
    Jump,
    /// `test.pickup.crash`.
    Crash,
    /// `test.pickup.drop30`: dropped 30 m onto rock (FATE-31).
    Drop30,
    /// `test.tire.skidpad`.
    Skidpad,
    /// `test.tire.braking`.
    Braking,
    /// `test.tire.mud_hill_mud`.
    MudHillMud,
    /// `test.tire.mud_hill_street`.
    MudHillStreet,
    /// `test.tire.parked`.
    Parked,
    /// `test.pickup.accel`.
    Accel,
    /// `test.pickup.turn_circle`.
    TurnCircle,
    /// `test.pickup.bumps_30`.
    Bumps30,
    /// `test.pickup.bumps_60`.
    Bumps60,
    /// `test.pickup.bumps_90`.
    Bumps90,
}

impl PickupTestKind {
    /// Bump-course speed, m/s, for the bump-course tests.
    pub fn bump_speed(self) -> Option<f32> {
        match self {
            PickupTestKind::Bumps30 => Some(30.0 / 3.6),
            PickupTestKind::Bumps60 => Some(60.0 / 3.6),
            PickupTestKind::Bumps90 => Some(90.0 / 3.6),
            _ => None,
        }
    }
}

/// A scenario's target speed: the throttle is cut back above it.
#[derive(Resource, Copy, Clone, Debug)]
pub struct SpeedGovernor(pub PickupTestKind);

impl SpeedGovernor {
    /// Target speed at `tick`, m/s, or `None` for no limit.
    pub fn target(&self, tick: u32) -> Option<f32> {
        match self.0 {
            PickupTestKind::Slalom => Some(15.0),
            PickupTestKind::Crash => Some(KMH_80 + 0.5),
            // Rising from 6 to 30 m/s over 60 s.
            PickupTestKind::Skidpad => Some(6.0 + 24.0 * tick.saturating_sub(30) as f32 / 3570.0),
            PickupTestKind::TurnCircle => Some(TURN_SPEED),
            k => k.bump_speed(),
        }
    }
}

fn govern(
    tick: Res<Tick>,
    gov: Res<SpeedGovernor>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    mut q: Query<&mut vehicle::VehicleController>,
) {
    let Some(target) = gov.target(tick.0) else {
        return;
    };
    let Some(entry) = v.0.first() else { return };
    let speed = p.world.body_state(entry.assembly.root).lin_vel.length();
    if let Ok(mut c) = q.get_mut(entry.entity) {
        c.throttle = c.throttle.min(((target - speed) * 0.5).clamp(0.0, 1.0));
        // On the bump course, keep to the middle of the road: a lateral
        // position controller (ωn 0.8 rad/s, ζ 0.8) turned into a
        // steering angle with δ = −a L / v² (a toward −X, the left, needs a
        // positive, leftward, angle).
        if gov.0.bump_speed().is_some()
            && let Some(ctrl) = &entry.controller
        {
            let s = p.world.body_state(entry.assembly.root);
            let a = -0.64 * s.pos.x - 1.28 * s.lin_vel.x;
            let delta = -a * entry.steer_geometry.0 / (speed.max(3.0) * speed.max(3.0));
            // Positive steer input turns right, which is a negative angle.
            let lock = vehicle::steer_limit(&ctrl.steering, speed);
            c.steer = (-delta / lock).clamp(-0.3, 0.3);
        }
    }
}

/// Per-tick record of the pickup, for the tests.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct PickupProbe {
    /// Frame position each tick.
    pub pos: Vec<Vec3>,
    /// Frame velocity each tick.
    pub vel: Vec<Vec3>,
    /// Frame yaw rate (about its up axis) each tick, rad/s.
    pub yaw_rate: Vec<f32>,
    /// Largest rigid-joint error each tick, m.
    pub joint_error: Vec<f32>,
    /// Parts attached each tick.
    pub attached: Vec<u32>,
    /// Each wheel each tick, in assembly order (FATE-107; any number of
    /// wheels since FATE-109).
    pub wheels: Vec<Vec<WheelSample>>,
    /// Frame roll each tick, rad (positive: right side down).
    pub roll: Vec<f32>,
    /// Frame pitch each tick, rad (positive: nose up).
    pub pitch: Vec<f32>,
    /// Mean front steering command each tick, rad (positive: left).
    pub steer: Vec<f32>,
}

/// One wheel on one tick, for the FATE-107 tests.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct WheelSample {
    /// The tyre touches the ground.
    pub contact: bool,
    /// tan of the slip angle.
    pub tan_alpha: f32,
    /// Normal load, N.
    pub fz: f32,
    /// Lateral force, N.
    pub fy: f32,
    /// Lean against the ground, rad.
    pub lean: f32,
    /// Suspension on this tick.
    pub susp: vehicle::SuspensionTelemetry,
}

impl PickupProbe {
    /// Largest joint error over the run, m.
    pub fn max_joint_error(&self) -> f32 {
        self.joint_error.iter().copied().fold(0.0, f32::max)
    }
    /// First tick whose speed reaches `v` m/s.
    pub fn first_tick_at_speed(&self, v: f32) -> Option<usize> {
        self.vel.iter().position(|u| u.length() >= v)
    }
}

fn record(
    p: Res<Physics>,
    v: Res<Vehicles>,
    mut probe: ResMut<PickupProbe>,
    q: Query<&vehicle::ControlState>,
) {
    let Some(entry) = v.0.first() else { return };
    let w: Vec<WheelSample> = entry
        .tires
        .iter()
        .zip(&entry.susp)
        .map(|(tire, susp)| {
            let t = &tire.telemetry;
            WheelSample {
                contact: t.contact,
                tan_alpha: t.tan_alpha,
                fz: t.fz,
                fy: t.fy,
                lean: t.lean,
                susp: *susp,
            }
        })
        .collect();
    probe.wheels.push(w);
    probe
        .steer
        .push(q.get(entry.entity).map_or(0.0, |c| c.steer_cmd));
    let a = &entry.assembly;
    let s = p.world.body_state(a.root);
    probe.pos.push(s.pos);
    probe.vel.push(s.lin_vel);
    probe.yaw_rate.push((s.rot.inverse() * s.ang_vel).y);
    // Roll and pitch from the frame's right and forward axes.
    let right = s.rot * Vec3::X;
    let fwd = s.rot * Vec3::NEG_Z;
    probe.roll.push(libm::asinf((-right.y).clamp(-1.0, 1.0)));
    probe.pitch.push(libm::asinf(fwd.y.clamp(-1.0, 1.0)));
    probe.joint_error.push(a.joint_error(&p.world));
    probe
        .attached
        .push(a.parts.iter().filter(|pt| pt.attached).count() as u32);
}

/// A fixed box with `surface` at `pos`, tracked for the renderer.
pub fn fixed_box(app: &mut App, half: Vec3, pos: Vec3, rot: Quat, surface: Surface) -> BodyHandle {
    let shape = Shape::Cuboid(half);
    let body = {
        let mut p = app.world.resource_mut::<Physics>();
        let g = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos,
            rot,
            ..Default::default()
        });
        let mut c = ColliderDesc::new(shape.clone());
        c.friction = 1.0;
        c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
        p.world.add_collider(g, &c);
        g
    };
    app.world
        .resource_mut::<GroundSurfaces>()
        .by_body
        .insert(body, surface);
    let _ = physics::track(
        app,
        body,
        BodyKind::Fixed,
        vec![(shape, Isometry::IDENTITY)],
    );
    body
}

/// Height of the bump course at `x` (right) and distance `d` along the road, m.
pub fn course_height(x: f32, d: f32) -> f32 {
    use std::f32::consts::TAU;
    let mut h = 0.0;
    if (HUMP_AT..HUMP_AT + HUMP.0).contains(&d) {
        h += HUMP.1 * 0.5 * (1.0 - libm::cosf(TAU * (d - HUMP_AT) / HUMP.0));
    }
    if (KERB.0..KERB.1).contains(&d) && x >= 0.45 {
        h += KERB.2;
    }
    if (WASHBOARD.0..WASHBOARD.1).contains(&d) {
        h += WASHBOARD.3 * libm::sinf(TAU * (d - WASHBOARD.0) / WASHBOARD.2);
    }
    for (k, &at) in POTHOLES.iter().enumerate() {
        let side = if k == 0 {
            x < -0.3 && x > -1.5
        } else {
            x > 0.3 && x < 1.5
        };
        if side && (at..at + POTHOLE.0).contains(&d) {
            h -= POTHOLE.1 * 0.5 * (1.0 - libm::cosf(TAU * (d - at) / POTHOLE.0));
        }
    }
    h
}

/// The bump course: a 12 m asphalt heightfield road from 20 m behind the
/// start to 900 m ahead (see [`heightfield_road`]).
fn bump_course(app: &mut App) {
    let fine = [
        (HUMP_AT, HUMP_AT + HUMP.0),
        (KERB.0, KERB.1),
        (WASHBOARD.0, WASHBOARD.1),
        (POTHOLES[0], POTHOLES[0] + POTHOLE.0),
        (POTHOLES[1], POTHOLES[1] + POTHOLE.0),
    ];
    heightfield_road(app, course_height, &fine, 900.0, 10.0, Surface::Asphalt);
}

/// A 12 m heightfield road toward −Z, from 20 m behind the start to `ahead`
/// m ahead, 0.1 m between rows and 0.25 m between columns, on a flat box
/// 0.3 m lower. `height(x, d)` gives the height at `x` (right) and distance
/// `d`. Clients draw no heightfields, so it also gets a render-only mesh with
/// 0.1 m rows within `fine` stretches and `coarse` m rows elsewhere.
pub(crate) fn heightfield_road(
    app: &mut App,
    height: fn(f32, f32) -> f32,
    fine: &[(f32, f32)],
    ahead: f32,
    coarse: f32,
    surface: Surface,
) {
    let (width, back) = (12.0_f32, 20.0_f32);
    let len = back + ahead;
    let rows = (len / 0.1).round() as u32 + 1;
    let cols = (width / 0.25).round() as u32 + 1;
    let mut heights = Vec::with_capacity((rows * cols) as usize);
    for r in 0..rows {
        // Row 0 is at local z = −len/2, the far end (distance `ahead`).
        let z = -ahead + len * r as f32 / (rows - 1) as f32;
        for c in 0..cols {
            let x = -0.5 * width + width * c as f32 / (cols - 1) as f32;
            heights.push(height(x, -z));
        }
    }
    let shape = Shape::HeightField {
        rows,
        cols,
        heights,
        scale: Vec3::new(width, 1.0, len),
    };
    let body = {
        let mut p = app.world.resource_mut::<Physics>();
        let g = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: Vec3::new(0.0, 0.0, 0.5 * (back - ahead)),
            ..Default::default()
        });
        let mut c = ColliderDesc::new(shape);
        c.friction = 1.0;
        c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
        p.world.add_collider(g, &c);
        g
    };
    app.world
        .resource_mut::<GroundSurfaces>()
        .by_body
        .insert(body, surface);
    let mut ds = Vec::new();
    let mut d = -back;
    while d <= ahead {
        ds.push(d);
        let near = fine.iter().any(|&(a, b)| d >= a - 0.5 && d < b + 0.5);
        let step = if near { 0.1 } else { coarse };
        // Land exactly on the start of the next fine stretch.
        let next = fine
            .iter()
            .map(|&(a, _)| a - 0.5)
            .filter(|&a| a > d + 1e-3)
            .fold(f32::MAX, f32::min);
        d = (d + step).min(next);
    }
    let origin_z = 0.5 * (back - ahead);
    let mut verts = Vec::with_capacity(ds.len() * cols as usize);
    for &d in &ds {
        for c in 0..cols {
            let x = -0.5 * width + width * c as f32 / (cols - 1) as f32;
            verts.push(Vec3::new(x, height(x, d), -d - origin_z));
        }
    }
    let mut idx = Vec::new();
    for r in 0..ds.len() as u32 - 1 {
        for c in 0..cols - 1 {
            let (a, b) = (r * cols + c, (r + 1) * cols + c);
            idx.push([a, b, a + 1]);
            idx.push([a + 1, b, b + 1]);
        }
    }
    let _ = physics::track(
        app,
        body,
        BodyKind::Fixed,
        vec![(Shape::TriMesh { verts, idx }, Isometry::IDENTITY)],
    );
    let _ = fixed_box(
        app,
        Vec3::new(100.0, 0.5, 700.0),
        Vec3::new(0.0, -0.8, -650.0),
        Quat::IDENTITY,
        surface,
    );
}

/// Triangle wave in [−1, 1] with period `period` ticks, exact in integers.
fn triangle(t: u32, period: u32) -> f32 {
    let q = period / 4;
    let ph = t % period;
    let v = if ph < q {
        ph as i32
    } else if ph < 3 * q {
        2 * q as i32 - ph as i32
    } else {
        ph as i32 - 4 * q as i32
    };
    v as f32 / q as f32
}

/// A pickup test. See the module docs.
pub struct PickupTest(pub PickupTestKind);

impl PickupTest {
    /// The tyre fitted for this test, if it is not the stock one.
    fn tire(&self) -> Option<&'static str> {
        match self.0 {
            PickupTestKind::Skidpad | PickupTestKind::Braking | PickupTestKind::MudHillStreet => {
                Some("tire.street")
            }
            PickupTestKind::MudHillMud => Some("tire.mud"),
            _ => None,
        }
    }

    fn spawn(
        &self,
        app: &mut App,
        lib: Option<fate_sim::vehicle::PartLibrary>,
        def: Option<VehicleDef>,
    ) {
        let lib = lib.unwrap_or_else(|| content::library().expect("embedded part data"));
        let mut def = def.unwrap_or_else(|| content::vehicle(PICKUP).expect("embedded vehicle"));
        if let Some(t) = self.tire() {
            for m in def
                .mounts
                .iter_mut()
                .filter(|m| m.part.starts_with("tire."))
            {
                m.part = t.into();
            }
        }
        let at = match self.0 {
            PickupTestKind::Jump => Isometry::from_pos(Vec3::new(0.0, 2.0, 0.0)),
            PickupTestKind::Drop30 => Isometry::from_pos(Vec3::new(0.0, 30.0, 0.0)),
            // On the 20° slope: its top surface passes through the origin.
            PickupTestKind::Parked => Isometry {
                pos: TILT_20 * Vec3::new(0.0, 0.02, 0.0),
                rot: TILT_20,
            },
            _ => Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)),
        };
        let e = vehicle::spawn_vehicle(app, &def, &lib, at).expect("assemble");
        app.world.entity_mut(e).insert(DriverInput(0));
    }
    /// Builds the scenario with `lib` instead of the embedded parts, so
    /// tests can sweep tuning (FATE-106). `None` uses the embedded parts.
    pub fn build_with_library(
        &mut self,
        app: &mut App,
        seed: u64,
        lib: Option<fate_sim::vehicle::PartLibrary>,
    ) {
        self.build_with(app, seed, lib, None);
    }

    /// Builds the scenario with `lib` and the vehicle `def` instead of the
    /// embedded ones, so tests can sweep vehicle tuning (FATE-107).
    pub fn build_with(
        &mut self,
        app: &mut App,
        _seed: u64,
        lib: Option<fate_sim::vehicle::PartLibrary>,
        def: Option<VehicleDef>,
    ) {
        physics::install(app);
        vehicle::install(app);
        let flat = Vec3::new(100.0, 0.5, 700.0);
        match self.0 {
            PickupTestKind::Parked => {
                // A 20° asphalt slope whose top surface passes through the origin.
                let _ = fixed_box(
                    app,
                    Vec3::new(20.0, 0.5, 40.0),
                    TILT_20 * Vec3::new(0.0, -0.5, 0.0),
                    TILT_20,
                    Surface::Asphalt,
                );
            }
            PickupTestKind::MudHillMud | PickupTestKind::MudHillStreet => {
                let _ = fixed_box(
                    app,
                    flat,
                    Vec3::new(0.0, -0.5, -650.0),
                    Quat::IDENTITY,
                    Surface::Mud,
                );
                // A 25° mud hill starting 10 m ahead, 50 m long, 21 m high.
                let _ = fixed_box(
                    app,
                    Vec3::new(8.0, 0.5, 25.0),
                    Vec3::new(0.0, 10.112, -32.869),
                    TILT_25,
                    Surface::Mud,
                );
            }
            PickupTestKind::Accel => {
                // 3 km of road for the top-speed run.
                let _ = fixed_box(
                    app,
                    Vec3::new(100.0, 0.5, 1600.0),
                    Vec3::new(0.0, -0.5, -1550.0),
                    Quat::IDENTITY,
                    Surface::Asphalt,
                );
            }
            PickupTestKind::Bumps30 | PickupTestKind::Bumps60 | PickupTestKind::Bumps90 => {
                bump_course(app);
            }
            PickupTestKind::Skidpad => {
                // A 400 m square pad: at the limit the circle widens, and it
                // must not run off the edge (FATE-113).
                let _ = fixed_box(
                    app,
                    Vec3::new(200.0, 0.5, 200.0),
                    Vec3::new(0.0, -0.5, 0.0),
                    Quat::IDENTITY,
                    Surface::Asphalt,
                );
            }
            PickupTestKind::Drop30 => {
                let _ = fixed_box(
                    app,
                    Vec3::new(30.0, 0.5, 30.0),
                    Vec3::new(0.0, -0.5, 0.0),
                    Quat::IDENTITY,
                    Surface::Rock,
                );
            }
            _ => {
                let _ = fixed_box(
                    app,
                    flat,
                    Vec3::new(0.0, -0.5, -650.0),
                    Quat::IDENTITY,
                    Surface::Asphalt,
                );
            }
        }
        if self.0 == PickupTestKind::Crash {
            let _ = fixed_box(
                app,
                Vec3::new(30.0, 1.5, 0.5),
                Vec3::new(0.0, 1.5, -WALL_AT - 0.5 - 2.4),
                Quat::IDENTITY,
                Surface::Asphalt,
            );
        }
        // The damage model (FATE-31) runs where it is under test.
        if matches!(self.0, PickupTestKind::Crash | PickupTestKind::Drop30) {
            crate::damage::install(app);
        }
        self.spawn(app, lib, def);
        app.world.insert_resource(SpeedGovernor(self.0));
        app.fixed.add_systems(
            govern
                .after(vehicle::read_driver_input)
                .before(vehicle::apply_vehicle_controls)
                .in_set(fate_core::FixedUpdate),
        );
        app.world.init_resource::<PickupProbe>();
        app.fixed
            .add_systems(record.after(PhysicsStep).in_set(fate_core::FixedUpdate));
    }
}

impl Scenario for PickupTest {
    fn id(&self) -> &'static str {
        match self.0 {
            PickupTestKind::Straight => "test.pickup.straight",
            PickupTestKind::Slalom => "test.pickup.slalom",
            PickupTestKind::Jump => "test.pickup.jump",
            PickupTestKind::Drop30 => "test.pickup.drop30",
            PickupTestKind::Crash => "test.pickup.crash",
            PickupTestKind::Skidpad => "test.tire.skidpad",
            PickupTestKind::Braking => "test.tire.braking",
            PickupTestKind::MudHillMud => "test.tire.mud_hill_mud",
            PickupTestKind::MudHillStreet => "test.tire.mud_hill_street",
            PickupTestKind::Parked => "test.tire.parked",
            PickupTestKind::Accel => "test.pickup.accel",
            PickupTestKind::TurnCircle => "test.pickup.turn_circle",
            PickupTestKind::Bumps30 => "test.pickup.bumps_30",
            PickupTestKind::Bumps60 => "test.pickup.bumps_60",
            PickupTestKind::Bumps90 => "test.pickup.bumps_90",
        }
    }
    fn view(&self) -> super::SceneView {
        let id = self.id();
        if id.starts_with("test.pickup.bumps") {
            // Low and from the right (the kerb side), to see the wheels move.
            super::SceneView::chase_at(3.0, 1.0, 7.0)
        } else if id == "test.pickup.turn_circle" {
            // In front and above, to see both front wheels at full lock.
            super::SceneView::chase_at(-6.0, 4.0, 2.5)
        } else if id.starts_with("test.pickup") {
            super::SceneView::chase()
        } else {
            super::SceneView::default()
        }
    }
    fn description(&self) -> &'static str {
        match self.0 {
            PickupTestKind::Straight => "art pickup: full throttle, wheel straight, 40 s (06b §2)",
            PickupTestKind::Slalom => {
                "art pickup: slalom at about 50 km/h, a gate every 30 m (06b §2)"
            }
            PickupTestKind::Jump => "art pickup: dropped from 2 m, settles (06b §2)",
            PickupTestKind::Drop30 => "art pickup: dropped 30 m onto rock, wrecked (06b §10)",
            PickupTestKind::Crash => {
                "art pickup: into a wall at 80 km/h, panels break off (06b §2)"
            }
            PickupTestKind::Skidpad => {
                "street tyres: steady circle, speed rising, lateral g (06b §4)"
            }
            PickupTestKind::Braking => {
                "street tyres: full brake from above 100 km/h on asphalt (06b §4)"
            }
            PickupTestKind::MudHillMud => "mud tyres up a 25° mud slope (06b §4)",
            PickupTestKind::MudHillStreet => "street tyres up a 25° mud slope (06b §4)",
            PickupTestKind::Parked => "brakes on, parked on a 20° asphalt slope for 62 s (06b §4)",
            PickupTestKind::Accel => {
                "stock drivetrain: full throttle, 0-100 km/h and top speed (06b §3)"
            }
            PickupTestKind::TurnCircle => {
                "full lock left at 2.5 m/s: Ackermann and slip (FATE-107)"
            }
            PickupTestKind::Bumps30 => {
                "bump course at 30 km/h: hump, kerb, washboard, potholes (FATE-107)"
            }
            PickupTestKind::Bumps60 => {
                "bump course at 60 km/h: hump, kerb, washboard, potholes (FATE-107)"
            }
            PickupTestKind::Bumps90 => {
                "bump course at 90 km/h: hump, kerb, washboard, potholes (FATE-107)"
            }
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.0 {
            PickupTestKind::Straight => 2400,
            PickupTestKind::Slalom => 1800,
            PickupTestKind::Jump => 300,
            PickupTestKind::Drop30 => 300,
            PickupTestKind::Crash => 1200,
            PickupTestKind::Skidpad => 3600,
            PickupTestKind::Braking => 1200,
            PickupTestKind::MudHillMud | PickupTestKind::MudHillStreet => 1500,
            PickupTestKind::Parked => 3720,
            PickupTestKind::Accel => 4200,
            PickupTestKind::TurnCircle => 1500,
            // Long enough to pass the course end at the target speed.
            PickupTestKind::Bumps30 => 5400,
            PickupTestKind::Bumps60 => 3000,
            PickupTestKind::Bumps90 => 2400,
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        self.build_with_library(app, seed, None);
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        let f = match self.0 {
            // Full lock left after 1 s; the governor holds 2.5 m/s.
            PickupTestKind::TurnCircle => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                steer: if t >= 60 { InputFrame::axis(-1.0) } else { 0 },
                ..Default::default()
            },
            // Full throttle; the governor holds the speed and keeps the lane.
            PickupTestKind::Bumps30 | PickupTestKind::Bumps60 | PickupTestKind::Bumps90 => {
                InputFrame {
                    throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                    ..Default::default()
                }
            }
            PickupTestKind::Straight | PickupTestKind::Accel => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                ..Default::default()
            },
            // A 25° mud climb is a low-range job: centre diff locked, ×2.6 gearing.
            PickupTestKind::MudHillMud | PickupTestKind::MudHillStreet => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                buttons: vehicle::BUTTON_LOW_RANGE,
                ..Default::default()
            },
            PickupTestKind::Slalom => InputFrame {
                // Full throttle; the governor holds 15 m/s (54 km/h).
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                // Gates every 30 m at 15 m/s: one left-right cycle per 4 s, after
                // 6 s. Cosine phase (start at a peak) keeps the mean heading zero.
                steer: if t >= 360 {
                    InputFrame::axis(0.3 * triangle(t - 360 + 60, 240))
                } else {
                    0
                },
                ..Default::default()
            },
            // Full throttle; the governor holds just over 80 km/h to the wall.
            PickupTestKind::Crash => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                ..Default::default()
            },
            // Half the lock to the right (a circle of about 16 m at the limit);
            // the governor's target rises from 6 to 30 m/s over 60 s.
            PickupTestKind::Skidpad => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                steer: InputFrame::axis(STEER),
                ..Default::default()
            },
            PickupTestKind::Braking => {
                if t < BRAKE_TICK {
                    InputFrame {
                        throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                        ..Default::default()
                    }
                } else {
                    InputFrame {
                        brake: 255,
                        ..Default::default()
                    }
                }
            }
            PickupTestKind::Jump | PickupTestKind::Drop30 => InputFrame::default(),
            PickupTestKind::Parked => InputFrame {
                brake: 255,
                ..Default::default()
            },
        };
        vec![f]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(PickupTest(PickupTestKind::Straight)),
        || Box::new(PickupTest(PickupTestKind::Slalom)),
        || Box::new(PickupTest(PickupTestKind::Jump)),
        || Box::new(PickupTest(PickupTestKind::Crash)),
        || Box::new(PickupTest(PickupTestKind::Drop30)),
        || Box::new(PickupTest(PickupTestKind::Skidpad)),
        || Box::new(PickupTest(PickupTestKind::Braking)),
        || Box::new(PickupTest(PickupTestKind::MudHillMud)),
        || Box::new(PickupTest(PickupTestKind::MudHillStreet)),
        || Box::new(PickupTest(PickupTestKind::Parked)),
        || Box::new(PickupTest(PickupTestKind::Accel)),
        || Box::new(PickupTest(PickupTestKind::TurnCircle)),
        || Box::new(PickupTest(PickupTestKind::Bumps30)),
        || Box::new(PickupTest(PickupTestKind::Bumps60)),
        || Box::new(PickupTest(PickupTestKind::Bumps90)),
    ]
}
