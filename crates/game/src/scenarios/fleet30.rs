//! `bench.fleet30` (FATE-109): 30 mixed part-level vehicles, three of each
//! drivable pack vehicle, side by side in 12 m lanes on flat asphalt. Each has
//! its own driver: full throttle held to 15 m/s by a governor, with a gentle
//! weave so the tyres and suspension work.

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::Scenario;
use super::pickup_tests::fixed_box;
use crate::content;
use crate::physics::{self, Physics};
use crate::vehicle::{self, DriverInput, Vehicles};

/// The vehicles, three of each.
pub const FLEET30: [&str; 10] = [
    "vehicle.sedan",
    "vehicle.police_sedan",
    "vehicle.panel_van",
    "vehicle.ambulance",
    "vehicle.armoured_van",
    "vehicle.armoured_car",
    "vehicle.cab_truck",
    "vehicle.box_truck",
    "vehicle.city_bus",
    "vehicle.semi_tractor",
];

/// Lane spacing, m.
const LANE: f32 = 12.0;

fn govern(p: Res<Physics>, v: Res<Vehicles>, mut q: Query<&mut vehicle::VehicleController>) {
    for e in &v.0 {
        let speed = p.world.body_state(e.assembly.root).lin_vel.length();
        if let Ok(mut c) = q.get_mut(e.entity) {
            c.throttle = c.throttle.min(((15.0 - speed) * 0.5).clamp(0.0, 1.0));
        }
    }
}

/// See the module docs.
#[derive(Default)]
pub struct BenchFleet30;

impl Scenario for BenchFleet30 {
    fn id(&self) -> &'static str {
        "bench.fleet30"
    }
    fn description(&self) -> &'static str {
        "30 mixed part-level vehicles (3 of each pack vehicle) driving in lanes (FATE-109)"
    }
    fn default_ticks(&self) -> u32 {
        1800
    }
    fn players(&self) -> u8 {
        30
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(220.0, 0.5, 400.0),
            Vec3::new(0.0, -0.5, -350.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let lib = content::library().expect("embedded part data");
        for i in 0..30 {
            let id = FLEET30[i % FLEET30.len()];
            let def = content::vehicle(id).expect("vehicle");
            let x = (i as f32 - 14.5) * LANE;
            let e = vehicle::spawn_vehicle(
                app,
                &def,
                &lib,
                Isometry::from_pos(Vec3::new(x, 0.05, 0.0)),
            )
            .expect("assemble");
            app.world.entity_mut(e).insert(DriverInput(i));
        }
        app.fixed.add_systems(
            govern
                .after(vehicle::read_driver_input)
                .before(vehicle::apply_vehicle_controls)
                .in_set(fate_core::FixedUpdate),
        );
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        (0..30u32)
            .map(|i| InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                // A slow weave, staggered per lane.
                steer: if t >= 240 {
                    let ph = ((t + 37 * i) % 360) as f32 / 360.0;
                    InputFrame::axis(0.15 * libm::sinf(ph * std::f32::consts::TAU))
                } else {
                    0
                },
                ..Default::default()
            })
            .collect()
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(BenchFleet30),
    ]
}
