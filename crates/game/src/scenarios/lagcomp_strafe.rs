//! `test.lagcomp.strafe` (FATE-59): a pickup with a Heavy light machine gun
//! (player 0) and a target pickup (player 1) that drives across its line of
//! fire 25 m ahead, so a shot judged against where the target is now,
//! rather than where the shooter saw it, misses. The lag-compensation test
//! drives player 0's aim and fire; by default both just hold still.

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

/// How far ahead of the shooter the target crosses, m.
pub const CROSSING_AT: f32 = 25.0;
/// Where the target starts, m along X (it drives towards +X).
pub const TARGET_START_X: f32 = -18.0;

/// See the module docs.
#[derive(Default)]
pub struct TestLagcompStrafe;

impl Scenario for TestLagcompStrafe {
    fn id(&self) -> &'static str {
        "test.lagcomp.strafe"
    }
    fn description(&self) -> &'static str {
        "an MG pickup and a pickup driving across its line of fire 25 m out, for lag-compensated hits (FATE-59)"
    }
    fn default_ticks(&self) -> u32 {
        600
    }
    fn players(&self) -> u8 {
        2
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        damage::install(app);
        weapons::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(120.0, 0.5, 40.0),
            Vec3::new(0.0, -0.5, -12.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let lib = garage::library();
        let shooter = vehicle::spawn_vehicle(
            app,
            &armed_pickup(),
            lib,
            Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)),
        )
        .expect("assemble the armed pickup");
        app.world
            .entity_mut(shooter)
            .insert((DriverInput(0), WeaponControl::default(), Team(0)));
        // Facing +X: a quarter turn about −Y (exact constants, no libm).
        let target = vehicle::spawn_vehicle(
            app,
            &content::vehicle(PICKUP).expect("embedded vehicle"),
            lib,
            Isometry {
                pos: Vec3::new(TARGET_START_X, 0.02, -CROSSING_AT),
                rot: Quat::from_xyzw(0.0, -std::f32::consts::FRAC_1_SQRT_2, 0.0, std::f32::consts::FRAC_1_SQRT_2),
            },
        )
        .expect("assemble the target");
        app.world.entity_mut(target).insert((DriverInput(1), Team(1)));
        app.world.init_resource::<CurrentInputs>();
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        let hold = InputFrame {
            brake: 255,
            buttons: vehicle::BUTTON_HANDBRAKE,
            ..Default::default()
        };
        vec![hold, hold]
    }
}

/// This module's scenarios, for the registry.
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![|| Box::new(TestLagcompStrafe)]
}
