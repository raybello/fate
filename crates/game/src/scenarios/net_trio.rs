//! `test.net.trio` (FATE-57): three pickups for a three-player networked
//! match, two with a Heavy light MG, side by side on open asphalt. The
//! smallest scene a native and a web client can share a match in.

use fate_core::{App, CurrentInputs, InputFrame, Quat, Tick, Vec3};
use fate_sim::Isometry;
use fate_sim::vehicle::Surface;

use super::pickup_tests::fixed_box;
use super::weapons::armed_pickup;
use super::{PICKUP, Scenario};
use crate::content;
use crate::damage;
use crate::garage;
use crate::physics;
use crate::vehicle::{self, DriverInput};
use crate::weapons::{self, Team, WeaponControl};

/// See the module docs.
#[derive(Default)]
pub struct TestNetTrio;

impl Scenario for TestNetTrio {
    fn id(&self) -> &'static str {
        "test.net.trio"
    }
    fn description(&self) -> &'static str {
        "three pickups, two armed, for a three-player networked match (FATE-57)"
    }
    fn default_ticks(&self) -> u32 {
        600
    }
    fn players(&self) -> u8 {
        3
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        damage::install(app);
        weapons::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(150.0, 0.5, 150.0),
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let lib = garage::library();
        for slot in 0..3usize {
            let def = if slot < 2 {
                armed_pickup()
            } else {
                content::vehicle(PICKUP).expect("embedded vehicle")
            };
            let e = vehicle::spawn_vehicle(
                app,
                &def,
                lib,
                Isometry::from_pos(Vec3::new(slot as f32 * 8.0 - 8.0, 0.02, 0.0)),
            )
            .expect("assemble a pickup");
            app.world.entity_mut(e).insert((DriverInput(slot), Team(slot as u8)));
            if slot < 2 {
                app.world.entity_mut(e).insert(WeaponControl::default());
            }
        }
        app.world.init_resource::<CurrentInputs>();
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        let hold = InputFrame {
            brake: 255,
            buttons: vehicle::BUTTON_HANDBRAKE,
            ..Default::default()
        };
        vec![hold; 3]
    }
}

/// This module's scenarios, for the registry.
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![|| Box::new(TestNetTrio)]
}
