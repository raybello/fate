//! Crafting at a station (FATE-35, spec 06b §15): recipes from
//! `data/recipes/*.ron`, checked and spent against the [`Inventory`], and the
//! repair cost of a damaged part.
//!
//! [`can_craft`] and [`craft`] are plain functions over an inventory. In play,
//! a [`CraftQueue`] job waits the recipe's `time_s` at the workbench and then
//! delivers its items (see [`install`]).

use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::{App, FixedUpdate, Tick};
use serde::Deserialize;

use crate::items::{Inventory, ItemInstance, MaterialDefs, item_flags};

/// Every recipe file, compiled in: (repo path, text).
pub const RECIPE_FILES: &[(&str, &str)] = &[
    (
        "data/recipes/panel_armour_sheet.ron",
        include_str!("../../../data/recipes/panel_armour_sheet.ron"),
    ),
    (
        "data/recipes/refine_aluminium.ron",
        include_str!("../../../data/recipes/refine_aluminium.ron"),
    ),
    (
        "data/recipes/refine_copper_ingot.ron",
        include_str!("../../../data/recipes/refine_copper_ingot.ron"),
    ),
    (
        "data/recipes/refine_lithium.ron",
        include_str!("../../../data/recipes/refine_lithium.ron"),
    ),
    (
        "data/recipes/refine_microchip.ron",
        include_str!("../../../data/recipes/refine_microchip.ron"),
    ),
    (
        "data/recipes/refine_rare_earth_magnet.ron",
        include_str!("../../../data/recipes/refine_rare_earth_magnet.ron"),
    ),
    (
        "data/recipes/refine_silicon_wafer.ron",
        include_str!("../../../data/recipes/refine_silicon_wafer.ron"),
    ),
    (
        "data/recipes/tire_all_terrain.ron",
        include_str!("../../../data/recipes/tire_all_terrain.ron"),
    ),
    (
        "data/recipes/tire_street.ron",
        include_str!("../../../data/recipes/tire_street.ron"),
    ),
    (
        "data/recipes/winch_basic.ron",
        include_str!("../../../data/recipes/winch_basic.ron"),
    ),
];

/// `data/crafting.ron`, compiled in.
pub const CRAFTING: (&str, &str) = (
    "data/crafting.ron",
    include_str!("../../../data/crafting.ron"),
);

/// Where a recipe is made, and the recipe format: shared with the store
/// (`fate_meta::craft`, FATE-45), so both read `data/recipes` the same way.
pub use fate_meta::craft::{Recipe, Station};

/// Ticks a recipe takes at the fixed step.
pub trait RecipeTicks {
    /// Ticks the craft takes.
    fn ticks(&self) -> u32;
}

impl RecipeTicks for Recipe {
    fn ticks(&self) -> u32 {
        (self.time_s * fate_core::TICK_HZ as f32).round() as u32
    }
}

/// `data/crafting.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CraftRules {
    /// Format version (1).
    pub version: u32,
    /// Crafting and part swaps happen within this distance of a workbench, m.
    pub workbench_radius_m: f32,
    /// Repair cost as a fraction of the part's material bill, at full damage.
    pub repair_fraction: f32,
}

impl CraftRules {
    /// Parses and validates the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported version {}", r.version));
        }
        if r.workbench_radius_m.is_nan()
            || r.workbench_radius_m <= 0.0
            || !(0.0..=1.0).contains(&r.repair_fraction)
        {
            return Err("radius must be positive and the repair fraction in 0..=1".into());
        }
        Ok(r)
    }

    /// The compiled-in file.
    pub fn builtin() -> &'static Self {
        static RULES: OnceLock<CraftRules> = OnceLock::new();
        RULES.get_or_init(|| Self::parse(CRAFTING.1).expect("data/crafting.ron"))
    }
}

/// Every compiled-in recipe.
pub fn recipes() -> &'static [Recipe] {
    static LIB: OnceLock<Vec<Recipe>> = OnceLock::new();
    LIB.get_or_init(|| {
        let defs = MaterialDefs::builtin();
        RECIPE_FILES
            .iter()
            .map(|(p, t)| {
                Recipe::parse(t, |m| defs.get(m).is_some()).unwrap_or_else(|e| panic!("{p}: {e}"))
            })
            .collect()
    })
}

