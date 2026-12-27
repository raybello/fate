//! Materials, items and the local inventory (FATE-34, spec 06b §14).
//!
//! Materials are counted in grams in [`Inventory::materials`], keyed by the
//! ids in `data/materials_items.ron`. Items are [`ItemInstance`]s, whose shape
//! is fixed now so Phase 2 can fill in rarity and perk rolls (see
//! `docs/specs/item-model.md`).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use bevy_ecs::prelude::Resource;
use fate_world::Material;
use serde::{Deserialize, Serialize};

/// `data/materials_items.ron`, compiled in.
pub const MATERIALS_ITEMS: (&str, &str) = (
    "data/materials_items.ron",
    include_str!("../../../data/materials_items.ron"),
);

/// `data/scavenging.ron`, compiled in.
pub const SCAVENGING: (&str, &str) = (
    "data/scavenging.ron",
    include_str!("../../../data/scavenging.ron"),
);

/// Item rarity tiers (the tiers of `data/rarity.ron`).
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Rarity {
    /// Scavenged and crafted basics.
    #[default]
    Common,
    /// One random perk column.
    Uncommon,
    /// Two random perk columns.
    Rare,
    /// Legendary.
    Legendary,
    /// Exotic.
    Exotic,
}

/// One crafting material.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialDef {
    /// Id, `mat.<name>`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Tier.
    pub tier: Rarity,
    /// Grams in one unit (loot tables count units).
    pub unit_g: u32,
    /// The voxel material mining turns into this item.
    pub from_voxel: Option<Material>,
    /// Icon id in `data/icons.ron`, `material.<name>` (FATE-112).
    pub icon: String,
}

/// The whole of `data/materials_items.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialDefs {
    /// Format version (1).
    pub version: u32,
    /// Every material.
    pub materials: Vec<MaterialDef>,
}

impl MaterialDefs {
    /// Parses and validates the file: version 1, unique ids, positive unit
    /// masses, at most one item per voxel material.
    pub fn parse(text: &str) -> Result<Self, String> {
        let d: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if d.version != 1 {
            return Err(format!("unsupported version {}", d.version));
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut voxels = std::collections::BTreeSet::new();
        for m in &d.materials {
            if !m.id.starts_with("mat.") {
                return Err(format!("{}: ids start with mat.", m.id));
            }
            if !seen.insert(m.id.clone()) {
                return Err(format!("{}: duplicate id", m.id));
            }
            if m.unit_g == 0 {
                return Err(format!("{}: unit_g must be positive", m.id));
            }
            if let Some(v) = m.from_voxel
                && !voxels.insert(v)
            {
                return Err(format!("{}: {v:?} already maps to another item", m.id));
            }
        }
        Ok(d)
    }

    /// The compiled-in file.
    pub fn builtin() -> &'static Self {
        static DEFS: OnceLock<MaterialDefs> = OnceLock::new();
        DEFS.get_or_init(|| Self::parse(MATERIALS_ITEMS.1).expect("data/materials_items.ron"))
    }

    /// A material by id.
    pub fn get(&self, id: &str) -> Option<&MaterialDef> {
        self.materials.iter().find(|m| m.id == id)
    }

    /// The item a voxel material mines into.
    pub fn for_voxel(&self, v: Material) -> Option<&MaterialDef> {
        self.materials.iter().find(|m| m.from_voxel == Some(v))
    }
}

/// `data/scavenging.ron`: interaction distances, times and inventory caps.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScavengeRules {
    /// Format version (1).
    pub version: u32,
    /// Hold Interact this long to scavenge, s.
    pub scavenge_hold_s: f32,
    /// Maximum distance from the player to the node, m.
    pub scavenge_range_m: f32,
    /// Pickups within this distance are collected, m.
    pub pickup_radius_m: f32,
    /// Delay before a new pickup can be collected, s.
    pub pickup_delay_s: f32,
    /// Delay before cargo that fell out of a bed can be collected, s.
    pub cargo_pickup_delay_s: f32,
    /// Inventory cap per material, g.
    pub material_cap_g: u32,
    /// Plausibility guard per material, kg per minute.
    pub yield_cap_kg_per_min: f32,
}

