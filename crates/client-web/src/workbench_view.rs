//! The workbench screen's data (FATE-136): what the camp's stations can
//! make (the recipes and the store's pattern offers), the spare parts with
//! their tune and repair costs, the crafts running, and carrying out the
//! screen's events through the store.

use bevy_ecs::prelude::*;
use fate_game::craft::{self, CraftQueue, Recipe, RecipeTicks, Station};
use fate_game::garage::store::{Keys, MetaCall, StoreGarage};
use fate_game::items::{Inventory, MaterialDefs, item_flags};
use fate_meta::Rarity;
use fate_meta::wire::{Call, Reply};
use fate_ui::workbench::{CostLine, CraftRow, JobLine, SpareRow, WorkbenchEvent, WorkbenchView};

/// What a craft row makes.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    /// A recipe, by id.
    Recipe(String),
    /// A pattern offer: archetype key, rarity, and the perk keys by index.
    Pattern(String, Rarity, Vec<String>),
}

/// The screen's state between frames: the view, rebuilt when the game
/// changed, what each row stands for, and the last result.
#[derive(Default)]
pub struct WorkbenchState {
    key: u64,
    view: WorkbenchView,
    targets: Vec<Target>,
    /// The spare parts' store item ids, in the view's order.
    spares: Vec<u64>,
    /// The last action's result.
    pub message: Option<String>,
    /// A craft sent: the items delivered before it, and what it makes.
    waiting: Option<(usize, String)>,
}

fn material_name(defs: &MaterialDefs, key: &str) -> String {
    defs.get(key)
        .map_or_else(|| fate_ui::garage::part_name(key), |m| m.name.clone())
}

fn cost(inv: &Inventory, defs: &MaterialDefs, lines: &[(String, u32)]) -> Vec<CostLine> {
    lines
        .iter()
        .map(|(m, g)| CostLine {
            material: material_name(defs, m),
            have: inv.grams(m),
            need: *g,
        })
        .collect()
}

fn station_name(s: Station) -> String {
    format!("{s:?}")
}

fn rarity_name(r: Rarity) -> String {
    format!("{r:?}")
}

/// The stations the camp has (the workbench always).
fn access(world: &World) -> fate_game::settlement::CraftAccess {
    let record = world
        .get_resource::<fate_game::settlement::Settlements>()
        .map(|s| s.camp())
        .unwrap_or_default();
    let mut a = fate_game::settlement::SettlementDef::camp().crafting(&record);
    // In store mode the account's utilities count too (the store's
    // projects unlock them).
    if let Some(sp) = world.get_resource::<craft::StorePatterns>()
        && sp.utilities & fate_meta::Utility::Smelter.bit() != 0
    {
        a.stations.insert(Station::Smelter);
        a.max_rarity = a.max_rarity.max(Rarity::Uncommon);
    }
    a
}

