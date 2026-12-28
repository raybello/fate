//! `test.pumps` (FATE-52): Mission 2's pump hold on flat voxel ground, run
//! by the mission framework from a small embedded mission. Two old pump
//! stations stand ahead of the player's pickup: A 7 m ahead, facing the
//! second, B, 8 m to its right. The hold (90 s) counts only while both run,
//! and its three Hollow waves spawn on a 25 m ring around them.
//!
//! The script possesses A from the pickup (A is straight ahead), switches
//! it on, possesses B from A (B is straight ahead of A), switches it on,
//! and waits out the hold. Drones chase the pickup; the hold completes on
//! time whatever they do.

use fate_core::{App, InputFrame, Tick, Vec2, Vec3, WorldPos};
use fate_sim::Isometry;
use fate_world::source::LayeredFlatSource;
use fate_world::{Material, WorldData};

use super::{PICKUP, Scenario};
use crate::items::Inventory;
use crate::mission::{self, Anchors, MissionDef};
use crate::possess::{self, BUTTON_POSSESS, BUTTON_VERB_A};
use crate::scavenge::{self, Player};
use crate::terrain::{self, Terrain};
use crate::vehicle::{self, BUTTON_HANDBRAKE, DriverInput, Vehicles};

/// Ground height, m.
pub const PUMPS_GROUND: f32 = 4.25;

/// The embedded mission (the same format as `data/missions`).
const MISSION: &str = r#"(
    version: 1,
    id: "test_pumps",
    name: "Pump hold test",
    rules: (action_hold_s: 0.8, skip_hold_s: 0.6, flip_respawn_s: 4.0, flip_up_y: 0.3,
        stuck_respawn_s: 8.0, stuck_mps: 0.4, load_settle_s: 0.75, load_rest_mps: 0.25,
        deliver_max_mps: 1.5, area_height_m: 12.0),
    start: (vehicle: "vehicle.pickup_4x4_art", tires: "tire.street", tire_health: 1.0, area: "spawn"),
    areas: [
        (id: "spawn", anchor: Spawn, offset: (0.0, 0.0), radius_m: 6.0, facing: Road((0.0, 1.0))),
        (id: "pump_a", anchor: Spawn, offset: (0.0, 7.0), radius_m: 2.0, facing: Road((1.0, 0.0))),
        (id: "pump_b", anchor: Spawn, offset: (8.0, 7.0), radius_m: 2.0, facing: Road((0.0, 1.0))),
        (id: "pumps", anchor: Spawn, offset: (4.0, 7.0), radius_m: 12.0, facing: Road((0.0, 1.0))),
    ],
    holds: [
        (id: "pump_hold", area: "pumps", duration_s: 90.0, needs_on: ["pump_a", "pump_b"],
         spawn_radius_m: 25.0, waves: [
            (at_s: 0.0, enemies: [("hollow.skitter", 4)]),
            (at_s: 30.0, enemies: [("hollow.skitter", 3), ("hollow.wasp", 2)]),
            (at_s: 60.0, enemies: [("hollow.skitter", 4), ("hollow.wasp", 3)]),
        ]),
    ],
    beats: [
        (id: "hold", title: "Hold the pumps", trigger: Start,
         events: [
            Unlock("possession"),
            Spawn((what: PumpStation, at: "pump_a", tag: Some("pump_a"))),
            Spawn((what: PumpStation, at: "pump_b", tag: Some("pump_b"))),
         ],
         objectives: [
            (kind: Hold("pump_hold"), text: "Switch both pumps on and hold them", hint: None),
         ],
         done: []),
    ],
)"#;

/// The mission, parsed once.
pub fn pumps_mission() -> &'static MissionDef {
    static M: std::sync::OnceLock<MissionDef> = std::sync::OnceLock::new();
    M.get_or_init(|| MissionDef::parse(MISSION).expect("the embedded pump mission"))
}

/// `test.pumps`.
#[derive(Default)]
pub struct PumpsTest;

impl Scenario for PumpsTest {
    fn id(&self) -> &'static str {
        "test.pumps"
    }
    fn view(&self) -> super::SceneView {
        // The chase camera on plain ground (no collider debug tint).
        super::SceneView {
            plain_ground: true,
            ..super::SceneView::chase()
        }
    }
    fn description(&self) -> &'static str {
        "possess two pump stations, switch them on and hold them 90 s against three Hollow waves (FATE-52)"
    }
    fn default_ticks(&self) -> u32 {
        7200
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        crate::physics::install(app);
        let world = WorldData::new(
            seed,
            Box::new(LayeredFlatSource {
                height: PUMPS_GROUND,
                top: Material::Dirt,
                top_depth: 0.6,
                below: Material::Rock,
            }),
        );
        let mut tr = Terrain::new(world);
        tr.residency.config.rings = [96.0, 96.0, 96.0];
        tr.residency.config.loads_per_update = 8;
        terrain::install(app, tr);
        vehicle::install(app);
        scavenge::install(app, Inventory::default());
        crate::ai::install(app);
        crate::pump::install(app);
        let def = crate::content::vehicle(PICKUP).expect("embedded vehicle");
        let home = vehicle::spawn_vehicle(
            app,
            &def,
            crate::garage::library(),
            Isometry::from_pos(Vec3::new(0.0, PUMPS_GROUND + 0.02, 0.0)),
        )
        .expect("the pickup");
        app.world.entity_mut(home).insert(DriverInput(0));
        possess::make_possessable_vehicle(app, home);
        let frame = app.world.resource::<Vehicles>().0[0].assembly.root;
        app.world.insert_resource(Player { body: frame });
        app.world
            .resource_mut::<Terrain>()
            .focus
            .push((frame, false));
        possess::install(app, home);
        let at = |x: f32, z: f32| {
            WorldPos::new(
                fate_core::math::I64Vec3::ZERO,
                Vec3::new(x, PUMPS_GROUND, z),
            )
        };
        let anchors = Anchors {
            spawn: at(0.0, 0.0),
            gas_station: at(0.0, -40.0),
            ford: at(0.0, -80.0),
            settlement: at(0.0, -120.0),
            road: Vec2::new(0.0, -1.0),
            ground: Box::new(|_, _| PUMPS_GROUND),
        };
        mission::install(app, pumps_mission(), &anchors);
        terrain::prime(app);
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let press = |b: u32| InputFrame {
            buttons: b | BUTTON_HANDBRAKE,
            brake: 255,
            ..Default::default()
        };
        vec![match tick.0 {
            // Possess A (straight ahead), switch it on.
            60..130 => press(BUTTON_POSSESS),
            160..190 => press(BUTTON_VERB_A),
            // Possess B (straight ahead of A), switch it on.
            220..290 => press(BUTTON_POSSESS),
            320..350 => press(BUTTON_VERB_A),
            _ => press(0),
        }]
    }
}

/// This module's scenarios, for the registry.
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![|| Box::new(PumpsTest)]
}