impl ScavengeRules {
    /// Parses and validates the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported version {}", r.version));
        }
        let positive = [
            r.scavenge_hold_s,
            r.scavenge_range_m,
            r.pickup_radius_m,
            r.yield_cap_kg_per_min,
        ];
        if positive.iter().any(|v| v.is_nan() || *v <= 0.0)
            || r.pickup_delay_s < 0.0
            || r.cargo_pickup_delay_s < 0.0
            || r.material_cap_g == 0
        {
            return Err("times, distances and caps must be positive".into());
        }
        Ok(r)
    }

    /// The compiled-in file.
    pub fn builtin() -> &'static Self {
        static RULES: OnceLock<ScavengeRules> = OnceLock::new();
        RULES.get_or_init(|| Self::parse(SCAVENGING.1).expect("data/scavenging.ron"))
    }

    /// Ticks of holding Interact that complete a scavenge.
    pub fn hold_ticks(&self) -> u32 {
        (self.scavenge_hold_s * fate_core::TICK_HZ as f32).round() as u32
    }
}

/// One rolled perk: the column it fills and the perk's id. Phase 1 items
/// carry none; Phase 2 rolls them server-side (FATE-44).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerkRoll {
    /// Perk column, from 0.
    pub column: u8,
    /// Perk id in `data/perks/` (planned).
    pub perk_id: String,
}

/// Item flags, a bitfield.
pub mod item_flags {
    /// Fitted to a vehicle.
    pub const EQUIPPED: u32 = 1 << 0;
    /// Cannot be dismantled or sold.
    pub const LOCKED: u32 = 1 << 1;
    /// Made at a workbench (FATE-35).
    pub const CRAFTED: u32 = 1 << 2;
    /// A cargo item picked up from the world (FATE-32); its archetype is a
    /// cargo prefab id.
    pub const CARGO: u32 = 1 << 3;
}

/// One item: a part or tool the player owns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemInstance {
    /// Unique within the save.
    pub instance_id: u64,
    /// Part archetype id, for example `tire.all_terrain`.
    pub archetype: String,
    /// Tier.
    pub rarity: Rarity,
    /// Rolled perks.
    pub perks: Vec<PerkRoll>,
    /// Condition, 0 to 1.
    pub health: f32,
    /// [`item_flags`] bits.
    pub flags: u32,
}

/// Why a material add was cut short.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Clamp {
    /// Everything was added.
    None,
    /// The 5 t per-material cap.
    Cap,
    /// The per-minute plausibility guard.
    Rate,
}

/// The player's local inventory.
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Inventory {
    /// Materials by id, grams.
    pub materials: BTreeMap<String, u32>,
    /// Owned items.
    pub items: Vec<ItemInstance>,
    /// The next item instance id.
    pub next_instance: u64,
}

impl Inventory {
    /// Grams of `id` held.
    pub fn grams(&self, id: &str) -> u32 {
        self.materials.get(id).copied().unwrap_or(0)
    }

    /// Total grams of every material.
    pub fn total_grams(&self) -> u64 {
        self.materials.values().map(|g| u64::from(*g)).sum()
    }

    /// Adds up to `grams` of `id`, never past `cap_g`. Returns the grams
    /// actually added.
    pub fn add_material(&mut self, id: &str, grams: u32, cap_g: u32) -> u32 {
        let have = self.grams(id);
        let added = grams.min(cap_g.saturating_sub(have));
        if added > 0 {
            *self.materials.entry(id.to_string()).or_default() += added;
        }
        added
    }

    /// Removes `grams` of `id` if there are enough; true on success.
    pub fn take_material(&mut self, id: &str, grams: u32) -> bool {
        let have = self.grams(id);
        if have < grams {
            return false;
        }
        if have == grams {
            self.materials.remove(id);
        } else {
            self.materials.insert(id.to_string(), have - grams);
        }
        true
    }

    /// Adds an item, giving it the next instance id. Returns the id.
    pub fn add_item(&mut self, mut item: ItemInstance) -> u64 {
        self.next_instance += 1;
        item.instance_id = self.next_instance;
        self.items.push(item);
        self.next_instance
    }
}

/// The plausibility guard: a token bucket per material holding at most a
/// minute's worth of yield, refilled continuously. A yield that would
/// overdraw the bucket is cut to what is left.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct YieldGuard {
    /// Grams still allowed per material, as of `tick`.
    pub left_g: BTreeMap<String, f64>,
    /// Tick the buckets were last refilled.
    pub tick: u32,
}

