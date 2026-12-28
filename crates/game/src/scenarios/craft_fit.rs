//! `test.craft.fit` (FATE-35, spec 06b §15): at the workbench, craft a set
//! of all-terrain tyres from scavenged materials, fit them in place of the
//! pickup's street tyres, drive off, then repair a damaged tyre.
//!
//! | Tick | Step |
//! | --- | --- |
//! | 30 | start crafting all-terrain tyres (8 s); a second set is refused for lack of rubber |
//! | 510 | the four tyres arrive in the inventory |
//! | 520 | fit them at `ANCHOR_wheel_fl/fr/rl/rr`; the street tyres go back to the inventory |
//! | 560–799 | half throttle |
//! | 830 | damage the front-left tyre to half health and repair it |
//!
//! [`CraftProbe`] records the tyre stats before and after, the rebuild time,
//! the refused craft and the repair bill.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::pickup_tests::fixed_box;
use super::{PICKUP, Scenario};
use crate::content;
use crate::craft::{self, CraftError, CraftQueue, Station};
use crate::garage::{self, Workbench};
use crate::items::Inventory;
use crate::physics::{self, Physics};
use crate::scavenge;
use crate::stats::VehicleStats;
use crate::vehicle::{self, DriverInput, PartHealth, Vehicles};

/// The four wheel anchors.
pub const WHEELS: [&str; 4] = [
    "ANCHOR_wheel_fl",
    "ANCHOR_wheel_fr",
    "ANCHOR_wheel_rl",
    "ANCHOR_wheel_rr",
];
/// The all-terrain tyre recipe.
pub const TYRE_RECIPE: &str = "recipe.tire.all_terrain.common";

/// What the run measured.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct CraftProbe {
    /// Stats with the street tyres.
    pub before: VehicleStats,
    /// Stats after fitting the crafted tyres.
    pub after: VehicleStats,
    /// The refused second craft.
    pub refused: Option<CraftError>,
    /// Tick the crafted tyres arrived.
    pub delivered_tick: Option<u32>,
    /// Swap result: rebuild time, ms.
    pub rebuild_ms: f64,
    /// Part ids the swap put back in the inventory, with health.
    pub removed: Vec<(String, f32)>,
    /// An error from the swap, if it failed.
    pub swap_error: Option<CraftError>,
    /// Frame z at the swap and at tick 800 (it drives towards −z).
    pub z_at_swap: f32,
    /// Frame z after driving.
    pub z_after_drive: f32,
    /// Materials the repair spent.
    pub repair: Vec<(String, u32)>,
    /// Front-left tyre health after the repair (fraction).
    pub repaired_health: f32,
}

fn frame_z(world: &World) -> f32 {
    let root = world.resource::<Vehicles>().0[0].assembly.root;
    world.resource::<Physics>().world.body_state(root).pos.z
}