/// A recipe by id.
pub fn recipe(id: &str) -> Option<&'static Recipe> {
    recipes().iter().find(|r| r.id == id)
}

/// The recipe that makes `archetype` (its material bill, for repairs).
pub fn recipe_for(archetype: &str) -> Option<&'static Recipe> {
    recipes().iter().find(|r| r.output == archetype)
}

/// Why a craft, swap or repair was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CraftError {
    /// Not enough of a material: (id, grams needed, grams held).
    Missing(Vec<(String, u32, u32)>),
    /// The recipe needs another station.
    WrongStation {
        /// Station the recipe needs.
        needs: Station,
        /// Station offered.
        at: Station,
    },
    /// The recipe needs a pattern (FATE-45).
    NeedsPattern,
    /// Not within the workbench radius, and no field toolkit.
    NotAtWorkbench,
    /// No such recipe, item, vehicle or part.
    Unknown(String),
    /// The part cannot go where it was asked to.
    Incompatible(String),
    /// Nothing to repair.
    Undamaged,
    /// The perks asked for are not one per column from the pattern's
    /// unlocked perks.
    Perks(String),
}

impl std::fmt::Display for CraftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(m) => {
                let list: Vec<String> = m
                    .iter()
                    .map(|(id, need, have)| format!("{id} {have}/{need} g"))
                    .collect();
                write!(f, "not enough materials: {}", list.join(", "))
            }
            Self::WrongStation { needs, at } => write!(f, "needs a {needs:?}, not a {at:?}"),
            Self::NeedsPattern => write!(f, "needs a pattern"),
            Self::NotAtWorkbench => write!(f, "not at a workbench"),
            Self::Unknown(s) => write!(f, "unknown {s}"),
            Self::Incompatible(s) => write!(f, "incompatible: {s}"),
            Self::Undamaged => write!(f, "nothing to repair"),
            Self::Perks(s) => write!(f, "perks: {s}"),
        }
    }
}

impl std::error::Error for CraftError {}

/// What `inv` lacks for `inputs`, if anything.
pub fn missing(inv: &Inventory, inputs: &[(String, u32)]) -> Vec<(String, u32, u32)> {
    inputs
        .iter()
        .filter(|(m, g)| inv.grams(m) < *g)
        .map(|(m, g)| (m.clone(), *g, inv.grams(m)))
        .collect()
}

/// Whether `inv` can pay for `recipe` at `station`.
pub fn can_craft(inv: &Inventory, recipe: &Recipe, station: Station) -> Result<(), CraftError> {
    if recipe.station != station {
        return Err(CraftError::WrongStation {
            needs: recipe.station,
            at: station,
        });
    }
    if recipe.requires_pattern {
        return Err(CraftError::NeedsPattern);
    }
    let m = missing(inv, &recipe.inputs);
    if !m.is_empty() {
        return Err(CraftError::Missing(m));
    }
    Ok(())
}

/// Spends `recipe`'s inputs from `inv` and adds its items (`count` of them,
/// flagged `CRAFTED`, full health, no perk rolls). Returns the new items.
pub fn craft(
    inv: &mut Inventory,
    recipe: &Recipe,
    station: Station,
) -> Result<Vec<ItemInstance>, CraftError> {
    can_craft(inv, recipe, station)?;
    for (m, g) in &recipe.inputs {
        let ok = inv.take_material(m, *g);
        debug_assert!(ok, "checked by can_craft");
    }
    let mut out = Vec::with_capacity(recipe.count as usize);
    for _ in 0..recipe.count {
        let id = inv.add_item(ItemInstance {
            instance_id: 0,
            archetype: recipe.output.clone(),
            rarity: recipe.rarity,
            perks: Vec::new(),
            health: 1.0,
            flags: item_flags::CRAFTED,
        });
        out.push(inv.items.last().cloned().expect("just added"));
        debug_assert_eq!(out.last().map(|i| i.instance_id), Some(id));
    }
    Ok(out)
}

