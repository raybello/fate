//! `test.self_right`: a pickup gets back on its wheels ([`crate::self_right`]).
//!
//! | Tick | Step |
//! | --- | --- |
//! | 0 | the pickup lies on its roof |
//! | 90 to 210 | the driver holds the button for 2 s: it stands |
//! | 270 | it is laid on its left side |
//! | 330 to 930 | the button is held: nothing, until the 10 s cooldown is over and 2 s more have passed |
//! | 960 | it drives off |

use bevy_ecs::prelude::*;
use fate_core::{App, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::Isometry;
use fate_sim::vehicle::Surface;

use super::Scenario;
use super::pickup_tests::fixed_box;
use crate::physics::{self, Physics, PreStep};
use crate::self_right::{self, BUTTON_SELF_RIGHT};
use crate::vehicle::{self, DriverInput, Vehicles};
use crate::{damage, garage};

/// The vehicle file.
pub const SELF_RIGHT_VEHICLE: &str = "vehicle.pickup_4x4_art";
/// It is laid on its side at this tick.
pub const SELF_RIGHT_SIDE_TICK: u32 = 270;
/// Upside down: half a turn about Z, exactly.
pub const ON_ROOF: Quat = Quat::from_xyzw(0.0, 0.0, 1.0, 0.0);
/// On its left side: a quarter turn about Z.
pub const ON_SIDE: Quat = Quat::from_xyzw(
    0.0,
    0.0,
    std::f32::consts::FRAC_1_SQRT_2,
    std::f32::consts::FRAC_1_SQRT_2,
);

/// Lays vehicle `v` at `at`, at rest.
pub fn lay(world: &mut World, v: usize, at: Isometry) {
    world.resource_scope(|world, mut vs: Mut<Vehicles>| {
        self_right::place(&mut world.resource_mut::<Physics>(), &mut vs.0[v], &at);
    });
}

fn script(world: &mut World) {
    if world.resource::<Tick>().0 == SELF_RIGHT_SIDE_TICK {
        lay(world, 0, Isometry { pos: Vec3::new(0.0, 1.2, 0.0), rot: ON_SIDE });
    }
}

/// A flat yard with the pickup in it, driven from input 0.
pub fn self_right_yard(app: &mut App) {
    physics::install(app);
    vehicle::install(app);
    damage::install(app);
    let _ = fixed_box(
        app,
        Vec3::new(60.0, 0.5, 60.0),
        Vec3::new(0.0, -0.5, 0.0),
        Quat::IDENTITY,
        Surface::Asphalt,
    );
    let def = crate::content::vehicle(SELF_RIGHT_VEHICLE).expect("embedded vehicle");
    let at = Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0));
    let e = vehicle::spawn_vehicle(app, &def, garage::library(), at).expect("assemble");
    app.world.entity_mut(e).insert(DriverInput(0));
}

/// See the module docs.
pub struct TestSelfRight;

impl Scenario for TestSelfRight {
    fn id(&self) -> &'static str {
        "test.self_right"
    }
    fn description(&self) -> &'static str {
        "a pickup on its roof, then on its side, gets back on its wheels: hold 2 s, 10 s cooldown"
    }
    fn default_ticks(&self) -> u32 {
        1140
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        self_right_yard(app);
        lay(&mut app.world, 0, Isometry { pos: Vec3::new(0.0, 2.1, 0.0), rot: ON_ROOF });
        app.fixed
            .add_systems(script.in_set(PreStep::Script).in_set(FixedUpdate));
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        vec![InputFrame {
            buttons: if (90..215).contains(&t) || (330..935).contains(&t) {
                BUTTON_SELF_RIGHT
            } else {
                0
            },
            throttle: InputFrame::axis(if t >= 960 { 0.4 } else { 0.0 }),
            ..Default::default()
        }]
    }
    fn view(&self) -> super::SceneView {
        super::SceneView::chase()
    }
}

/// This module's scenarios, for the registry.
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![|| Box::new(TestSelfRight)]
}
