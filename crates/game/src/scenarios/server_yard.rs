//! `server.yard30` (FATE-56): the activity server's load scene. 30 armed
//! pickups, three rows of ten, drive down a flat asphalt strip in lanes with
//! a gentle weave. The two rear rows fire bursts at the row ahead, which
//! damages parts. Six more pickups are parked beside the strip at
//! different distances and move between the LOD tiers as the players pass.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::pickup_tests::fixed_box;
use super::weapons::armed_pickup;
use super::{PICKUP, Scenario, SceneView};
use crate::physics::{self, Physics, PreStep};
use crate::vehicle::{self, DriverInput, VehicleController, Vehicles};
use crate::weapons::{self, BUTTON_FIRE, Team, WeaponControl};
use crate::{content, damage, garage, lod};

/// Player slots.
pub const PLAYERS: usize = 30;
/// Vehicles abreast.
const LANES: usize = 10;
/// Lane spacing, m.
const LANE_M: f32 = 12.0;
/// Row spacing, m.
const ROW_M: f32 = 25.0;
/// Speed the governor holds, m/s.
const CRUISE_MPS: f32 = 15.0;
/// Where the parked pickups stand: (x, z), m. The players start near the
/// origin and drive toward −Z.
const PARKED: [(f32, f32); 6] = [
    (90.0, -60.0),
    (-90.0, -250.0),
    (90.0, -450.0),
    (-90.0, 300.0),
    (90.0, -800.0),
    (-90.0, 800.0),
];

/// Holds every driven vehicle to [`CRUISE_MPS`].
fn govern(
    p: Res<Physics>,
    v: Res<Vehicles>,
    mut q: Query<&mut VehicleController, With<DriverInput>>,
) {
    for e in &v.0 {
        if let Ok(mut c) = q.get_mut(e.entity) {
            let speed = p.world.body_state(e.assembly.root).lin_vel.length();
            c.throttle = c
                .throttle
                .min(((CRUISE_MPS - speed) * 0.5).clamp(0.0, 1.0));
        }
    }
}

/// See the module docs.
#[derive(Default)]
pub struct ServerYard30;

impl Scenario for ServerYard30 {
    fn id(&self) -> &'static str {
        "server.yard30"
    }
    fn description(&self) -> &'static str {
        "activity server load: 30 armed pickups drive and fire in rows, 6 more are parked across the LOD tiers (FATE-56)"
    }
    fn default_ticks(&self) -> u32 {
        1200
    }
    fn players(&self) -> u8 {
        PLAYERS as u8
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        damage::install(app);
        weapons::install(app);
        lod::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(200.0, 0.5, 1200.0),
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let lib = garage::library();
        let armed = armed_pickup();
        for i in 0..PLAYERS {
            let (row, lane) = (i / LANES, i % LANES);
            let x = (lane as f32 - (LANES as f32 - 1.0) * 0.5) * LANE_M;
            let at = Isometry::from_pos(Vec3::new(x, 0.02, row as f32 * ROW_M));
            let e = vehicle::spawn_vehicle(app, &armed, lib, at).expect("assemble");
            app.world.entity_mut(e).insert((
                DriverInput(i),
                WeaponControl::default(),
                Team((row % 2) as u8),
            ));
        }
        let parked = content::vehicle(PICKUP).expect("embedded vehicle");
        for (x, z) in PARKED {
            let at = Isometry::from_pos(Vec3::new(x, 0.02, z));
            vehicle::spawn_vehicle(app, &parked, lib, at).expect("assemble");
        }
        app.world.init_resource::<CurrentInputs>();
        app.fixed
            .add_systems(govern.in_set(PreStep::Script).in_set(FixedUpdate));
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        (0..PLAYERS as u32)
            .map(|i| {
                // One second of fire in every four, staggered by player.
                let fires = i as usize >= LANES && t >= 120 && (t + 23 * i) % 240 < 60;
                InputFrame {
                    throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                    steer: if t >= 240 {
                        let phase = ((t + 37 * i) % 360) as f32 / 360.0;
                        InputFrame::axis(0.1 * libm::sinf(phase * std::f32::consts::TAU))
                    } else {
                        0
                    },
                    buttons: if fires { BUTTON_FIRE } else { 0 },
                    // About 1.9° down, at the bed of the pickup ahead.
                    aim_pitch: -343,
                    ..Default::default()
                }
            })
            .collect()
    }
    fn view(&self) -> SceneView {
        SceneView::chase()
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(ServerYard30),
    ]
}