/// The materials that restore a part of `archetype` from `health` (0 to 1)
/// to full: `repair_fraction` of its recipe's per-item inputs, times the
/// missing fraction, rounded up to whole grams.
pub fn repair_cost(archetype: &str, health: f32) -> Result<Vec<(String, u32)>, CraftError> {
    let r = recipe_for(archetype)
        .ok_or_else(|| CraftError::Unknown(format!("recipe for {archetype}")))?;
    let missing = 1.0 - fate_meta::craft::micro(health.clamp(0.0, 1.0));
    if missing <= 0.0 {
        return Err(CraftError::Undamaged);
    }
    // The store's formula (fate_meta::craft::repair_cost), on grams.
    Ok(fate_meta::craft::repair_cost(
        &r.inputs,
        r.count,
        missing,
        CraftRules::builtin().repair_fraction,
    ))
}

/// Repairs an inventory item to full health, spending [`repair_cost`].
/// Returns what was spent.
pub fn repair_item(
    inv: &mut Inventory,
    instance_id: u64,
) -> Result<Vec<(String, u32)>, CraftError> {
    let (archetype, health) = inv
        .items
        .iter()
        .find(|i| i.instance_id == instance_id)
        .map(|i| (i.archetype.clone(), i.health))
        .ok_or_else(|| CraftError::Unknown(format!("item {instance_id}")))?;
    let cost = repair_cost(&archetype, health)?;
    pay(inv, &cost)?;
    if let Some(i) = inv.items.iter_mut().find(|i| i.instance_id == instance_id) {
        i.health = 1.0;
    }
    Ok(cost)
}

/// Takes `cost` from `inv`, or nothing if it falls short.
pub fn pay(inv: &mut Inventory, cost: &[(String, u32)]) -> Result<(), CraftError> {
    let m = missing(inv, cost);
    if !m.is_empty() {
        return Err(CraftError::Missing(m));
    }
    for (id, g) in cost {
        inv.take_material(id, *g);
    }
    Ok(())
}

/// A craft in progress at a station.
#[derive(Clone, Debug, PartialEq)]
pub struct CraftJob {
    /// Recipe id.
    pub recipe: String,
    /// Tick it finishes on.
    pub done_tick: u32,
    /// In store mode (FATE-136): the store's craft for this job.
    pub store: Option<StoreJob>,
}

/// A job's craft in the store.
#[derive(Clone, Debug, PartialEq)]
pub struct StoreJob {
    /// The `craft` request.
    pub request: fate_meta::RequestId,
    /// The items the store made, once it answered.
    pub items: Option<Vec<u64>>,
    /// The rarity crafted, when not the recipe's (a pattern craft).
    pub rarity: Option<fate_meta::Rarity>,
}

/// The store's patterns for the account and the utilities it has, from the
/// last refresh (store mode, FATE-136): what the workbench may offer
/// beyond the Common recipes.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct StorePatterns {
    /// The account's patterns.
    pub patterns: Vec<fate_meta::PatternView>,
    /// The account's utilities (`Utility::bit` flags).
    pub utilities: u32,
}

/// A craft the workbench can offer from an unlocked pattern (store mode):
/// the archetype at a rarity the account's utilities allow, its cost and
/// the perks it may choose.
#[derive(Clone, Debug, PartialEq)]
pub struct PatternOffer {
    /// The archetype's key (`"tire.street"`).
    pub archetype: String,
    /// The rarity it is crafted at.
    pub rarity: fate_meta::Rarity,
    /// The Common recipe behind it (its time and count).
    pub recipe: String,
    /// The store's cost, grams by material key.
    pub inputs: Vec<(String, u32)>,
    /// Perks to choose: one per column.
    pub columns: u8,
    /// The pattern's unlocked perks, by key.
    pub perks: Vec<String>,
}

