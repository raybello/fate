//! The garage, the roster and the workbench: views and what their buttons do.

use super::*;

impl Demo {
    /// Debug and captures: puts `count` × `archetype` of `rarity` in the
    /// inventory (creating it in scenes without one), or `count` grams of a
    /// `mat.` material.
    pub fn give(&mut self, archetype: &str, rarity: fate_game::items::Rarity, count: u32) {
        let w = &mut self.app.world;
        if w.get_resource::<fate_game::items::Inventory>().is_none() {
            w.init_resource::<fate_game::items::Inventory>();
        }
        let mut inv = w.resource_mut::<fate_game::items::Inventory>();
        // A material (`mat.<name>`): `count` is grams.
        if archetype.starts_with("mat.") {
            *inv.materials.entry(archetype.to_string()).or_default() += count;
            return;
        }
        for _ in 0..count {
            inv.add_item(fate_game::items::ItemInstance {
                instance_id: 0,
                archetype: archetype.into(),
                rarity,
                perks: Vec::new(),
                health: 1.0,
                flags: 0,
            });
        }
    }

    /// Lets parts be swapped anywhere (the mission toolkit), for captures.
    pub fn set_field_toolkit(&mut self, on: bool) {
        self.app
            .world
            .insert_resource(fate_game::garage::FieldToolkit(on));
    }

    /// The garage screen's view of the first vehicle (FATE-111).
    pub fn garage_view(&mut self, message: Option<String>) -> Option<fate_ui::garage::GarageView> {
        {
            let v = self.vehicle_index();
            garage_view::build_cached(&mut self.app.world, v, message, &mut self.garage_cache)
        }
    }

    /// Fits a card from the garage screen, then rebuilds the vehicle's
    /// textured model (the swap respawned it).
    pub fn equip(
        &mut self,
        r: &mut Renderer,
        slot: &str,
        card: &fate_ui::garage::PartCard,
    ) -> Result<String, String> {
        let v = self.vehicle_index();
        let msg = garage_view::equip(&mut self.app.world, v, slot, card)?;
        // A garage vehicle keeps the swap in its record (FATE-98).
        fate_game::garage::sync_to_garage(&mut self.app.world, v);
        self.refresh_vehicles(r);
        Ok(msg)
    }

    /// Whether the player is within reach of a workbench (FATE-136): the
    /// workbench screen opens from here.
    pub fn at_workbench(&mut self) -> bool {
        let Some(root) = self.vehicle().map(|v| v.assembly.root) else {
            return false;
        };
        let pos = {
            use fate_sim::PhysicsWorld as _;
            self.app
                .world
                .resource::<fate_game::physics::Physics>()
                .world
                .body_state(root)
                .pos
        };
        let reach = fate_game::craft::CraftRules::builtin().workbench_radius_m;
        let mut q = self.app.world.query::<&fate_game::garage::Workbench>();
        q.iter(&self.app.world)
            .any(|w| (w.pos - pos).length_squared() <= reach * reach)
    }

    /// Runs `f` on the world and the solo store, when one is attached
    /// (captures and tests set up an account's state through it).
    pub fn with_meta<R>(
        &mut self,
        f: impl FnOnce(&mut World, &mut dyn fate_game::garage::store::MetaCall) -> R,
    ) -> Option<R> {
        let m = self.persist.meta()?;
        Some(f(&mut self.app.world, m))
    }

