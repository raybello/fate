//! `test.garage.loaner` (FATE-98): the scrap loaner parked beside the stock
//! art pickup on flat asphalt, for comparing them. The loaner is
//! [`crate::garage::fitting::LoanerDef::loadout`] spawned through
//! [`crate::garage::spawn_loadout`]: street tyres, worn parts, no weapon and
//! the scrap finish.

use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::Isometry;
use fate_sim::vehicle::Surface;

use super::Scenario;
use super::pickup_tests::fixed_box;
use crate::content;
use crate::garage::{self, GarageRules, Selected};
use crate::physics;
use crate::vehicle;

/// Where the stock pickup (index 0) and the loaner (index 1) stand, m (x).
pub const LOANER_SHOW_X: [f32; 2] = [-2.6, 2.6];

/// See the module docs.
#[derive(Default)]
pub struct LoanerShow;

impl Scenario for LoanerShow {
    fn id(&self) -> &'static str {
        "test.garage.loaner"
    }
    fn view(&self) -> super::SceneView {
        // Both pickups from the front three-quarter (FATE-98).
        super::SceneView {
            orbit: Some(super::OrbitView {
                target: Vec3::new(0.0, 0.8, 0.0),
                yaw: 3.75,
                pitch: 0.22,
                distance: 11.0,
            }),
            ..super::SceneView::default()
        }
    }
    fn description(&self) -> &'static str {
        "the scrap loaner beside the stock art pickup, parked on asphalt (FATE-98)"
    }
    fn default_ticks(&self) -> u32 {
        240
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(60.0, 0.5, 60.0),
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let rules = GarageRules::builtin();
        let lib = garage::library();
        let stock = content::vehicle(&rules.loaner.vehicle).expect("loaner vehicle");
        let at = |x: f32| Isometry::from_pos(Vec3::new(x, 0.05, 0.0));
        vehicle::spawn_vehicle(app, &stock, lib, at(LOANER_SHOW_X[0])).expect("stock pickup");
        let loaner = rules.loaner.loadout(lib).expect("loaner");
        garage::spawn_loadout(
            &mut app.world,
            &loaner,
            Selected::Loaner,
            at(LOANER_SHOW_X[1]),
        )
        .expect("loaner");
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame::default()]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(LoanerShow),
    ]
}
