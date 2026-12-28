//! `test.props` (FATE-109): every physics prop on flat asphalt. The bus
//! chassis on its free wheels, the locomotive on its bogies, the wreck
//! shell's and the derailed bogies' chunks, and the cab truck carrying the
//! box body. They settle; the tests push and hit them.

use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::Isometry;
use fate_sim::vehicle::Surface;

use super::Scenario;
use super::pickup_tests::fixed_box;
use crate::content;
use crate::physics;
use crate::vehicle;

/// Where each prop stands, m (x, z).
pub const PROP_AT: [(&str, f32, f32); 5] = [
    ("vehicle.bus_chassis", -20.0, 0.0),
    ("vehicle.locomotive", 0.0, 0.0),
    ("prop.wreck_shell", 20.0, -20.0),
    ("prop.loco_bogies", 40.0, 0.0),
    ("rig.cab_truck+box_body", 20.0, 20.0),
];

/// See the module docs.
#[derive(Default)]
pub struct PropsShow;

impl Scenario for PropsShow {
    fn id(&self) -> &'static str {
        "test.props"
    }
    fn view(&self) -> super::SceneView {
        // Every prop in view (FATE-109).
        super::SceneView {
            orbit: Some(super::OrbitView {
                target: Vec3::new(10.0, 0.0, 0.0),
                yaw: 0.5,
                pitch: 0.45,
                distance: 56.0,
            }),
            ..super::SceneView::default()
        }
    }
    fn description(&self) -> &'static str {
        "every physics prop settles on asphalt: bus chassis, locomotive, wreck and bogie chunks, box body on the cab truck (FATE-109)"
    }
    fn default_ticks(&self) -> u32 {
        600
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        physics::install(app);
        vehicle::install(app);
        crate::props::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(200.0, 0.5, 200.0),
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let lib = content::library().expect("embedded part data");
        for (id, x, z) in PROP_AT {
            let at = Isometry::from_pos(Vec3::new(x, 0.05, z));
            if let Some(p) = id.strip_prefix("prop.") {
                let def = content::prop(&format!("prop.{p}")).expect("prop");
                crate::props::spawn_prop(&mut app.world, &def, &lib, at, seed).expect("spawn");
            } else if id.starts_with("rig.") {
                let truck = content::vehicle("vehicle.cab_truck").expect("cab truck");
                let body = content::vehicle("vehicle.box_body").expect("box body");
                crate::tow::spawn_rig(&mut app.world, &truck, &body, &lib, at).expect("rig");
            } else {
                let def = content::vehicle(id).expect("vehicle");
                vehicle::spawn_vehicle(app, &def, &lib, at).expect("assemble");
            }
        }
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame::default()]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(PropsShow),
    ]
}