fn script(world: &mut World) {
    let t = world.resource::<Tick>().0;
    match t {
        30 => {
            let before = garage::stats_of(world, 0).unwrap_or_default();
            let r = craft::recipe(TYRE_RECIPE).expect("recipe");
            world.resource_scope(|world, mut inv: Mut<Inventory>| {
                let mut q = world.resource_mut::<CraftQueue>();
                craft::start_craft(&mut inv, &mut q, r, Station::Workbench, t).expect("first set");
                let refused = craft::can_craft(&inv, r, Station::Workbench).err();
                let mut p = world.resource_mut::<CraftProbe>();
                p.before = before;
                p.refused = refused;
            });
        }
        520 => {
            let ids: Vec<u64> = world.resource::<CraftQueue>().delivered.clone();
            let swaps: Vec<(&str, u64)> = WHEELS.iter().copied().zip(ids).collect();
            let z = frame_z(world);
            match garage::fit(world, 0, &swaps) {
                Ok(rep) => {
                    let after = garage::stats_of(world, 0).unwrap_or_default();
                    let mut p = world.resource_mut::<CraftProbe>();
                    p.after = after;
                    p.rebuild_ms = rep.rebuild_ms;
                    p.removed = rep
                        .removed
                        .iter()
                        .map(|i| (i.archetype.clone(), i.health))
                        .collect();
                    p.z_at_swap = z;
                }
                Err(e) => world.resource_mut::<CraftProbe>().swap_error = Some(e),
            }
        }
        800 => {
            let z = frame_z(world);
            world.resource_mut::<CraftProbe>().z_after_drive = z;
        }
        830 => {
            let fl = {
                let v = world.resource::<Vehicles>();
                let e = &v.0[0];
                e.parts[e.assembly.mounted_at(WHEELS[0]).expect("wheel")]
            };
            if let Some(mut h) = world.get_mut::<PartHealth>(fl) {
                h.current = 0.5 * h.max;
            }
            let cost = garage::repair_part(world, 0, WHEELS[0]).unwrap_or_default();
            let health = world
                .get::<PartHealth>(fl)
                .map_or(0.0, |h| h.current / h.max);
            let mut p = world.resource_mut::<CraftProbe>();
            p.repair = cost;
            p.repaired_health = health;
        }
        _ => {}
    }
    let delivered = !world.resource::<CraftQueue>().delivered.is_empty();
    let mut p = world.resource_mut::<CraftProbe>();
    if delivered && p.delivered_tick.is_none() {
        p.delivered_tick = Some(t);
    }
}

/// The pickup with street tyres: the art pickup with its tyre mounts swapped.
pub fn street_pickup() -> fate_sim::vehicle::VehicleDef {
    let mut def = content::vehicle(PICKUP).expect("embedded vehicle");
    for m in def
        .mounts
        .iter_mut()
        .filter(|m| WHEELS.contains(&m.anchor.as_str()))
    {
        m.part = "tire.street".into();
    }
    def
}

/// What the player brings back from two wrecks (`test.scavenge`, seed 1),
/// plus the rubber a third wreck would give.
pub fn starting_inventory() -> Inventory {
    let mut inv = Inventory::default();
    for (m, g) in [
        ("mat.scrap_steel", 24_000),
        ("mat.rubber", 7_000),
        ("mat.copper_wire", 1_500),
        ("mat.polymer", 1_500),
    ] {
        inv.add_material(m, g, 5_000_000);
    }
    inv
}

/// See the module docs.
#[derive(Default)]
pub struct CraftFit;

impl Scenario for CraftFit {
    fn id(&self) -> &'static str {
        "test.craft.fit"
    }
    fn description(&self) -> &'static str {
        "craft all-terrain tyres at the workbench, fit them in place of street tyres, drive and repair (FATE-35)"
    }
    fn default_ticks(&self) -> u32 {
        900
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        scavenge::install(app, starting_inventory());
        craft::install(app);
        crate::stats::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(60.0, 0.5, 120.0),
            Vec3::new(0.0, -0.5, -100.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let e = vehicle::spawn_vehicle(
            app,
            &street_pickup(),
            garage::library(),
            Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)),
        )
        .expect("assemble the pickup");
        app.world.entity_mut(e).insert(DriverInput(0));
        app.world.spawn(Workbench {
            pos: Vec3::new(3.0, 0.0, -4.0),
        });
        app.world.init_resource::<CraftProbe>();
        app.world.init_resource::<CurrentInputs>();
        app.fixed
            .add_systems(script.in_set(crate::physics::PostStep::Observe).in_set(FixedUpdate));
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        vec![if (560..800).contains(&tick.0) {
            InputFrame {
                throttle: InputFrame::axis(0.5),
                ..Default::default()
            }
        } else {
            InputFrame {
                brake: 255,
                buttons: vehicle::BUTTON_HANDBRAKE,
                ..Default::default()
            }
        }]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(CraftFit),
    ]
}
