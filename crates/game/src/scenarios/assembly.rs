//! Scenarios for vehicles assembled from part data (FATE-22):
//!
//! - `test.assembly`: the primitive pickup (`vehicle.pickup_4x4`) dropped
//!   from 1 m onto flat ground, no inputs. [`AssemblyProbe`] records the
//!   largest joint error after it settles.
//! - `smoke.pickup_art`: the art pickup (`vehicle.pickup_4x4_art`, FATE-95)
//!   driving straight on flat ground through the vehicle controller and the
//!   tyre model (FATE-25), on the temporary drive until FATE-24.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Tick, Vec3};
use fate_sim::{
    BodyDesc, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape, groups,
};

use super::Scenario;
use crate::content;
use crate::physics::{self, Physics};
use crate::vehicle::{self, Vehicles};

/// Ticks after which `test.assembly` counts as settled (4 s).
pub const SETTLE_TICK: u32 = 240;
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

fn spawn(app: &mut App, id: &str, lift: f32) -> bevy_ecs::entity::Entity {
    let lib = content::library().expect("embedded part data");
    let def = content::vehicle(id).expect("embedded vehicle");
    vehicle::spawn_vehicle(
        app,
        &def,
        &lib,
        Isometry::from_pos(Vec3::new(0.0, lift, 0.0)),
    )
    .expect("assemble")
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
        let _ = spawn(app, "vehicle.pickup_4x4", 1.0);
        app.world.init_resource::<AssemblyProbe>();
        app.fixed
            .add_systems(probe.in_set(crate::physics::PostStep::Observe).in_set(FixedUpdate));
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame::default()]
    }
}

/// See the module docs.
#[derive(Default)]
pub struct SmokePickupArt;

impl Scenario for SmokePickupArt {
    fn id(&self) -> &'static str {
        "smoke.pickup_art"
    }
    fn view(&self) -> super::SceneView {
        super::SceneView::chase()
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
        let e = spawn(app, "vehicle.pickup_4x4_art", 0.05);
        app.world.entity_mut(e).insert(vehicle::DriverInput(0));
        app.world.init_resource::<CurrentInputs>();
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

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(TestAssembly),
        || Box::new(SmokePickupArt),
    ]
}
