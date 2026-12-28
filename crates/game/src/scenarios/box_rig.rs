//! The cab truck carrying the box body (FATE-109): the rig tests' crash and
//! stop with a fixed, breakable coupling (`test.boxrig.crash`,
//! `test.boxrig.brake`). The inputs and timing are the rig tests'.

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::pickup_tests::fixed_box;
use super::rig_tests::record;
use super::{
    RIG_BRAKE_AT, RIG_SPEED, RIG_STOP_SPEED, RIG_WALL_AT, RigProbe, RigTest, RigTestKind, Scenario,
};
use crate::content;
use crate::physics::{self, Physics, PhysicsStep};
use crate::tow;
use crate::vehicle::{self, DriverInput, Vehicles};

/// The running test, for the governor.
#[derive(Resource, Copy, Clone, Debug)]
struct BoxKind(RigTestKind);

fn govern(
    tick: Res<Tick>,
    kind: Res<BoxKind>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    mut q: Query<&mut vehicle::VehicleController>,
) {
    let Some(e) = v.0.first() else { return };
    let speed = p.world.body_state(e.assembly.root).lin_vel.length();
    let crash = kind.0 == RigTestKind::Crash;
    if let Ok(mut c) = q.get_mut(e.entity)
        && (crash || tick.0 < RIG_BRAKE_AT)
    {
        let target = if crash { RIG_SPEED } else { RIG_STOP_SPEED };
        c.throttle = c
            .throttle
            .min(((target + 0.3 - speed) * 0.5).clamp(0.0, 1.0));
    }
}

/// See the module docs: `Crash` or `Brake`.
pub struct BoxRigTest(pub RigTestKind);

impl Scenario for BoxRigTest {
    fn id(&self) -> &'static str {
        match self.0 {
            RigTestKind::Crash => "test.boxrig.crash",
            _ => "test.boxrig.brake",
        }
    }
    fn description(&self) -> &'static str {
        match self.0 {
            RigTestKind::Crash => {
                "the cab truck carrying the box body into a wall at 70 km/h: the body breaks off (FATE-109)"
            }
            _ => "the cab truck carrying the box body: a stop from 60 km/h in a curve (FATE-109)",
        }
    }
    fn default_ticks(&self) -> u32 {
        RigTest(self.0).default_ticks()
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(60.0, 0.5, 600.0),
            Vec3::new(0.0, -0.5, -500.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        if self.0 == RigTestKind::Crash {
            let _ = fixed_box(
                app,
                Vec3::new(30.0, 2.0, 0.5),
                Vec3::new(0.0, 2.0, -RIG_WALL_AT - 0.5 - 4.0),
                Quat::IDENTITY,
                Surface::Asphalt,
            );
        }
        let lib = content::library().expect("embedded part data");
        let truck = content::vehicle("vehicle.cab_truck").expect("cab truck");
        let body = content::vehicle("vehicle.box_body").expect("box body");
        let (t, _) = tow::spawn_rig(
            &mut app.world,
            &truck,
            &body,
            &lib,
            Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
        )
        .expect("assemble the rig");
        app.world.entity_mut(t).insert(DriverInput(0));
        app.world.init_resource::<RigProbe>();
        app.world.insert_resource(BoxKind(self.0));
        app.fixed.add_systems(
            govern
                .after(vehicle::read_driver_input)
                .before(vehicle::apply_vehicle_controls)
                .in_set(fate_core::FixedUpdate),
        );
        app.fixed
            .add_systems(record.after(PhysicsStep).in_set(fate_core::FixedUpdate));
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        RigTest(self.0).inputs(tick)
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(BoxRigTest(RigTestKind::Crash)),
        || Box::new(BoxRigTest(RigTestKind::Brake)),
    ]
}
