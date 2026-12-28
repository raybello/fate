//! Salvage loot (FATE-34, spec 06b §14; FATE-136 part 4b): what scavenging
//! a salvage node gives. The tables are the store's (`data/loot/scavenge_*`,
//! sources `salvage.<name>` and `salvage.<name>.last`), rolled by the
//! store's roller (`fate_meta::loot::LootLibrary`). With the store mode on,
//! the store rolls them (`inventory_store`). Without a store (headless
//! scenes, the goldens, `fate-sim-run`), [`roll`] runs the same roller here
//! with the node's seed, so a scene gets what a store would give, and no
//! second table format or roller exists.

use fate_core::rng::{self, Rng};
use fate_meta::loot::LootTable;
use fate_meta::rules::{LootRoller, RollRequest};
use fate_meta::{Drop, LootSourceId, Rarity};

use crate::items::MaterialDefs;

/// One rolled line: material id and grams.
pub type Roll = (String, u32);

/// The store source a scavenge of `table` rolls: the table itself
/// (`salvage.wreck`), or its `.last` variant (its loot and its debris) on
/// the node's last charge, when it has one.
pub fn source(table: &str, last: bool) -> String {
    let lib = crate::meta_bridge::solo_library();
    let l = format!("{table}.last");
    if last && lib.tables.contains_key(&LootSourceId::of(&l)) {
        l
    } else {
        table.to_string()
    }
}

/// The store table behind `source`, if there is one.
pub fn table(source: &str) -> Option<&'static LootTable> {
    static LIB: std::sync::OnceLock<std::sync::Arc<fate_meta::loot::LootLibrary>> =
        std::sync::OnceLock::new();
    LIB.get_or_init(crate::meta_bridge::solo_library)
        .tables
        .get(&LootSourceId::of(source))
}

/// Rolls one scavenge of `table` locally (no store): charge `used` of a
/// node seeded `node_seed`, its `.last` source when `last`. Grams by
/// material, in the table's order.
pub fn roll(table: &str, node_seed: u64, used: u8, last: bool) -> Vec<Roll> {
    let lib = crate::meta_bridge::solo_library();
    let src = source(table, last);
    let mut r = rng::stream(node_seed ^ (u64::from(used) << 40), rng::LOOT_LOCAL);
    let drops = lib.roll(&RollRequest {
        source: LootSourceId::of(&src),
        account: 0,
        seed: r.next_u64(),
        contribution: 0,
        max_rarity: Rarity::Uncommon,
        pity_runs: 0,
        origin: None,
    });
    let defs = MaterialDefs::builtin();
    let keys = crate::garage::store::Keys::solo();
    drops
        .into_iter()
        .filter_map(|d| match d {
            Drop::Material { id, amount } => {
                let key = keys.material_key(id);
                let unit = defs.get(&key).map_or(0, |m| m.unit_g);
                Some((key, amount * unit))
            }
            Drop::Item { .. } => None,
        })
        .collect()
}

/// The materials `source` can give (for finding a useful node).
pub fn materials(source: &str) -> Vec<String> {
    let Some(t) = table(source) else {
        return vec![];
    };
    let mut out: Vec<String> = t
        .file
        .entries
        .iter()
        .filter(|e| e.amount.is_some_and(|a| a.1 > 0))
        .flat_map(|e| e.pool.iter().cloned())
        .chain(
            t.file
                .fixed
                .iter()
                .filter(|f| f.amount.1 > 0)
                .map(|f| f.material.clone()),
        )
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The expected units of each material one roll of `source` gives: its
/// fixed lines' means, then `n` picks, each entry with probability weight /
/// total, its amount's mean split over its pool.
pub fn expected_units(source: &str) -> std::collections::BTreeMap<String, f64> {
    let mut out = std::collections::BTreeMap::new();
    let Some(t) = table(source) else {
        return out;
    };
    for f in &t.file.fixed {
        *out.entry(f.material.clone()).or_default() += f64::from(f.amount.0 + f.amount.1) / 2.0;
    }
    let n = f64::from(t.file.drops.base);
    let total: f64 = t
        .file
        .entries
        .iter()
        .map(|e| f64::from(e.weight))
        .sum::<f64>()
        .max(1.0);
    for e in &t.file.entries {
        let Some((a, b)) = e.amount else { continue };
        let mean = f64::from(a + b) / 2.0;
        for m in &e.pool {
            *out.entry(m.clone()).or_default() +=
                n * f64::from(e.weight) / total * mean / e.pool.len() as f64;
        }
    }
    out.retain(|_, v| *v > 0.0);
    out
}

/// Expected grams of each material from a whole node of `table` with
/// `charges` charges: every charge, the last one's debris included.
pub fn expected_node_g(table: &str, charges: u8) -> std::collections::BTreeMap<String, f64> {
    let defs = MaterialDefs::builtin();
    let mut out: std::collections::BTreeMap<String, f64> = Default::default();
    for k in 0..charges {
        let last = k + 1 == charges;
        for (m, u) in expected_units(&source(table, last)) {
            let g = defs.get(&m).map_or(0, |d| d.unit_g);
            *out.entry(m).or_default() += u * f64::from(g);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_salvage_prefab_has_a_store_table() {
        for p in fate_world::prefab::library() {
            if let Some(s) = &p.salvage {
                assert!(table(&s.table).is_some(), "{}: no table {}", p.id, s.table);
            }
        }
    }

    #[test]
    fn a_roll_is_the_same_for_the_same_node_and_charge() {
        let a = roll("salvage.wreck", 7, 0, true);
        assert_eq!(a, roll("salvage.wreck", 7, 0, true));
        assert!(!a.is_empty());
        assert_eq!(source("salvage.ruin", true), "salvage.ruin", "no debris");
        assert_eq!(source("salvage.wreck", true), "salvage.wreck.last");
    }
}
