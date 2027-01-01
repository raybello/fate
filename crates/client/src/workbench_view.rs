//! The workbench screen's data (FATE-136): what the camp's stations can
//! make (the recipes and the store's pattern offers) and what they cannot
//! yet, with the reason; the spare parts with their tune and repair costs;
//! the crafts running; and carrying out the screen's events through the
//! store.
//!
//! The rows, in list order (grouped by kind: parts, weapons, materials):
//!
//! - every recipe the store can make: locked "Needs the Smelter" while the
//!   camp lacks the recipe's station;
//! - every pattern offer ([`craft::pattern_offers`]), with its perks per
//!   column and each perk's effect;
//! - an unlocked pattern's next rarity whose station is missing, locked
//!   "Needs the Fabricator";
//! - a pattern still locked, at Uncommon, locked "Needs a pattern:
//!   dismantle N more".

use bevy_ecs::prelude::*;
use fate_game::craft::{self, CraftError, CraftQueue, Recipe, RecipeTicks, Station};
use fate_game::garage::store::{Keys, MetaCall, StoreGarage};
use fate_game::items::{Inventory, MaterialDefs, item_flags};
use fate_meta::Rarity;
use fate_meta::wire::{Call, Reply};
use fate_ui::workbench::{
    CostLine, CraftRow, JobLine, PerkChoice, SpareRow, StatLine, WorkbenchEvent, WorkbenchView,
};

/// What a craft row makes.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    /// A recipe, by id.
    Recipe(String),
    /// A pattern offer: archetype key, rarity, and the perk keys by index.
    Pattern(String, Rarity, Vec<String>),
    /// Nothing yet (a locked row).
    Locked,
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
    /// The last action's result, and whether it was a refusal.
    pub message: Option<(String, bool)>,
    /// A craft sent: the items delivered before it, and what it makes.
    waiting: Option<(usize, String)>,
    /// Stat changes worked out, by (vehicle entity, archetype, count):
    /// assembling a vehicle in a scratch world is too slow for every frame.
    previews: std::collections::BTreeMap<(Entity, String, u32), Option<Preview>>,
}

/// The fitted part a craft is compared with, and the vehicle's stat changes.
type Preview = (String, Vec<(String, f32)>);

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

/// The station that provides `u`, by name (`Smelter`).
fn utility_name(u: fate_meta::Utility) -> String {
    format!("{u:?}")
}

/// The stations the camp has (the workbench always). In store mode the
/// account's utilities count too (the store's projects unlock them).
fn access(world: &World) -> fate_game::settlement::CraftAccess {
    let record = world
        .get_resource::<fate_game::settlement::Settlements>()
        .map(|s| s.camp())
        .unwrap_or_default();
    let mut a = fate_game::settlement::SettlementDef::camp().crafting(&record);
    if let Some(sp) = world.get_resource::<craft::StorePatterns>() {
        let gate = &fate_game::meta_bridge::solo_parts().0.craft_gate;
        for s in [Station::Smelter, Station::Fabricator, Station::Foundry] {
            if sp.utilities & s.utility().bit() != 0 {
                a.stations.insert(s);
                if let Some((r, _)) = gate.iter().find(|(_, u)| **u == s.utility()) {
                    a.max_rarity = a.max_rarity.max(*r);
                }
            }
        }
    }
    a
}

/// The group a recipe's output is listed under.
fn kind_of(output: &str) -> &'static str {
    if MaterialDefs::builtin().get(output).is_some() {
        "Materials"
    } else if super::garage_view::weapon(output) {
        "Weapons"
    } else {
        "Parts"
    }
}

fn icon_of(output: &str) -> String {
    match MaterialDefs::builtin().get(output) {
        Some(m) => m.icon.clone(),
        None => super::garage_view::part_icon(output),
    }
}