/// What the workbench can craft from the account's unlocked patterns, above
/// Common (store mode; nothing otherwise). Each comes at every rarity the
/// account's utilities unlock (`craft_gate`), when the pattern has a perk
/// for every column.
pub fn pattern_offers(world: &World) -> Vec<PatternOffer> {
    if !crate::inventory_store::active(world) {
        return vec![];
    }
    let Some(sp) = world.get_resource::<StorePatterns>() else {
        return vec![];
    };
    let (rules, catalog, _) = crate::meta_bridge::solo_parts();
    let keys = crate::garage::store::Keys::solo();
    let mut out = vec![];
    for p in sp.patterns.iter().filter(|p| p.unlocked) {
        let Some(def) = catalog.archetypes.get(&p.archetype) else {
            continue;
        };
        let Some(common) = recipes()
            .iter()
            .find(|r| r.output == def.key && r.rarity == fate_meta::Rarity::Common)
        else {
            continue;
        };
        let perks: Vec<String> = p
            .unlocked_perks
            .iter()
            .filter_map(|id| keys.perk_key(*id))
            .collect();
        for (&rarity, &utility) in &rules.craft_gate {
            if rarity == fate_meta::Rarity::Common || sp.utilities & utility.bit() == 0 {
                continue;
            }
            let columns = rules.perk_columns.get(&rarity).copied().unwrap_or(0);
            if usize::from(columns) > perks.len() {
                continue;
            }
            out.push(PatternOffer {
                archetype: def.key.clone(),
                rarity,
                recipe: common.id.clone(),
                inputs: rules
                    .craft_cost(&catalog, def, rarity)
                    .into_iter()
                    .map(|(m, g)| (keys.material_key(m), g))
                    .collect(),
                columns,
                perks: perks.clone(),
            });
        }
    }
    out
}

/// Starts a pattern craft through the store (store mode, FATE-136):
/// `archetype` at `rarity` with `perks`, one per column from the pattern's
/// unlocked perks. The store checks the pattern, the utilities and the
/// perks and debits the materials; the items arrive with the job's
/// delivery tick, as for a recipe. Returns the delivery tick.
pub fn start_pattern_craft_in(
    world: &mut World,
    archetype: &str,
    rarity: fate_meta::Rarity,
    perks: &[&str],
) -> Result<u32, CraftError> {
    let offer = pattern_offers(world)
        .into_iter()
        .find(|o| o.archetype == archetype && o.rarity == rarity)
        .ok_or(CraftError::NeedsPattern)?;
    let mut seen = std::collections::BTreeSet::new();
    if perks.len() != usize::from(offer.columns)
        || perks
            .iter()
            .any(|p| !offer.perks.iter().any(|q| q == p) || !seen.insert(*p))
    {
        return Err(CraftError::Perks(format!(
            "{} distinct of {:?}",
            offer.columns, offer.perks
        )));
    }
    let m = missing(world.resource::<Inventory>(), &offer.inputs);
    if !m.is_empty() {
        return Err(CraftError::Missing(m));
    }
    let r = recipe(&offer.recipe).ok_or_else(|| CraftError::Unknown(offer.recipe.clone()))?;
    let tick = world.get_resource::<Tick>().map_or(0, |t| t.0);
    world.init_resource::<CraftQueue>();
    crate::inventory_store::flush_claim(world);
    let perk_choices: Vec<(u8, fate_meta::PerkId)> = perks
        .iter()
        .enumerate()
        .map(|(c, p)| (c as u8, fate_meta::PerkId::of(p)))
        .collect();
    let request = world
        .resource_mut::<crate::meta_bridge::MetaRequests>()
        .push(tick, 0, |request_id| fate_meta::wire::Call::Craft {
            req: fate_meta::CraftRequest {
                request_id,
                archetype: fate_meta::ArchetypeId::of(archetype),
                rarity,
                perk_choices,
            },
        });
    let mut inv = world.resource_mut::<Inventory>();
    for (m, g) in &offer.inputs {
        inv.take_material(m, *g);
    }
    let done = tick + r.ticks();
    world.resource_mut::<CraftQueue>().jobs.push(CraftJob {
        recipe: r.id.clone(),
        done_tick: done,
        store: Some(StoreJob {
            request,
            items: None,
            rarity: Some(rarity),
        }),
    });
    Ok(done)
}

/// Crafts waiting for their time. [`start_craft`] spends the materials up
/// front; the items arrive when the job finishes.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct CraftQueue {
    /// Jobs in start order.
    pub jobs: Vec<CraftJob>,
    /// Items delivered so far (instance ids), for the HUD and tests.
    pub delivered: Vec<u64>,
}

/// Spends `recipe`'s materials now and queues its items for `time_s` later.
pub fn start_craft(
    inv: &mut Inventory,
    queue: &mut CraftQueue,
    recipe: &Recipe,
    station: Station,
    tick: u32,
) -> Result<u32, CraftError> {
    can_craft(inv, recipe, station)?;
    for (m, g) in &recipe.inputs {
        inv.take_material(m, *g);
    }
    let done = tick + recipe.ticks();
    queue.jobs.push(CraftJob {
        recipe: recipe.id.clone(),
        done_tick: done,
        store: None,
    });
    Ok(done)
}

