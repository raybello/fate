//! `test.garage` (FATE-98): the camp workbench scene (`test.craft.fit`) with
//! a garage of three vehicles: the pickup that stands at the pad, a sedan
//! and a wrecked panel van, and four Rare mud tyres in the inventory. For
//! the roster screen's captures and playtesting; nothing is scripted.

use fate_core::{App, InputFrame, Tick};

use super::{CraftFit, Scenario};
use crate::garage::roster::{self, Context};
use crate::garage::{self, Garage, GarageId, GarageRules};
use crate::items::{Inventory, ItemInstance, Rarity};
use crate::vehicle::Vehicles;

/// See the module docs.
#[derive(Default)]
pub struct GaragePad;

impl Scenario for GaragePad {
    fn id(&self) -> &'static str {
        "test.garage"
    }
    fn description(&self) -> &'static str {
        "the camp workbench with a garage of three vehicles (one wrecked) and mud tyres to fit (FATE-98)"
    }
    fn default_ticks(&self) -> u32 {
        600
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        CraftFit.build(app, seed);
        roster::install(app);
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
        g.record_wreck(van);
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
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame::default()]
    }
}