impl WorkbenchState {
    /// The view, rebuilt when the inventory, the crafts, the patterns or the
    /// message changed. `store` gives the spare parts' tuning.
    pub fn view(&mut self, world: &mut World, store: Option<&mut dyn MetaCall>) -> WorkbenchView {
        self.note_results(world);
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!("{:?}", world.get_resource::<Inventory>()).hash(&mut h);
            format!("{:?}", world.get_resource::<CraftQueue>().map(|q| &q.jobs)).hash(&mut h);
            format!("{:?}", world.get_resource::<craft::StorePatterns>()).hash(&mut h);
            format!(
                "{:?}",
                world.get_resource::<fate_core::Tick>().map(|t| t.0 / 30)
            )
            .hash(&mut h);
            self.message.hash(&mut h);
            h.finish()
        };
        if key != self.key || self.view.stations.is_empty() {
            self.key = key;
            self.build(world, store);
        }
        self.view.clone()
    }

    /// Turns a delivered craft or a refusal into the message line.
    fn note_results(&mut self, world: &mut World) {
        if let Some(mut calls) = world.get_resource_mut::<fate_game::inventory_store::StoreCalls>()
            && let Some(n) = calls.notices.pop()
        {
            calls.notices.clear();
            self.message = Some(n);
            self.waiting = None;
        }
        if let Some((before, what)) = &self.waiting {
            let now = world
                .get_resource::<CraftQueue>()
                .map_or(0, |q| q.delivered.len());
            if now > *before {
                self.message = Some(format!("Made {what}."));
                self.waiting = None;
            }
        }
    }

    fn build(&mut self, world: &mut World, store: Option<&mut dyn MetaCall>) {
        let defs = MaterialDefs::builtin();
        let inv = world
            .get_resource::<Inventory>()
            .cloned()
            .unwrap_or_default();
        let a = access(world);
        let mut crafts = vec![];
        let mut targets = vec![];
        // In store mode only what the store can make: its items and its
        // materials (`winch.basic` has no part file, so it is neither).
        let store_mode = fate_game::inventory_store::active(world);
        let (_, catalog, _) = fate_game::meta_bridge::solo_parts();
        let store_makes = |out: &str| {
            defs.get(out).is_some()
                || catalog
                    .archetypes
                    .contains_key(&fate_meta::ArchetypeId::of(out))
        };
        for r in craft::recipes() {
            if a.allows(r).is_err() || r.requires_pattern || (store_mode && !store_makes(&r.output))
            {
                continue;
            }
            crafts.push(CraftRow {
                name: fate_ui::garage::part_name(&r.output),
                rarity: rarity_name(r.rarity),
                station: station_name(r.station),
                count: r.count,
                seconds: r.ticks() as f32 / fate_core::TICK_HZ as f32,
                cost: cost(&inv, defs, &r.inputs),
                columns: 0,
                perks: vec![],
                pattern: false,
            });
            targets.push(Target::Recipe(r.id.clone()));
        }
        let gate = fate_game::meta_bridge::solo_parts().0.craft_gate.clone();
        for o in craft::pattern_offers(world) {
            let r = craft::recipe(&o.recipe);
            crafts.push(CraftRow {
                name: fate_ui::garage::part_name(&o.archetype),
                rarity: rarity_name(o.rarity),
                station: gate
                    .get(&o.rarity)
                    .map_or("Workbench".into(), |u| format!("{u:?}")),
                count: r.map_or(1, |r| r.count),
                seconds: r.map_or(0.0, |r| r.ticks() as f32 / fate_core::TICK_HZ as f32),
                cost: cost(&inv, defs, &o.inputs),
                columns: o.columns,
                perks: o
                    .perks
                    .iter()
                    .map(|p| fate_ui::garage::part_name(p))
                    .collect(),
                pattern: true,
            });
            targets.push(Target::Pattern(
                o.archetype.clone(),
                o.rarity,
                o.perks.clone(),
            ));
        }
        // The spare parts, with the store's tuning when it is attached.
        let tuning: std::collections::BTreeMap<u64, Vec<(fate_meta::StatId, u8)>> = store
            .and_then(|s| match s.call(Call::Inventory) {
                Ok(Reply::Inventory(v)) => {
                    Some(v.items.into_iter().map(|i| (i.id, i.tuning)).collect())
                }
                _ => None,
            })
            .unwrap_or_default();
        let rules = fate_game::meta_bridge::solo_parts().0;
        let mut spares = vec![];
        let mut ids = vec![];
        for i in inv
            .items
            .iter()
            .filter(|i| i.flags & (item_flags::CARGO | item_flags::EQUIPPED) == 0)
        {
            let def = catalog
                .archetypes
                .get(&fate_meta::ArchetypeId::of(&i.archetype));
            let levels = tuning.get(&i.instance_id).cloned().unwrap_or_default();
            let cap = rules.tuning_cap.get(&i.rarity).copied().unwrap_or(0);
            // The next stat to tune: the lowest-level one.
            let (stat, level) = (0..rules.file.tunable_stats.len() as u8)
                .map(|s| {
                    let l = levels
                        .iter()
                        .find(|t| t.0 == fate_meta::StatId(s))
                        .map_or(0, |t| t.1);
                    (s, l)
                })
                .min_by_key(|x| x.1)
                .unwrap_or((0, 0));
            let stat_name = rules
                .file
                .tunable_stats
                .get(usize::from(stat))
                .cloned()
                .unwrap_or_default();
            let (tune_cost, tune_off) = if cap == 0 {
                (
                    None,
                    Some(format!("{} parts cannot be tuned", rarity_name(i.rarity))),
                )
            } else if level >= cap {
                (None, Some("at the tuning cap".into()))
            } else {
                let per = rules.tune_cost.get(&i.rarity).copied().unwrap_or(0);
                match def.and_then(|d| d.tier_material.get(&i.rarity)) {
                    Some(m) => {
                        let g = u32::from(level + 1) * per * catalog.unit_g(*m);
                        let key = Keys::solo().material_key(*m);
                        (Some(cost(&inv, defs, &[(key, g)])), None)
                    }
                    None => (None, Some("cannot be tuned".into())),
                }
            };
            let (repair_cost, repair_off) = if i.health >= 0.999 {
                (None, Some("undamaged".into()))
            } else {
                match fate_game::garage::store::repair_bill(i) {
                    Ok(b) => (Some(cost(&inv, defs, &b)), None),
                    Err(_) => (None, Some("not repairable".into())),
                }
            };
            spares.push(SpareRow {
                name: fate_ui::garage::part_name(&i.archetype),
                rarity: rarity_name(i.rarity),
                condition: i.health,
                perks: i
                    .perks
                    .iter()
                    .map(|p| fate_ui::garage::part_name(&p.perk_id))
                    .collect(),
                tuning: (cap > 0).then(|| (level, cap, stat_name)),
                tune_cost,
                tune_off,
                repair_cost,
                repair_off,
            });
            ids.push(i.instance_id);
        }
        let tick = world.get_resource::<fate_core::Tick>().map_or(0, |t| t.0);
        let jobs = world
            .get_resource::<CraftQueue>()
            .map(|q| {
                q.jobs
                    .iter()
                    .filter_map(|j| {
                        let r = craft::recipe(&j.recipe)?;
                        let left =
                            j.done_tick.saturating_sub(tick) as f32 / fate_core::TICK_HZ as f32;
                        Some(JobLine {
                            what: format!(
                                "{} × {}",
                                r.count,
                                fate_ui::garage::part_name(&r.output)
                            ),
                            seconds_left: left,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.view = WorkbenchView {
            crafts,
            spares,
            jobs,
            stations: a.stations.iter().map(|s| station_name(*s)).collect(),
            message: self.message.clone(),
        };
        self.targets = targets;
        self.spares = ids;
    }

    /// Carries out `event` through the store.
    pub fn apply(
        &mut self,
        world: &mut World,
        event: &WorkbenchEvent,
        store: Option<&mut dyn MetaCall>,
    ) {
        let result = self.apply_inner(world, event, store);
        self.message = Some(match result {
            Ok(m) => m,
            Err(e) => e,
        });
    }

    fn apply_inner(
        &mut self,
        world: &mut World,
        event: &WorkbenchEvent,
        store: Option<&mut dyn MetaCall>,
    ) -> Result<String, String> {
        match event {
            WorkbenchEvent::Craft { row, perks } => {
                let target = self.targets.get(*row).cloned().ok_or("no such craft")?;
                let shown = self.view.crafts.get(*row).cloned().ok_or("no such craft")?;
                let before = world
                    .get_resource::<CraftQueue>()
                    .map_or(0, |q| q.delivered.len());
                let (done, what) = match target {
                    Target::Recipe(id) => {
                        let r: &Recipe = craft::recipe(&id).ok_or("no such recipe")?;
                        let done = craft::start_craft_in(world, r, r.station)
                            .map_err(|e| format!("Can't craft: {e}"))?;
                        (
                            done,
                            format!("{} × {} {}", r.count, shown.rarity, shown.name),
                        )
                    }
                    Target::Pattern(archetype, rarity, keys) => {
                        let chosen: Vec<&str> = perks
                            .iter()
                            .filter_map(|i| keys.get(*i).map(String::as_str))
                            .collect();
                        let done =
                            craft::start_pattern_craft_in(world, &archetype, rarity, &chosen)
                                .map_err(|e| format!("Can't craft: {e}"))?;
                        let names: Vec<&str> = perks
                            .iter()
                            .filter_map(|i| shown.perks.get(*i).map(String::as_str))
                            .collect();
                        (
                            done,
                            format!(
                                "{} × {} {} ({})",
                                shown.count,
                                shown.rarity,
                                shown.name,
                                names.join(", ")
                            ),
                        )
                    }
                };
                let tick = world.get_resource::<fate_core::Tick>().map_or(0, |t| t.0);
                self.waiting = Some((before, what.clone()));
                Ok(format!(
                    "Crafting {what}: ready in {:.0} s.",
                    (done.saturating_sub(tick) as f32 / fate_core::TICK_HZ as f32).ceil()
                ))
            }
            WorkbenchEvent::Tune(n) | WorkbenchEvent::Repair(n) => {
                let id = *self.spares.get(*n).ok_or("no such part")?;
                let store = store.ok_or("Tuning and repair need the store.")?;
                let name = self
                    .view
                    .spares
                    .get(*n)
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
                let local = fate_game::inventory_store::local(world);
                let tune = matches!(event, WorkbenchEvent::Tune(_));
                let stat = self
                    .view
                    .spares
                    .get(*n)
                    .and_then(|s| s.tuning.as_ref().map(|t| t.2.clone()))
                    .unwrap_or_else(|| "grip".into());
                world.resource_scope(|w, mut g: Mut<fate_game::garage::Garage>| {
                    let mut inv = w.resource_mut::<Inventory>();
                    let mut sg = StoreGarage {
                        garage: &mut g,
                        inventory: &mut inv,
                        cx: fate_game::garage::roster::Context {
                            rules: fate_game::garage::GarageRules::builtin(),
                            lib: fate_game::garage::library(),
                            tier: 0,
                        },
                        store,
                        keys: Keys::solo(),
                        local,
                    };
                    if tune {
                        sg.tune(id, &stat)
                            .map(|l| format!("Tuned {name}: {stat} level {l}."))
                            .map_err(|e| format!("Can't tune: {e}"))
                    } else {
                        sg.repair(id)
                            .map(|_| format!("Repaired {name} to 100 %."))
                            .map_err(|e| format!("Can't repair: {e}"))
                    }
                })
            }
            WorkbenchEvent::Close => Ok(String::new()),
        }
    }
}
