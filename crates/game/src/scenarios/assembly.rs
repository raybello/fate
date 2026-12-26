//! Scenarios for vehicles assembled from part data (FATE-22):
//!
//! - `test.assembly`: the primitive pickup (`vehicle.pickup_4x4`) dropped
//!   from 1 m onto flat ground, no inputs. [`AssemblyProbe`] records the
//!   largest joint error after it settles.
//! - `smoke.pickup_art`: the art pickup (`vehicle.pickup_4x4_art`, FATE-95)
//!   driving straight on flat ground with a temporary wheel-motor drive,
//!   until FATE-23 to FATE-25 add the real controller, drivetrain and tyres.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Tick, Vec3};
use fate_sim::{
    BodyDesc, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape, groups,
};

use super::Scenario;
use crate::content;
use crate::physics::{self, Physics, PhysicsStep};
use crate::vehicle::{self, Vehicles};

/// Ticks after which `test.assembly` counts as settled (4 s).
pub const SETTLE_TICK: u32 = 240;
/// Wheel surface speed at full throttle in `smoke.pickup_art`, m/s.
const MAX_SPEED: f32 = 16.0;
/// Drive torque per wheel, N·m.
const DRIVE_TORQUE: f32 = 450.0;
/// Brake torque per wheel, N·m.
const BRAKE_TORQUE: f32 = 1500.0;
/// Steering: full lock (rad), proportional gain (1/s) and torque limit (N·m).
const STEER_MAX: f32 = 0.5;
const STEER_GAIN: f32 = 12.0;
const STEER_TORQUE: f32 = 3000.0;

fn flat_ground(app: &mut App) {
    let shape = Shape::Cuboid(Vec3::new(600.0, 0.5, 600.0));
    let body = {
        let mut p = app.world.resource_mut::<Physics>();
        let g = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: Vec3::new(0.0, -0.5, -400.0),
            ..Default::default()
        });
        let mut c = ColliderDesc::new(shape.clone());
        c.friction = 1.0;
        c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
        p.world.add_collider(g, &c);
        g
    };
    let _ = physics::track(
        app,
        body,
        BodyKind::Fixed,
        vec![(shape, Isometry::IDENTITY)],
    );
}

fn spawn(app: &mut App, id: &str, lift: f32) {
    let lib = content::library().expect("embedded part data");
    let def = content::vehicle(id).expect("embedded vehicle");
    vehicle::spawn_vehicle(
        app,
        &def,
        &lib,
        Isometry::from_pos(Vec3::new(0.0, lift, 0.0)),
    )
    .expect("assemble");
}

/// Largest rigid-joint error seen in `test.assembly` once settled, and in total.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct AssemblyProbe {
    /// Largest joint error at or after [`SETTLE_TICK`], m.
    pub settled_max_m: f32,
    /// Largest joint error over the whole run (the landing), m.
    pub peak_m: f32,
    /// Ticks sampled.
    pub ticks: u32,
}

fn probe(tick: Res<Tick>, p: Res<Physics>, v: Res<Vehicles>, mut probe: ResMut<AssemblyProbe>) {
    let Some(entry) = v.0.first() else { return };
    let e = entry.assembly.joint_error(&p.world);
    probe.peak_m = probe.peak_m.max(e);
    if tick.0 >= SETTLE_TICK {
        probe.settled_max_m = probe.settled_max_m.max(e);
    }
    probe.ticks += 1;
}

/// See the module docs.
#[derive(Default)]
pub struct TestAssembly;

impl Scenario for TestAssembly {
    fn id(&self) -> &'static str {
        "test.assembly"
    }
    fn description(&self) -> &'static str {
        "primitive 25-body pickup assembled from data/parts and dropped from 1 m"
    }
    fn default_ticks(&self) -> u32 {
        360
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        flat_ground(app);
        spawn(app, "vehicle.pickup_4x4", 1.0);
        app.world.init_resource::<AssemblyProbe>();
        app.fixed
            .add_systems(probe.after(PhysicsStep).in_set(FixedUpdate));
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame::default()]
    }
}

/// Temporary drive: wheel motors from throttle and brake, steering held at
/// `steer × STEER_MAX` by a proportional velocity motor on the front hubs.
fn temp_drive(inputs: Res<CurrentInputs>, v: Res<Vehicles>, mut p: ResMut<Physics>) {
    let Some(entry) = v.0.first() else { return };
    let a = &entry.assembly;
    let i = inputs.0.first().copied().unwrap_or_default();
    let (throttle, brake, steer) = (i.throttle_f32(), i.brake_f32(), i.steer_f32());
    for w in &a.wheels {
        if brake > 0.0 {
            p.world.set_motor(w.joint, 0.0, BRAKE_TORQUE * brake);
        } else {
            // Forward is -Z, so rolling forward spins negative about +X.
            p.world
                .set_motor(w.joint, -throttle * MAX_SPEED / w.radius, DRIVE_TORQUE);
        }
    }
    for suffix in ["fl", "fr"] {
        let Some(hub) = a.find("hub.knuckle", suffix) else {
            continue;
        };
        let part = &a.parts[hub];
        let (Some(joint), Some(arm)) = (part.joint, part.parent) else {
            continue;
        };
        if !p.world.joint_exists(joint) {
            continue;
        }
        let ra = p.world.body_state(a.parts[arm].body).rot;
        let rh = p.world.body_state(part.body).rot;
        let rel = ra.inverse() * rh;
        // Small-angle steering angle about Y, without transcendental functions.
        let angle = 2.0 * rel.y * rel.w.signum();
        // Steering right (positive input) turns the wheels clockwise from above: negative about +Y.
        let target = -steer * STEER_MAX;
        p.world
            .set_motor(joint, STEER_GAIN * (target - angle), STEER_TORQUE);
    }
}

/// See the module docs.
#[derive(Default)]
pub struct SmokePickupArt;

impl Scenario for SmokePickupArt {
    fn id(&self) -> &'static str {
        "smoke.pickup_art"
    }
    fn description(&self) -> &'static str {
        "the art pickup (FATE-95 glb) assembled from parts, driving 200 m straight"
    }
    fn default_ticks(&self) -> u32 {
        1200
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        flat_ground(app);
        spawn(app, "vehicle.pickup_4x4_art", 0.05);
        app.world.init_resource::<CurrentInputs>();
        app.fixed
            .add_systems(temp_drive.in_set(FixedUpdate).before(PhysicsStep));
    }
    /// Full throttle after a 1 s settle, straight ahead.
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame {
            throttle: if tick.0 >= 60 {
                InputFrame::axis(1.0)
            } else {
                0
            },
            ..Default::default()
        }]
    }
}
