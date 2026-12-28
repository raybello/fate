//! Crafting rules shared by the store engine and the game's workbench
//! (FATE-45, spec 07a §4 and 06b §15): the recipe format, stations and the
//! repair formula. fate-game's offline workbench (Mission 1) and the store
//! call the same functions, so a repair or a craft costs the same grams in
//! both.

use serde::{Deserialize, Serialize};

use crate::*;

/// Where a recipe is made. Each station is a settlement utility.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Station {
    /// The camp workbench: Common parts (Mission 1).
    Workbench,
    /// The smelter: Uncommon, and refining ore (Mission 2).
    Smelter,
    /// The fabricator: Rare, chips and wafers (Mission 3).
    Fabricator,
    /// The foundry: Legendary (Mission 4).
    Foundry,
}

impl Station {
    /// The utility that provides this station.
    pub fn utility(self) -> Utility {
        match self {
            Station::Workbench => Utility::Workbench,
            Station::Smelter => Utility::Smelter,
            Station::Fabricator => Utility::Fabricator,
            Station::Foundry => Utility::Foundry,
        }
    }
}

fn one() -> u32 {
    1
}

/// One `data/recipes/*.ron` file (06b §15, plus `count`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// Format version (1).
    pub version: u32,
    /// Id, `recipe.<output>.<rarity>`.
    pub id: String,
    /// What it makes: a part id (`data/parts`) or a material id (a
    /// refining recipe).
    pub output: String,
    /// Items (or material units) made per craft.
    #[serde(default = "one")]
    pub count: u32,
    /// Tier of the output.
    pub rarity: Rarity,
    /// Station needed.
    pub station: Station,
    /// Materials spent: (material id, grams).
    pub inputs: Vec<(String, u32)>,
    /// Crafting time, s.
    pub time_s: f32,
    /// Needs the output's pattern.
    pub requires_pattern: bool,
}

impl Recipe {
    /// Parses and validates a recipe against the known material keys.
    pub fn parse(text: &str, known_material: impl Fn(&str) -> bool) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported version {}", r.version));
        }
        if r.count == 0 || r.inputs.is_empty() || r.time_s.is_nan() || r.time_s < 0.0 {
            return Err(format!("{}: count, inputs and time must be set", r.id));
        }
        for (m, g) in &r.inputs {
            if !known_material(m) {
                return Err(format!("{}: unknown material {m}", r.id));
            }
            if *g == 0 {
                return Err(format!("{}: {m} needs a positive amount", r.id));
            }
        }
        Ok(r)
    }
}

/// A data float as the decimal it stands for: rounded to a millionth.
pub fn micro(x: f32) -> f64 {
    (f64::from(x) * 1e6).round() / 1e6
}

/// What repairing an item of archetype `def` at `rarity`, now at
/// `condition` per mille, costs: the [`repair_cost`] of its craft bill.
/// That is its recipe's (`base_cost`) when it has one, else its material
/// bill (`repair_bill`, FATE-31's bill for its kind and mass, FATE-136),
/// at the rarity's cost either way. An archetype with neither is
/// [`MetaError::Locked`]. The store's `repair` and the game's garage card
/// (FATE-98) both call this, so the card's bill and lock are the store's.
pub fn repair_bill(
    catalog: &Catalog,
    rules: &MetaRules,
    def: &ArchetypeDef,
    rarity: Rarity,
    condition: u16,
) -> Result<Vec<(MaterialId, u32)>, MetaError> {
    let missing = f64::from(1000 - condition.min(1000)) / 1000.0;
    if !def.base_cost.is_empty() {
        return Ok(repair_cost(
            &rules.craft_cost(catalog, def, rarity),
            def.craft_count,
            missing,
            rules.repair_fraction,
        ));
    }
    if def.repair_bill.is_empty() {
        return Err(MetaError::Locked);
    }
    // The bill stands in for a one-item recipe, at the rarity's cost.
    let as_recipe = ArchetypeDef {
        base_cost: def.repair_bill.clone(),
        craft_count: 1,
        ..def.clone()
    };
    Ok(repair_cost(
        &rules.craft_cost(catalog, &as_recipe, rarity),
        1,
        missing,
        rules.repair_fraction,
    ))
}

/// The grams salvaging one item gives of a material it costs `share`
/// grams of: `fraction` of it, rounded down to whole grams. Like
/// [`repair_cost`], the amount rounds to a microgram first, so f32 noise in
/// the data (0.3 is not exact) cannot push it a gram up, past a repair from
/// empty (FATE-136); the fraction is taken to a millionth, as there.
pub fn salvage_grams(share: f64, fraction: f32) -> u32 {
    ((share * micro(fraction) * 1e6).round() / 1e6).floor() as u32
}

/// The materials that repair one item: `fraction` of its share of a craft
/// (`inputs` make `count` items), times the `missing` condition (0 to 1),
/// rounded up to whole grams. Amounts round to a microgram first, so f32
/// noise in the data (0.3 is not exact) cannot push a whole gram up.
pub fn repair_cost<K: Clone>(
    inputs: &[(K, u32)],
    count: u32,
    missing: f64,
    fraction: f32,
) -> Vec<(K, u32)> {
    if missing <= 0.0 {
        return vec![];
    }
    let k = micro(fraction) * missing / f64::from(count.max(1));
    inputs
        .iter()
        .map(|(m, g)| {
            let exact = (f64::from(*g) * k * 1e6).round() / 1e6;
            (m.clone(), exact.ceil() as u32)
        })
        .filter(|(_, g)| *g > 0)
        .collect()
}
