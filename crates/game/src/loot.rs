//! Salvage loot tables (FATE-34, spec 06b §14): `data/loot/salvage_*.ron`,
//! rolled on the local loot stream ([`fate_core::rng::LOOT_LOCAL`]). Common
//! materials only; valuable rolls move server-side in Phase 2.

use std::sync::OnceLock;

use fate_core::rng::{self, Rng};
use serde::Deserialize;

use crate::items::MaterialDefs;

/// Every loot file, compiled in: (repo path, text).
pub const LOOT_FILES: &[(&str, &str)] = &[
    (
        "data/loot/salvage_gas_station.ron",
        include_str!("../../../data/loot/salvage_gas_station.ron"),
    ),
    (
        "data/loot/salvage_ruin.ron",
        include_str!("../../../data/loot/salvage_ruin.ron"),
    ),
    (
        "data/loot/salvage_wreck.ron",
        include_str!("../../../data/loot/salvage_wreck.ron"),
    ),
];

/// One line of a table: with probability `chance`, a whole count of units
/// drawn uniformly from `min..=max`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootEntry {
    /// Material id in `data/materials_items.ron`.
    pub material: String,
    /// Fewest units.
    pub min: u32,
    /// Most units.
    pub max: u32,
    /// Probability the line pays out at all, 0 to 1.
    pub chance: f32,
}

/// One `data/loot/salvage_*.ron` file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootTable {
    /// Format version (1).
    pub version: u32,
    /// Id named by prefabs (`salvage: Some("loot.wreck")`).
    pub id: String,
    /// Times a node can be scavenged.
    pub charges: u8,
    /// Rolled into the inventory on each scavenge.
    pub entries: Vec<LootEntry>,
    /// Rolled once when the last charge is used, and dropped as pickups.
    pub debris: Vec<LootEntry>,
}

/// One rolled line: material id and grams.
pub type Roll = (String, u32);

impl LootTable {
    /// Parses and validates a table against the material list.
    pub fn parse(text: &str, defs: &MaterialDefs) -> Result<Self, String> {
        let t: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if t.version != 1 {
            return Err(format!("unsupported version {}", t.version));
        }
        if t.charges == 0 {
            return Err(format!("{}: charges must be at least 1", t.id));
        }
        for e in t.entries.iter().chain(&t.debris) {
            if defs.get(&e.material).is_none() {
                return Err(format!("{}: unknown material {}", t.id, e.material));
            }
            if e.min > e.max || !(0.0..=1.0).contains(&e.chance) {
                return Err(format!("{}: bad range for {}", t.id, e.material));
            }
        }
        Ok(t)
    }

    /// Rolls `entries` for one scavenge of the node with `node_seed`, charge
    /// `charge` (0 for the first). Same inputs, same result, on every
    /// platform.
    pub fn roll(&self, node_seed: u64, charge: u8) -> Vec<Roll> {
        roll_lines(&self.entries, node_seed, u64::from(charge))
    }

    /// Rolls `debris` for the node's last charge.
    pub fn roll_debris(&self, node_seed: u64) -> Vec<Roll> {
        roll_lines(&self.debris, node_seed, 0xdeb1)
    }

    /// The smallest and largest grams one scavenge can give of `material`.
    pub fn range_g(&self, material: &str) -> (u32, u32) {
        let defs = MaterialDefs::builtin();
        self.entries
            .iter()
            .filter(|e| e.material == material)
            .fold((0, 0), |(lo, hi), e| {
                let unit = defs.get(&e.material).map_or(0, |d| d.unit_g);
                let lo_add = if e.chance >= 1.0 { e.min * unit } else { 0 };
                (lo + lo_add, hi + e.max * unit)
            })
    }

    /// The expected grams of `material` from one scavenge.
    pub fn expected_g(&self, material: &str) -> f32 {
        let defs = MaterialDefs::builtin();
        self.entries
            .iter()
            .filter(|e| e.material == material)
            .map(|e| {
                let unit = defs.get(&e.material).map_or(0, |d| d.unit_g) as f32;
                e.chance * (e.min + e.max) as f32 / 2.0 * unit
            })
            .sum()
    }
}