/// [`start_craft`] on the world. In store mode (FATE-136) the pending
/// scavenge claim goes first, so the store has every gram the local check
/// counted, then the store's `craft`: the store spends the materials and
/// makes the items, which arrive with the job's delivery tick. A refused
/// craft is dropped with a notice (`inventory_store::StoreCalls`).
pub fn start_craft_in(
    world: &mut World,
    recipe: &Recipe,
    station: Station,
) -> Result<u32, CraftError> {
    let tick = world.get_resource::<Tick>().map_or(0, |t| t.0);
    world.init_resource::<CraftQueue>();
    if !crate::inventory_store::active(world) {
        return world.resource_scope(|world, mut inv: Mut<Inventory>| {
            let mut q = world.resource_mut::<CraftQueue>();
            start_craft(&mut inv, &mut q, recipe, station, tick)
        });
    }
    can_craft(world.resource::<Inventory>(), recipe, station)?;
    // A refining recipe makes a material: the store's `refine`.
    let refines = MaterialDefs::builtin().get(&recipe.output).is_some();
    let (_, catalog, _) = crate::meta_bridge::solo_parts();
    if !refines
        && !catalog
            .archetypes
            .contains_key(&fate_meta::ArchetypeId::of(&recipe.output))
    {
        return Err(CraftError::Unknown(format!(
            "{} is not an item the store knows",
            recipe.output
        )));
    }
    crate::inventory_store::flush_claim(world);
    let request = world
        .resource_mut::<crate::meta_bridge::MetaRequests>()
        .push(tick, 0, |request_id| {
            if refines {
                fate_meta::wire::Call::Refine {
                    req: request_id,
                    recipe: recipe.id.clone(),
                }
            } else {
                fate_meta::wire::Call::Craft {
                    req: fate_meta::CraftRequest {
                        request_id,
                        archetype: fate_meta::ArchetypeId::of(&recipe.output),
                        rarity: recipe.rarity,
                        perk_choices: vec![],
                    },
                }
            }
        });
    // Spent here too, so the next check counts what is left; the refresh
    // after the store's answer sets the store's amounts.
    let mut inv = world.resource_mut::<Inventory>();
    for (m, g) in &recipe.inputs {
        inv.take_material(m, *g);
    }
    let done = tick + recipe.ticks();
    world.resource_mut::<CraftQueue>().jobs.push(CraftJob {
        recipe: recipe.id.clone(),
        done_tick: done,
        store: Some(StoreJob {
            request,
            items: None,
            rarity: None,
        }),
    });
    Ok(done)
}

/// Delivers finished jobs into the inventory (after the physics step).
pub fn deliver(tick: Res<Tick>, mut queue: ResMut<CraftQueue>, mut inv: ResMut<Inventory>) {
    let t = tick.0;
    // A store job waits for the store's answer as well as its time.
    let (done, wait): (Vec<CraftJob>, Vec<CraftJob>) = std::mem::take(&mut queue.jobs)
        .into_iter()
        .partition(|j| j.done_tick <= t && j.store.as_ref().is_none_or(|s| s.items.is_some()));
    queue.jobs = wait;
    for job in done {
        let Some(r) = recipe(&job.recipe) else {
            continue;
        };
        if let Some((ids, rarity)) = job.store.and_then(|s| Some((s.items?, s.rarity))) {
            // The store's items, under their store ids (the refresh after
            // its answer brings their perks).
            for id in ids {
                inv.items.push(ItemInstance {
                    instance_id: id,
                    archetype: r.output.clone(),
                    rarity: rarity.unwrap_or(r.rarity),
                    perks: Vec::new(),
                    health: 1.0,
                    flags: item_flags::CRAFTED,
                });
                inv.next_instance = inv.next_instance.max(id);
                queue.delivered.push(id);
            }
            continue;
        }
        for _ in 0..r.count {
            let id = inv.add_item(ItemInstance {
                instance_id: 0,
                archetype: r.output.clone(),
                rarity: r.rarity,
                perks: Vec::new(),
                health: 1.0,
                flags: item_flags::CRAFTED,
            });
            queue.delivered.push(id);
        }
    }
}

