//! `fleet.<vehicle>` (FATE-109): one pack vehicle driving and turning on flat
//! asphalt, for the gallery GIFs and the golden replays. It pulls away, holds
//! 15 m/s, changes lane, slows to 4 m/s, then turns at full lock.

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::Scenario;
use super::pickup_tests::fixed_box;
use crate::content;
use crate::physics::{self, Physics};
use crate::vehicle::{self, DriverInput, Vehicles};

/// Every showcased vehicle: (scenario id, vehicle id).
pub const FLEET_SHOW: [(&str, &str); 10] = [
    ("fleet.sedan", "vehicle.sedan"),
    ("fleet.police_sedan", "vehicle.police_sedan"),
    ("fleet.panel_van", "vehicle.panel_van"),
    ("fleet.ambulance", "vehicle.ambulance"),
    ("fleet.armoured_van", "vehicle.armoured_van"),
    ("fleet.armoured_car", "vehicle.armoured_car"),
    ("fleet.cab_truck", "vehicle.cab_truck"),
    ("fleet.box_truck", "vehicle.box_truck"),
    ("fleet.city_bus", "vehicle.city_bus"),
    ("fleet.semi_tractor", "vehicle.semi_tractor"),
];

/// Target speed, m/s: 15 for the lane change, 4 from 9 s for the full-lock
/// turn (about 0.2 g; at 6 m/s, about 0.5 g, the box truck and bus roll over,
/// as real ones would).
fn target(tick: u32) -> f32 {
    if tick < 540 { 15.0 } else { 4.0 }
}

fn govern(
    tick: Res<Tick>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    mut q: Query<&mut vehicle::VehicleController>,
) {
    let Some(e) = v.0.first() else { return };
    let speed = p.world.body_state(e.assembly.root).lin_vel.length();
    let to = target(tick.0);
    if let Ok(mut c) = q.get_mut(e.entity) {
        c.throttle = c.throttle.min(((to - speed) * 0.5).clamp(0.0, 1.0));
        if speed > to + 1.0 {
            c.brake = ((speed - to - 1.0) * 0.2).clamp(0.0, 0.6);
        }
    }
}

/// See the module docs; `.0` indexes [`FLEET_SHOW`].
pub struct FleetShow(pub usize);

impl Scenario for FleetShow {
    fn id(&self) -> &'static str {
        FLEET_SHOW[self.0].0
    }
    fn description(&self) -> &'static str {
        "a pack vehicle pulls away, changes lane and turns at full lock (FATE-109)"
    }
    fn default_ticks(&self) -> u32 {
        1200
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(150.0, 0.5, 300.0),
            Vec3::new(0.0, -0.5, -200.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let lib = content::library().expect("embedded part data");
        let def = content::vehicle(FLEET_SHOW[self.0].1).expect("vehicle");
        let e = vehicle::spawn_vehicle(
            app,
            &def,
            &lib,
            Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
        )
        .expect("assemble");
        app.world.entity_mut(e).insert(DriverInput(0));
        app.fixed.add_systems(
            govern
                .after(vehicle::read_driver_input)
                .before(vehicle::apply_vehicle_controls)
                .in_set(fate_core::FixedUpdate),
        );
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        // Lane change from 6 s to 8 s; slow to 4 m/s from 9 s; full lock
        // right from 11 s.
        let steer = match t {
            360..420 => 0.35,
            420..480 => -0.35,
            660.. => 1.0,
            _ => 0.0,
        };
        vec![InputFrame {
            throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
            steer: InputFrame::axis(steer),
            ..Default::default()
        }]
    }
}

/// `fleet.semi_trailer` (FATE-109): the semi tractor towing its trailer
/// through the same drive as the other `fleet.*` scenes.
#[derive(Default)]
pub struct RigShow;

impl Scenario for RigShow {
    fn id(&self) -> &'static str {
        "fleet.semi_trailer"
    }
    fn description(&self) -> &'static str {
        "the semi tows its trailer: pulls away, changes lane and turns at full lock (FATE-109)"
    }
    fn default_ticks(&self) -> u32 {
        1200
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(150.0, 0.5, 300.0),
            Vec3::new(0.0, -0.5, -200.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let lib = content::library().expect("embedded part data");
        let semi = content::vehicle("vehicle.semi_tractor").expect("semi");
        let trailer = content::vehicle("vehicle.trailer").expect("trailer");
        let (t, _) = crate::tow::spawn_rig(
            &mut app.world,
            &semi,
            &trailer,
            &lib,
            Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
        )
        .expect("assemble the rig");
        app.world.entity_mut(t).insert(DriverInput(0));
        app.world.init_resource::<super::RigProbe>();
        app.fixed.add_systems(
            govern
                .after(vehicle::read_driver_input)
                .before(vehicle::apply_vehicle_controls)
                .in_set(fate_core::FixedUpdate),
        );
        app.fixed.add_systems(
            super::rig_tests::record
                .after(crate::physics::PhysicsStep)
                .in_set(fate_core::FixedUpdate),
        );
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        FleetShow(0).inputs(tick)
    }
}