impl YieldGuard {
    /// How much of `grams` of `id` may be added at `tick`; spends it.
    pub fn allow(&mut self, id: &str, grams: u32, tick: u32, cap_kg_per_min: f32) -> u32 {
        let cap_g = f64::from(cap_kg_per_min) * 1000.0;
        let per_tick = cap_g / 60.0 / f64::from(fate_core::TICK_HZ);
        let dt = f64::from(tick.saturating_sub(self.tick));
        self.tick = self.tick.max(tick);
        for v in self.left_g.values_mut() {
            *v = (*v + dt * per_tick).min(cap_g);
        }
        let left = self.left_g.entry(id.to_string()).or_insert(cap_g);
        let ok = (f64::from(grams)).min(left.floor()).max(0.0);
        *left -= ok;
        ok as u32
    }
}

/// Adds `grams` of `id` through the guard and the cap. Returns the grams
/// added and why it was cut, if it was.
pub fn credit(
    inv: &mut Inventory,
    guard: &mut YieldGuard,
    id: &str,
    grams: u32,
    tick: u32,
    rules: &ScavengeRules,
) -> (u32, Clamp) {
    let allowed = guard.allow(id, grams, tick, rules.yield_cap_kg_per_min);
    let added = inv.add_material(id, allowed, rules.material_cap_g);
    // Grams the cap refused go back into the bucket.
    if added < allowed
        && let Some(v) = guard.left_g.get_mut(id)
    {
        *v += f64::from(allowed - added);
    }
    let clamp = if added == grams {
        Clamp::None
    } else if allowed < grams {
        Clamp::Rate
    } else {
        Clamp::Cap
    };
    (added, clamp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_files_parse() {
        let d = MaterialDefs::builtin();
        assert!(d.get("mat.scrap_steel").is_some());
        // Every voxel yield maps to an item.
        for p in &fate_world::MaterialTable::builtin().materials {
            for (m, _) in &p.yields {
                assert!(d.for_voxel(*m).is_some(), "{m:?} has no item");
            }
        }
        let r = ScavengeRules::builtin();
        assert_eq!(r.hold_ticks(), 150);
    }

    #[test]
    fn bad_files_are_rejected() {
        let dup = r#"(version: 1, materials: [
            (id: "mat.a", name: "A", tier: Common, unit_g: 1, from_voxel: None, icon: ""),
            (id: "mat.a", name: "B", tier: Common, unit_g: 1, from_voxel: None, icon: "")])"#;
        assert!(MaterialDefs::parse(dup).unwrap_err().contains("duplicate"));
        let unknown = r#"(version: 1, materials: [], extra: 1)"#;
        assert!(MaterialDefs::parse(unknown).is_err());
    }

    #[test]
    fn the_cap_holds_at_5_t() {
        let mut inv = Inventory::default();
        let cap = ScavengeRules::builtin().material_cap_g;
        assert_eq!(inv.add_material("mat.stone", 4_000_000, cap), 4_000_000);
        assert_eq!(inv.add_material("mat.stone", 4_000_000, cap), 1_000_000);
        assert_eq!(inv.grams("mat.stone"), 5_000_000);
        assert!(inv.take_material("mat.stone", 5_000_000));
        assert!(inv.materials.is_empty());
        assert!(!inv.take_material("mat.stone", 1));
    }

    #[test]
    fn the_guard_allows_600_kg_a_minute() {
        let rules = ScavengeRules::builtin();
        let mut inv = Inventory::default();
        let mut g = YieldGuard::default();
        // A full bucket: 600 kg at once, then nothing more that tick.
        let (a, c) = credit(&mut inv, &mut g, "mat.stone", 700_000, 0, rules);
        assert_eq!((a, c), (600_000, Clamp::Rate));
        assert_eq!(credit(&mut inv, &mut g, "mat.stone", 1000, 0, rules).0, 0);
        // 30 s later, half a minute's worth is back.
        assert_eq!(
            credit(&mut inv, &mut g, "mat.stone", 400_000, 1800, rules).0,
            300_000
        );
        // Other materials have their own bucket.
        assert_eq!(
            credit(&mut inv, &mut g, "mat.rubber", 5000, 1800, rules).0,
            5000
        );
    }

    #[test]
    fn items_get_ids() {
        let mut inv = Inventory::default();
        let item = ItemInstance {
            instance_id: 0,
            archetype: "tire.street".into(),
            rarity: Rarity::Common,
            perks: vec![],
            health: 1.0,
            flags: 0,
        };
        assert_eq!(inv.add_item(item.clone()), 1);
        assert_eq!(inv.add_item(item), 2);
        assert_eq!(inv.items[1].instance_id, 2);
    }
}
