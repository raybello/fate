//! `test.garage` (FATE-98): the camp workbench scene (`test.craft.fit`) with
//! a garage of three vehicles: the pickup that stands at the pad, a sedan
//! and a wrecked panel van, and four Rare mud tyres in the inventory. The
//! garage bay stands 16 m ahead with its opening towards the pickup, and
//! the parts shelf beside it. For the roster screen's captures and
//! playtesting; nothing is scripted.
//!
//! `test.garage.drive` is the same scene with the pickup driving up to the
//! bay: the door swings open as it comes near, and it stops on the pad.

use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::Isometry;

use super::{CraftFit, Scenario};
use crate::garage::roster::{self, Context};
use crate::garage::{self, Garage, GarageId, GarageRules};
use crate::items::{Inventory, ItemInstance, Rarity};
use crate::vehicle::Vehicles;

/// Where the garage bay stands (its opening faces +Z, towards the pickup)
/// and the shelf, m.
pub const BAY_AT: Vec3 = Vec3::new(0.0, 0.0, -16.0);
/// The parts shelf, beside the bay.
pub const SHELF_AT: Vec3 = Vec3::new(-4.2, 0.0, -14.5);

/// See the module docs. `true` drives up to the bay.
#[derive(Default)]
pub struct GaragePad(pub bool);

impl Scenario for GaragePad {
    fn id(&self) -> &'static str {
        if self.0 {
            "test.garage.drive"
        } else {
            "test.garage"
        }
    }
    fn description(&self) -> &'static str {
        if self.0 {
            "the pickup drives up to the garage bay; its door swings open, and it stops on the pad (FATE-98)"
        } else {
            "the camp workbench with a garage of three vehicles (one wrecked), mud tyres to fit and the garage bay (FATE-98)"
        }
    }
    fn default_ticks(&self) -> u32 {
        600
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        CraftFit.build(app, seed);
        roster::install(app);
        crate::structure::install(app);
        let lib = garage::library();
        let turn = Quat::from_rotation_y(core::f32::consts::PI);
        for (id, at, rot) in [
            ("structure.garage_bay", BAY_AT, turn),
            (
                "structure.parts_shelf",
                SHELF_AT,
                Quat::from_rotation_y(core::f32::consts::FRAC_PI_2),
            ),
        ] {
            let def = crate::structure::get(id).expect("structure");
            crate::structure::spawn(&mut app.world, def, lib, Isometry { pos: at, rot })
                .expect("spawn structure");
        }
        let cx = Context {
            rules: GarageRules::builtin(),
            lib: garage::library(),
            tier: 0,
        };
        let mut g = Garage::default();
        let mut inv = app.world.resource::<Inventory>().clone();
        let pickup = garage::loadout_from_world(&app.world, 0).expect("the pickup");
        let id = roster::grant(&mut g, cx, "Old Faithful", pickup).expect("room");
        roster::grant_stock(&mut g, &mut inv, cx, "Saloon", "vehicle.sedan").expect("room");
        let van = roster::grant_stock(&mut g, &mut inv, cx, "Box of Bolts", "vehicle.panel_van")
            .expect("room");
        // The wreck looks it: every part badly damaged.
        if let Some(v) = g.vehicles.iter_mut().find(|v| v.id == van) {
            for (k, item) in v.loadout.fitted.values_mut().enumerate() {
                item.health = [0.05, 0.12, 0.0, 0.2][k % 4];
            }
        }
        g.record_wreck(van, &[]);
        for _ in 0..4 {
            inv.add_item(ItemInstance {
                instance_id: 0,
                archetype: "tire.mud".into(),
                rarity: Rarity::Rare,
                perks: Vec::new(),
                health: 1.0,
                flags: 0,
            });
        }
        *app.world.resource_mut::<Inventory>() = inv;
        app.world.insert_resource(g);
        let e = app.world.resource::<Vehicles>().0[0].entity;
        app.world.entity_mut(e).insert(GarageId(id));
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        // Drive: ease forward towards the bay, then brake on the pad.
        let drive = self.0 && (30..360).contains(&tick.0);
        vec![if drive {
            InputFrame {
                throttle: InputFrame::axis(0.3),
                ..Default::default()
            }
        } else {
            InputFrame {
                brake: 255,
                buttons: crate::vehicle::BUTTON_HANDBRAKE,
                ..Default::default()
            }
        }]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(GaragePad(false)),
        || Box::new(GaragePad(true)),
    ]
}