fn roll_lines(lines: &[LootEntry], node_seed: u64, salt: u64) -> Vec<Roll> {
    let defs = MaterialDefs::builtin();
    let mut rng = rng::stream(
        node_seed ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15),
        rng::LOOT_LOCAL,
    );
    let mut out = Vec::new();
    for e in lines {
        // Two draws per line whatever happens, so one line's result never
        // shifts the next line's.
        let hit = rng.next_u64();
        let count = rng.next_u64();
        // Chance against 24 bits: exact on every platform.
        let threshold = (f64::from(e.chance) * f64::from(1u32 << 24)) as u64;
        if (hit >> 40) >= threshold {
            continue;
        }
        let span = u64::from(e.max - e.min) + 1;
        let units = e.min + ((count >> 32) % span) as u32;
        if units == 0 {
            continue;
        }
        let unit = defs.get(&e.material).map_or(0, |d| d.unit_g);
        out.push((e.material.clone(), units * unit));
    }
    out
}

/// Every compiled-in table.
pub fn library() -> &'static [LootTable] {
    static LIB: OnceLock<Vec<LootTable>> = OnceLock::new();
    LIB.get_or_init(|| {
        let defs = MaterialDefs::builtin();
        LOOT_FILES
            .iter()
            .map(|(path, text)| {
                LootTable::parse(text, defs).unwrap_or_else(|e| panic!("{path}: {e}"))
            })
            .collect()
    })
}

/// A table by id.
pub fn get(id: &str) -> Option<&'static LootTable> {
    library().iter().find(|t| t.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_listed_and_parses() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/loot");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("data/loot")
            .flatten()
            .map(|e| format!("data/loot/{}", e.file_name().to_string_lossy()))
            // Phase 2's server loot tables (fate_meta::loot) share the folder.
            .filter(|p| p.ends_with(".ron") && p.contains("/salvage_"))
            .collect();
        on_disk.sort();
        let listed: Vec<String> = LOOT_FILES.iter().map(|(p, _)| p.to_string()).collect();
        assert_eq!(on_disk, listed);
        assert_eq!(library().len(), LOOT_FILES.len());
    }

    #[test]
    fn every_salvage_prefab_has_a_table() {
        for p in fate_world::prefab::library() {
            if let Some(s) = &p.salvage {
                let id = &s.table;
                assert!(get(id).is_some(), "{}: no table {id}", p.id);
            }
        }
    }

    #[test]
    fn rolls_are_deterministic_and_in_range() {
        let t = get("loot.wreck").expect("wreck");
        let (lo, hi) = t.range_g("mat.scrap_steel");
        assert_eq!((lo, hi), (8000, 15000));
        let mut glass = 0;
        let mut steel = 0.0f64;
        let n = 4000;
        for s in 0..n {
            let r = t.roll(s, 0);
            assert_eq!(r, t.roll(s, 0));
            let g = |m: &str| {
                r.iter()
                    .filter(|(id, _)| id == m)
                    .map(|(_, g)| *g)
                    .sum::<u32>()
            };
            let st = g("mat.scrap_steel");
            assert!((lo..=hi).contains(&st), "{st}");
            steel += f64::from(st);
            glass += u32::from(g("mat.glass") > 0);
        }
        // About 10 % glass and 11.5 kg of steel on average.
        let p = f64::from(glass) / n as f64;
        assert!((0.08..0.12).contains(&p), "glass {p}");
        let mean = steel / n as f64;
        assert!(
            (mean - f64::from(t.expected_g("mat.scrap_steel"))).abs() < 150.0,
            "{mean}"
        );
        // Charges and debris use their own draws.
        assert_ne!(t.roll(7, 0), t.roll(7, 1));
    }

    #[test]
    fn bad_tables_are_rejected() {
        let defs = MaterialDefs::builtin();
        let bad = r#"(version: 1, id: "x", charges: 1,
            entries: [(material: "mat.unobtainium", min: 1, max: 2, chance: 1.0)], debris: [])"#;
        assert!(
            LootTable::parse(bad, defs)
                .unwrap_err()
                .contains("unknown material")
        );
        let range = r#"(version: 1, id: "x", charges: 1,
            entries: [(material: "mat.glass", min: 3, max: 2, chance: 1.0)], debris: [])"#;
        assert!(LootTable::parse(range, defs).is_err());
    }
}