/// The perk's name and what it does, from its perk file.
fn perk_choice(key: &str) -> PerkChoice {
    let lib = fate_game::meta_bridge::solo_library();
    let def = lib
        .perk_files
        .iter()
        .flat_map(|f| f.columns.iter().flat_map(|c| c.perks.iter()))
        .find(|p| p.id == key);
    let Some(def) = def else {
        return PerkChoice {
            name: fate_ui::garage::part_name(key),
            effect: String::new(),
        };
    };
    let mut parts: Vec<String> = def
        .mods
        .iter()
        .map(|m| {
            let stat = fate_ui::garage::part_name(&m.stat);
            match m.op {
                fate_meta::loot::ModOp::Add => format!("{stat} {:+}", m.value),
                fate_meta::loot::ModOp::Mul => format!("{stat} ×{}", m.value),
            }
        })
        .collect();
    parts.extend(def.tags.iter().map(|t| t.replace('_', " ")));
    let mut effect = parts.join(", ");
    if let Some(f) = effect.get_mut(0..1) {
        f.make_ascii_uppercase();
    }
    PerkChoice {
        name: def.name.clone(),
        effect,
    }
}

/// A craft refusal in plain words.
fn plain_craft_error(e: &CraftError) -> String {
    match e {
        CraftError::Missing(m) => {
            let defs = MaterialDefs::builtin();
            let list: Vec<String> = m
                .iter()
                .map(|(id, need, have)| {
                    format!(
                        "{} (have {}, need {})",
                        material_name(defs, id),
                        fate_ui::roster::grams(*have),
                        fate_ui::roster::grams(*need)
                    )
                })
                .collect();
            format!("Not enough {}.", list.join(", "))
        }
        CraftError::WrongStation { needs, .. } => format!("That needs the {needs:?}."),
        CraftError::NeedsPattern => "That pattern is not unlocked yet.".into(),
        CraftError::Perks(_) => "Choose a different perk for each column.".into(),
        other => format!("{}.", capitalise(&other.to_string())),
    }
}