    /// The scripted workbench account (FATE-136), for captures on both
    /// clients: the scene's own script runs first (900 ticks), then a
    /// pre-store save with three Uncommon armour sheets (three perks) and
    /// materials is imported into a solo store in memory, the three are
    /// dismantled through the store (the pattern unlocks with their perks),
    /// and the Water Works is contributed (the Smelter). Returns the row of
    /// the Uncommon armour sheet's pattern offer on the workbench screen.
    pub fn seed_workbench_account(&mut self) -> Result<usize, String> {
        use fate_game::garage::store::{Keys, StoreGarage};
        use fate_game::items::{ItemInstance, PerkRoll};
        use fate_game::save::MemoryStore;
        self.app.step_ticks(900);
        let mut inv = self.app.world.resource::<Inventory>().clone();
        for p in [
            "perk.panel.hardened",
            "perk.panel.light_alloy",
            "perk.panel.composite",
        ] {
            inv.add_item(ItemInstance {
                instance_id: 0,
                archetype: "panel.armour_sheet".into(),
                rarity: fate_meta::Rarity::Uncommon,
                perks: vec![PerkRoll {
                    column: 0,
                    perk_id: p.into(),
                }],
                health: 1.0,
                flags: 0,
            });
        }
        for (m, g) in [
            ("mat.scrap_steel", 260_000),
            ("mat.copper_wire", 46_000),
            ("mat.polymer", 25_000),
            ("mat.aluminium", 10_000),
        ] {
            *inv.materials.entry(m.into()).or_default() += g;
        }
        let mut save = fate_game::save::SaveFile::new(inv);
        save.meta_imported = false;
        let mut saves = MemoryStore::default();
        saves
            .store(&self.save_slot(), &save)
            .map_err(|e| e.to_string())?;
        self.attach_save(Box::new(saves))?;
        self.attach_meta(
            Box::new(solo_meta::SlotStorage::new(
                Box::new(MemoryStore::default()),
                "profile-0",
            )),
            "profile-0",
        )?;
        self.with_meta(|w, m| -> Result<(), String> {
            let sheets: Vec<u64> = w
                .resource::<Inventory>()
                .items
                .iter()
                .filter(|i| {
                    i.archetype == "panel.armour_sheet" && i.rarity == fate_meta::Rarity::Uncommon
                })
                .map(|i| i.instance_id)
                .collect();
            if sheets.len() < 3 {
                return Err(format!("imported {} sheets", sheets.len()));
            }
            let local = fate_game::inventory_store::local(w);
            w.resource_scope(|w, mut g: Mut<fate_game::garage::Garage>| {
                let mut inv = w.resource_mut::<Inventory>();
                let mut sg = StoreGarage {
                    garage: &mut g,
                    inventory: &mut inv,
                    cx: fate_game::garage::roster::Context {
                        rules: fate_game::garage::GarageRules::builtin(),
                        lib: fate_game::garage::library(),
                        tier: 0,
                    },
                    store: m,
                    keys: Keys::solo(),
                    local,
                };
                for id in &sheets[..3] {
                    sg.dismantle(*id).map_err(|e| format!("dismantle: {e}"))?;
                }
                Ok::<(), String>(())
            })?;
            let (_, catalog, _) = fate_game::meta_bridge::solo_parts();
            let project = fate_meta::ProjectId::of("project.water_works");
            let mats: Vec<(fate_meta::MaterialId, u32)> = catalog.projects[&project]
                .needs
                .iter()
                .map(|(m, g)| (*m, *g as u32))
                .collect();
            let req = m.next_req();
            m.call(fate_meta::wire::Call::Contribute { req, project, mats })
                .map_err(|e| format!("contribute: {e}"))?;
            fate_game::inventory_store::refresh_world(w, m).map_err(|e| e.to_string())?;
            Ok(())
        })
        .ok_or("no solo store")??;
        let mut st = workbench_view::WorkbenchState::default();
        let v = self.workbench_view(&mut st);
        v.crafts
            .iter()
            .position(|c| c.pattern && c.name.contains("Armour") && c.rarity == "Uncommon")
            .ok_or_else(|| "no Uncommon armour sheet offer".into())
    }

    /// The workbench screen's view (FATE-136).
    pub fn workbench_view(
        &mut self,
        state: &mut workbench_view::WorkbenchState,
    ) -> fate_ui::workbench::WorkbenchView {
        let v = self.vehicle_index();
        let store = self
            .persist
            .meta()
            .map(|m| m as &mut dyn fate_game::garage::store::MetaCall);
        state.view(&mut self.app.world, v, store)
    }

    /// Carries out a workbench screen event through the store (FATE-136).
    pub fn workbench_event(
        &mut self,
        state: &mut workbench_view::WorkbenchState,
        event: &fate_ui::workbench::WorkbenchEvent,
    ) {
        let store = self
            .persist
            .meta()
            .map(|m| m as &mut dyn fate_game::garage::store::MetaCall);
        state.apply(&mut self.app.world, event, store);
    }

    /// Whether the player's vehicle is on a garage pad (FATE-98): the
    /// roster opens from here.
    pub fn at_garage_pad(&mut self) -> bool {
        let Some(root) = self.vehicle().map(|v| v.assembly.root) else {
            return false;
        };
        let pos = {
            use fate_sim::PhysicsWorld as _;
            self.app
                .world
                .resource::<fate_game::physics::Physics>()
                .world
                .body_state(root)
                .pos
        };
        fate_game::structure::on_garage_pad(&mut self.app.world, pos)
    }

    /// The garage roster for `mode` (FATE-98), rebuilt only when the garage,
    /// the inventory, store mode, `mode` or `message` changed.
    pub fn roster_view(
        &mut self,
        mode: fate_ui::roster::RosterMode,
        message: Option<String>,
    ) -> fate_ui::roster::RosterView {
        garage_roster::build_cached(&mut self.app.world, &mut self.roster_cache, mode, message)
    }

    /// Carries out a roster event (the pad's vehicle swaps for a focus or a
    /// pick), then rebuilds the textured models.
    pub fn roster_event(
        &mut self,
        r: &mut Renderer,
        event: &fate_ui::roster::RosterEvent,
    ) -> Result<String, String> {
        let v = self.vehicle_index();
        let store = self
            .persist
            .meta()
            .map(|m| m as &mut dyn fate_game::garage::store::MetaCall);
        let msg = garage_roster::apply(&mut self.app.world, v, event, store)?;
        self.refresh_vehicles(r);
        Ok(msg)
    }
}