/// Adds the craft queue and its delivery system (after the physics step).
/// Needs an [`Inventory`] (see [`crate::scavenge::install`]).
pub fn install(app: &mut App) {
    app.world.init_resource::<CraftQueue>();
    app.fixed.add_systems(
        deliver
            .in_set(crate::physics::PostStep::Meta)
            .in_set(FixedUpdate),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::Rarity;

    fn stocked() -> Inventory {
        let mut inv = Inventory::default();
        for (m, g) in [
            ("mat.rubber", 7000),
            ("mat.scrap_steel", 24000),
            ("mat.polymer", 1500),
        ] {
            inv.add_material(m, g, 5_000_000);
        }
        inv
    }

    #[test]
    fn every_recipe_file_is_listed_and_parses() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/recipes");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("data/recipes")
            .flatten()
            .map(|e| format!("data/recipes/{}", e.file_name().to_string_lossy()))
            .filter(|p| p.ends_with(".ron"))
            .collect();
        on_disk.sort();
        let listed: Vec<String> = RECIPE_FILES.iter().map(|(p, _)| p.to_string()).collect();
        assert_eq!(on_disk, listed);
        // Outputs are parts, materials (refining, FATE-45) or the data-only
        // winch.
        let lib = crate::content::library().expect("parts");
        let mats = MaterialDefs::builtin();
        for r in recipes() {
            assert!(
                r.output == "winch.basic"
                    || lib.part(&r.output).is_some()
                    || mats.get(&r.output).is_some(),
                "{}",
                r.id
            );
        }
        assert_eq!(CraftRules::builtin().workbench_radius_m, 10.0);
    }

    #[test]
    fn crafting_spends_the_inputs_and_makes_a_set() {
        let mut inv = stocked();
        let r = recipe("recipe.tire.all_terrain.common").expect("recipe");
        let items = craft(&mut inv, r, Station::Workbench).expect("craft");
        assert_eq!(items.len(), 4);
        assert!(
            items
                .iter()
                .all(|i| i.archetype == "tire.all_terrain" && i.flags == item_flags::CRAFTED)
        );
        assert_eq!(inv.grams("mat.rubber"), 1000);
        assert_eq!(inv.grams("mat.scrap_steel"), 22500);
        assert_eq!(inv.grams("mat.polymer"), 1000);
    }

    #[test]
    fn not_enough_materials_is_an_error_and_spends_nothing() {
        let mut inv = stocked();
        inv.take_material("mat.rubber", 2000);
        let before = inv.clone();
        let r = recipe("recipe.tire.all_terrain.common").expect("recipe");
        let e = craft(&mut inv, r, Station::Workbench).unwrap_err();
        assert_eq!(
            e,
            CraftError::Missing(vec![("mat.rubber".into(), 6000, 5000)])
        );
        assert_eq!(inv, before);
        assert!(matches!(
            can_craft(&before, r, Station::Smelter),
            Err(CraftError::WrongStation { .. })
        ));
    }

    #[test]
    fn repair_costs_30_percent_of_the_bill_times_the_damage() {
        // A tyre at 40 % health: 0.3 × 0.6 × (6000, 1500, 500) / 4 per tyre.
        let cost = repair_cost("tire.all_terrain", 0.4).expect("cost");
        assert_eq!(
            cost,
            vec![
                ("mat.rubber".into(), 270),
                ("mat.scrap_steel".into(), 68),
                ("mat.polymer".into(), 23)
            ]
        );
        assert_eq!(
            repair_cost("tire.all_terrain", 1.0),
            Err(CraftError::Undamaged)
        );
        let mut inv = stocked();
        let id = inv.add_item(ItemInstance {
            instance_id: 0,
            archetype: "tire.all_terrain".into(),
            rarity: Rarity::Common,
            perks: vec![],
            health: 0.4,
            flags: 0,
        });
        let spent = repair_item(&mut inv, id).expect("repair");
        assert_eq!(spent, cost);
        assert_eq!(inv.grams("mat.rubber"), 7000 - 270);
        assert_eq!(inv.items[0].health, 1.0);
    }
}