/// The store's refusal (a `fate_meta::MetaError`'s text) in plain words.
fn plain_store_error(why: &str) -> String {
    match why {
        "insufficient materials" => "you do not have enough materials".into(),
        "locked" => "the pattern or the station is not unlocked".into(),
        "not found" => "those perks do not fit this pattern".into(),
        "cap exceeded" => "it is already at its cap".into(),
        "conflict" => "it changed in the meantime, so try again".into(),
        "unauthorized" => "this account may not do that".into(),
        other => other.to_string(),
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

impl WorkbenchState {
    /// The view of the stations, for vehicle `v` (its stat changes), rebuilt
    /// when the inventory, the crafts, the patterns or the message changed.
    /// `store` gives the spare parts' tuning.
    pub fn view(
        &mut self,
        world: &mut World,
        v: usize,
        store: Option<&mut dyn MetaCall>,
    ) -> WorkbenchView {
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
            v.hash(&mut h);
            h.finish()
        };
        if key != self.key || self.view.stations.is_empty() {
            self.key = key;
            self.build(world, v, store);
        }
        self.view.clone()
    }

    /// Turns a delivered craft or a refusal into the message line.
    fn note_results(&mut self, world: &mut World) {
        if let Some(mut calls) = world.get_resource_mut::<fate_game::inventory_store::StoreCalls>()
            && let Some(n) = calls.notices.pop()
        {
            calls.notices.clear();
            // `<recipe>: the store refused (<why>)` from the craft's reply.
            let msg = match n.split_once("the store refused (") {
                Some((_, why)) => format!(
                    "The store refused the craft: {}.",
                    plain_store_error(why.trim_end_matches(')'))
                ),
                None => capitalise(&n),
            };
            self.message = Some((msg, true));
            self.waiting = None;
        }
        if let Some((before, what)) = &self.waiting {
            let now = world
                .get_resource::<CraftQueue>()
                .map_or(0, |q| q.delivered.len());
            if now > *before {
                self.message = Some((format!("Made {what}."), false));
                self.waiting = None;
            }
        }
    }

    fn preview(
        &mut self,
        world: &mut World,
        v: usize,
        archetype: &str,
        count: u32,
    ) -> Option<Preview> {
        if MaterialDefs::builtin().get(archetype).is_some() {
            return None;
        }
        let e = world
            .get_resource::<fate_game::vehicle::Vehicles>()?
            .0
            .get(v)?
            .entity;
        self.previews
            .entry((e, archetype.to_string(), count))
            .or_insert_with(|| super::garage_view::craft_preview(world, v, archetype, count))
            .clone()
    }

    /// A row for `output` at `rarity`, its cost and lock; the rest default.
    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        world: &mut World,
        v: usize,
        inv: &Inventory,
        output: &str,
        rarity: Rarity,
        station: String,
        count: u32,
        seconds: f32,
        inputs: &[(String, u32)],
        locked: Option<String>,
    ) -> CraftRow {
        let defs = MaterialDefs::builtin();
        let preview = self.preview(world, v, output, count);
        CraftRow {
            name: material_name(defs, output),
            kind: kind_of(output).into(),
            icon: icon_of(output),
            rarity: rarity_name(rarity),
            station,
            count,
            seconds,
            cost: cost(inv, defs, inputs),
            locked,
            stats: super::garage_view::part_stats(output)
                .into_iter()
                .map(|(name, value)| StatLine { name, value })
                .collect(),
            replaces: preview.as_ref().map(|p| p.0.clone()),
            deltas: preview.map(|p| p.1).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn build(&mut self, world: &mut World, v: usize, store: Option<&mut dyn MetaCall>) {
        let defs = MaterialDefs::builtin();
        let inv = world
            .get_resource::<Inventory>()
            .cloned()
            .unwrap_or_default();
        let a = access(world);
        let mut rows: Vec<(CraftRow, Target)> = vec![];
        // In store mode only what the store can make: its items and its
        // materials (`winch.basic` has no part file, so it is neither).
        let store_mode = fate_game::inventory_store::active(world);
        let (rules, catalog, _) = fate_game::meta_bridge::solo_parts();
        let store_makes = |out: &str| {
            defs.get(out).is_some()
                || catalog
                    .archetypes
                    .contains_key(&fate_meta::ArchetypeId::of(out))
        };
        let secs = |r: &Recipe| r.ticks() as f32 / fate_core::TICK_HZ as f32;
        for r in craft::recipes() {
            if r.requires_pattern || (store_mode && !store_makes(&r.output)) {
                continue;
            }
            let locked = match a.allows(r) {
                Ok(()) => None,
                Err(fate_game::settlement::CraftGate::NoStation(s)) => {
                    Some(format!("Needs the {s:?}"))
                }
                Err(_) => Some(format!("Needs the {:?}", r.station)),
            };
            let row = self.row(
                world,
                v,
                &inv,
                &r.output,
                r.rarity,
                station_name(r.station),
                r.count,
                secs(r),
                &r.inputs,
                locked.clone(),
            );
            let target = if locked.is_some() {
                Target::Locked
            } else {
                Target::Recipe(r.id.clone())
            };
            rows.push((row, target));
        }
        // The patterns (store mode).
        let offers = craft::pattern_offers(world);
        let lib = fate_game::meta_bridge::solo_library();
        for o in &offers {
            let r = craft::recipe(&o.recipe);
            let station = rules
                .craft_gate
                .get(&o.rarity)
                .map_or("Workbench".into(), |u| utility_name(*u));
            let mut row = self.row(
                world,
                v,
                &inv,
                &o.archetype,
                o.rarity,
                station,
                r.map_or(1, |r| r.count),
                r.map_or(0.0, secs),
                &o.inputs,
                None,
            );
            row.columns = o.columns;
            row.perks = o.perks.iter().map(|p| perk_choice(p)).collect();
            // Each column offers the pattern's perks its own column has.
            let id = fate_meta::ArchetypeId::of(&o.archetype);
            row.column_perks = (0..usize::from(o.columns))
                .map(|c| {
                    let col = lib.column_perks(id, c);
                    o.perks
                        .iter()
                        .enumerate()
                        .filter(|(_, k)| col.contains(&fate_meta::PerkId::of(k)))
                        .map(|(i, _)| i)
                        .collect()
                })
                .collect();
            row.pattern = true;
            rows.push((
                row,
                Target::Pattern(o.archetype.clone(), o.rarity, o.perks.clone()),
            ));
        }
        let patterns = world
            .get_resource::<craft::StorePatterns>()
            .filter(|_| store_mode)
            .map(|p| p.patterns.clone())
            .unwrap_or_default();
        for p in &patterns {
            let Some(def) = catalog.archetypes.get(&p.archetype) else {
                continue;
            };
            let Some(common) = craft::recipes()
                .iter()
                .find(|r| r.output == def.key && r.rarity == Rarity::Common)
            else {
                continue;
            };
            // The next rarity to unlock: above what is offered, or Uncommon
            // while the pattern is locked.
            let offered = offers
                .iter()
                .filter(|o| o.archetype == def.key)
                .map(|o| o.rarity)
                .max();
            let Some((&rarity, &utility)) = rules
                .craft_gate
                .iter()
                .find(|(r, _)| **r > offered.unwrap_or(Rarity::Common))
            else {
                continue;
            };
            let locked = if !p.unlocked {
                let more = rules
                    .file
                    .pattern_dismantles
                    .saturating_sub(p.dismantle_count);
                format!(
                    "Needs a pattern: dismantle {more} more {}",
                    if more == 1 { "copy" } else { "copies" }
                )
            } else {
                format!("Needs the {}", utility_name(utility))
            };
            let inputs: Vec<(String, u32)> = rules
                .craft_cost(&catalog, def, rarity)
                .into_iter()
                .map(|(m, g)| (Keys::solo().material_key(m), g))
                .collect();
            let mut row = self.row(
                world,
                v,
                &inv,
                &def.key,
                rarity,
                utility_name(utility),
                common.count,
                secs(common),
                &inputs,
                Some(locked),
            );
            row.pattern = true;
            rows.push((row, Target::Locked));
        }
        // Grouped by kind, parts first; within a kind, by name then rarity.
        let order = |k: &str| match k {
            "Parts" => 0,
            "Weapons" => 1,
            _ => 2,
        };
        rows.sort_by(|(x, _), (y, _)| {
            (order(&x.kind), &x.name, rarity_rank(&x.rarity)).cmp(&(
                order(&y.kind),
                &y.name,
                rarity_rank(&y.rarity),
            ))
        });
        let (crafts, targets): (Vec<CraftRow>, Vec<Target>) = rows.into_iter().unzip();
        let (spares, ids) = spares(&inv, store);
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
                            what: format!("{} × {}", r.count, material_name(defs, &r.output)),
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
            message: self.message.as_ref().map(|m| m.0.clone()),
            refused: self.message.as_ref().is_some_and(|m| m.1),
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
        if matches!(event, WorkbenchEvent::Close) {
            return;
        }
        self.message = Some(match self.apply_inner(world, event, store) {
            Ok(m) => (m, false),
            Err(e) => (e, true),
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
                let target = self.targets.get(*row).cloned().ok_or("No such craft.")?;
                let shown = self
                    .view
                    .crafts
                    .get(*row)
                    .cloned()
                    .ok_or("No such craft.")?;
                let before = world
                    .get_resource::<CraftQueue>()
                    .map_or(0, |q| q.delivered.len());
                let refused = |e: CraftError| format!("Can't craft: {}", plain_craft_error(&e));
                let (done, what) = match target {
                    Target::Locked => {
                        return Err(format!(
                            "Can't craft: {}.",
                            shown.locked.unwrap_or_else(|| "locked".into())
                        ));
                    }
                    Target::Recipe(id) => {
                        let r: &Recipe = craft::recipe(&id).ok_or("No such recipe.")?;
                        let done = craft::start_craft_in(world, r, r.station).map_err(refused)?;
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
                                .map_err(refused)?;
                        let names: Vec<&str> = perks
                            .iter()
                            .filter_map(|i| shown.perks.get(*i).map(|p| p.name.as_str()))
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
                let id = *self.spares.get(*n).ok_or("No such part.")?;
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
                            .map_err(|e| {
                                format!("Can't tune: {}.", plain_store_error(&e.to_string()))
                            })
                    } else {
                        sg.repair(id)
                            .map(|_| format!("Repaired {name} to 100 %."))
                            .map_err(|e| {
                                format!("Can't repair: {}.", plain_store_error(&e.to_string()))
                            })
                    }
                })
            }
            WorkbenchEvent::Close => Ok(String::new()),
        }
    }
}

fn rarity_rank(r: &str) -> usize {
    fate_ui::garage::RARITIES
        .iter()
        .position(|x| *x == r)
        .unwrap_or(9)
}

/// The spare parts (held, not fitted), with the store's tuning when it is
/// attached, and their item ids.
fn spares(inv: &Inventory, store: Option<&mut dyn MetaCall>) -> (Vec<SpareRow>, Vec<u64>) {
    let defs = MaterialDefs::builtin();
    let (rules, catalog, _) = fate_game::meta_bridge::solo_parts();
    let tuning: std::collections::BTreeMap<u64, Vec<(fate_meta::StatId, u8)>> = store
        .and_then(|s| match s.call(Call::Inventory) {
            Ok(Reply::Inventory(v)) => {
                Some(v.items.into_iter().map(|i| (i.id, i.tuning)).collect())
            }
            _ => None,
        })
        .unwrap_or_default();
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
            (None, Some("At the tuning cap".into()))
        } else {
            let per = rules.tune_cost.get(&i.rarity).copied().unwrap_or(0);
            match def.and_then(|d| d.tier_material.get(&i.rarity)) {
                Some(m) => {
                    let g = u32::from(level + 1) * per * catalog.unit_g(*m);
                    let key = Keys::solo().material_key(*m);
                    (Some(cost(inv, defs, &[(key, g)])), None)
                }
                None => (None, Some("Cannot be tuned".into())),
            }
        };
        let (repair_cost, repair_off) = if i.health >= 0.999 {
            (None, Some("Undamaged".into()))
        } else {
            match fate_game::garage::store::repair_bill(i) {
                Ok(b) => (Some(cost(inv, defs, &b)), None),
                Err(_) => (None, Some("Not repairable".into())),
            }
        };
        spares.push(SpareRow {
            name: fate_ui::garage::part_name(&i.archetype),
            icon: icon_of(&i.archetype),
            rarity: rarity_name(i.rarity),
            condition: i.health,
            perks: i
                .perks
                .iter()
                .map(|p| perk_choice(&p.perk_id).name)
                .collect(),
            tuning: (cap > 0).then_some((level, cap, stat_name)),
            tune_cost,
            tune_off,
            repair_cost,
            repair_off,
        });
        ids.push(i.instance_id);
    }
    (spares, ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_game::garage::store::StoreMode;
    use fate_game::meta_bridge::MetaRequests;
    use fate_meta::wire::Call;
    use fate_ui::workbench::{Prompts, WorkbenchScreen};

    const SHEET: &str = "panel.armour_sheet";

    /// A store-mode world for a scripted account: the sheet's pattern
    /// (unlocked with three perks, or `dismantled` of three so far), the
    /// account's utilities, and `materials` held.
    fn account(dismantled: u16, smelter: bool, materials: &[(&str, u32)]) -> World {
        let mut w = World::new();
        w.insert_resource(StoreMode(true));
        w.insert_resource(MetaRequests::new(7));
        let mut inv = Inventory::default();
        for (m, g) in materials {
            inv.materials.insert((*m).into(), *g);
        }
        w.insert_resource(inv);
        let mut utilities = fate_meta::Utility::Workbench.bit();
        if smelter {
            utilities |= fate_meta::Utility::Smelter.bit();
        }
        w.insert_resource(craft::StorePatterns {
            patterns: vec![fate_meta::PatternView {
                archetype: fate_meta::ArchetypeId::of(SHEET),
                unlocked: dismantled >= 3,
                dismantle_count: dismantled,
                unlocked_perks: if dismantled >= 3 {
                    [
                        "perk.panel.hardened",
                        "perk.panel.light_alloy",
                        "perk.panel.composite",
                    ]
                    .iter()
                    .map(|p| fate_meta::PerkId::of(p))
                    .collect()
                } else {
                    vec![]
                },
            }],
            utilities,
        });
        w
    }

    fn rows<'a>(v: &'a WorkbenchView, name: &str) -> Vec<&'a CraftRow> {
        v.crafts.iter().filter(|c| c.name == name).collect()
    }

    fn rich() -> Vec<(&'static str, u32)> {
        vec![
            ("mat.scrap_steel", 400_000),
            ("mat.copper_wire", 60_000),
            ("mat.polymer", 40_000),
            ("mat.aluminium", 40_000),
            ("mat.rubber", 40_000),
            ("mat.bauxite", 40_000),
        ]
    }

    #[test]
    fn offers_and_locks_follow_the_account() {
        // The pattern one dismantle short, no Smelter.
        let mut st = WorkbenchState::default();
        let v = st.view(&mut account(2, false, &[]), 0, None);
        let sheets = rows(&v, "Armour sheet");
        let uncommon = sheets.iter().find(|c| c.rarity == "Uncommon").unwrap();
        assert_eq!(
            uncommon.locked.as_deref(),
            Some("Needs a pattern: dismantle 1 more copy")
        );
        let alu = rows(&v, "Aluminium");
        assert_eq!(alu[0].locked.as_deref(), Some("Needs the Smelter"));
        assert_eq!(alu[0].kind, "Materials");
        assert_eq!(uncommon.kind, "Parts");
        // The kinds stay together, parts first.
        let kinds: Vec<&str> = v.crafts.iter().map(|c| c.kind.as_str()).collect();
        let mut sorted = kinds.clone();
        sorted.dedup();
        assert_eq!(sorted, ["Parts", "Materials"]);

        // Unlocked, still no Smelter: the Uncommon needs it.
        let mut st = WorkbenchState::default();
        let v = st.view(&mut account(3, false, &[]), 0, None);
        let u = rows(&v, "Armour sheet")
            .into_iter()
            .find(|c| c.rarity == "Uncommon")
            .unwrap()
            .clone();
        assert_eq!(u.locked.as_deref(), Some("Needs the Smelter"));

        // With the Smelter: the Uncommon offer, open, with its perks per
        // column and their effects; the Rare needs the Fabricator.
        let mut st = WorkbenchState::default();
        let v = st.view(&mut account(3, true, &[]), 0, None);
        let sheets = rows(&v, "Armour sheet");
        let u = sheets.iter().find(|c| c.rarity == "Uncommon").unwrap();
        assert_eq!(u.locked, None);
        assert!(u.pattern);
        assert_eq!(u.columns, 1);
        assert_eq!(u.perks.len(), 3);
        assert_eq!(u.perks[0].name, "Hardened");
        assert_eq!(u.perks[0].effect, "Durability ×1.15");
        assert_eq!(u.options(0).len(), 3, "all three are plate perks");
        assert_eq!(
            u.blocked(&u.default_perks()).as_deref(),
            Some("Not enough materials"),
            "nothing held"
        );
        assert!(u.cost.iter().all(|c| c.have == 0 && c.need > 0));
        let rare = sheets.iter().find(|c| c.rarity == "Rare").unwrap();
        assert_eq!(rare.locked.as_deref(), Some("Needs the Fabricator"));
        assert_eq!(rows(&v, "Aluminium")[0].locked, None);

        // Enough materials: it can go ahead.
        let mut st = WorkbenchState::default();
        let v = st.view(&mut account(3, true, &rich()), 0, None);
        let u = rows(&v, "Armour sheet")
            .into_iter()
            .find(|c| c.rarity == "Uncommon")
            .unwrap();
        assert_eq!(u.blocked(&u.default_perks()), None);
        assert!(u.cost.iter().all(|c| c.met()));
        assert!(!u.stats.is_empty(), "the sheet's numbers");
    }

    fn press(a: fate_ui::settings::Action) -> fate_ui::input::ActionState {
        let mut s = fate_ui::input::ActionState::default();
        s.pressed.insert(a);
        s
    }

    #[test]
    fn confirming_sends_one_store_craft_with_the_chosen_perk() {
        use fate_ui::settings::Action;
        let mut w = account(3, true, &rich());
        let mut st = WorkbenchState::default();
        let v = st.view(&mut w, 0, None);
        let row = v
            .crafts
            .iter()
            .position(|c| c.name == "Armour sheet" && c.rarity == "Uncommon")
            .unwrap();
        let mut screen = WorkbenchScreen {
            craft: row,
            perks: v.crafts[row].default_perks(),
            ..Default::default()
        };
        // Pick the second perk, ask, confirm.
        let mut events = vec![];
        for a in [Action::MenuRight, Action::MenuAccept] {
            events.extend(screen.handle(&press(a), &v));
        }
        assert!(events.is_empty(), "the confirm box first");
        events.extend(screen.handle(&press(Action::MenuAccept), &v));
        assert_eq!(events.len(), 1);
        for e in &events {
            st.apply(&mut w, e, None);
        }
        let calls: Vec<Call> = w
            .resource_mut::<MetaRequests>()
            .drain()
            .into_iter()
            .map(|r| r.call)
            .collect();
        assert_eq!(calls.len(), 1, "exactly one store call: {calls:?}");
        let Call::Craft { req } = &calls[0] else {
            panic!("not a craft: {:?}", calls[0]);
        };
        assert_eq!(req.archetype, fate_meta::ArchetypeId::of(SHEET));
        assert_eq!(req.rarity, Rarity::Uncommon);
        assert_eq!(
            req.perk_choices,
            vec![(0, fate_meta::PerkId::of("perk.panel.light_alloy"))]
        );
        let (msg, refused) = st.message.clone().unwrap();
        assert!(!refused);
        assert!(
            msg.starts_with("Crafting 1 × Uncommon Armour sheet (Light alloy)"),
            "{msg}"
        );
        // Drawn with the player's prompts, it shows the job.
        let v = st.view(&mut w, 0, None);
        assert_eq!(v.jobs.len(), 1);
        let _ = Prompts::default();
    }

    #[test]
    fn a_refusal_shows_its_reason() {
        // The store's answer, after the craft was sent.
        let mut w = account(3, true, &rich());
        w.insert_resource(fate_game::inventory_store::StoreCalls {
            notices: vec!["panel.armour_sheet: the store refused (insufficient materials)".into()],
            ..Default::default()
        });
        let mut st = WorkbenchState::default();
        let v = st.view(&mut w, 0, None);
        assert_eq!(
            v.message.as_deref(),
            Some("The store refused the craft: you do not have enough materials.")
        );
        assert!(v.refused);
        // Refused before it is sent: too little held.
        let mut w = account(3, true, &[("mat.scrap_steel", 1_000)]);
        let mut st = WorkbenchState::default();
        let v = st.view(&mut w, 0, None);
        let row = v
            .crafts
            .iter()
            .position(|c| c.name == "Armour sheet" && c.rarity == "Uncommon")
            .unwrap();
        st.apply(
            &mut w,
            &WorkbenchEvent::Craft {
                row,
                perks: vec![0],
            },
            None,
        );
        let (msg, refused) = st.message.clone().unwrap();
        assert!(refused);
        assert!(
            msg.starts_with("Can't craft: Not enough ")
                && msg.contains("Scrap steel (have 1.0 kg, need 18.0 kg)"),
            "{msg}"
        );
        assert!(
            w.resource_mut::<MetaRequests>().drain().is_empty(),
            "nothing sent"
        );
        // A locked row says why.
        let mut w = account(2, false, &rich());
        let mut st = WorkbenchState::default();
        let v = st.view(&mut w, 0, None);
        let row = v.crafts.iter().position(|c| c.locked.is_some()).unwrap();
        st.apply(&mut w, &WorkbenchEvent::Craft { row, perks: vec![] }, None);
        assert!(st.message.unwrap().0.starts_with("Can't craft: Needs"));
    }
}
