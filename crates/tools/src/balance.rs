//! `fate-tools balance loot --table <source> [--runs N] [--pity] [--score S]`
//! (FATE-44): rolls a table N times with the server roller and prints the
//! distribution of tiers, perks and materials against the configured odds.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use fate_meta::loot::LootLibrary;
use fate_meta::{Drop, LootRoller, LootSourceId, Rarity, RollRequest};

/// Options for a loot run.
#[derive(Clone, Debug)]
pub struct LootRun {
    /// The table's source id.
    pub table: String,
    /// Runs to roll.
    pub runs: u64,
    /// Roll as if pity were active.
    pub pity: bool,
    /// Contribution score per run.
    pub score: u32,
}

/// Rolls and reports.
pub fn loot(lib: &LootLibrary, run: &LootRun) -> Result<String, String> {
    let table = lib.table(&run.table).ok_or_else(|| {
        format!(
            "no table {}; tables: {}",
            run.table,
            lib.tables
                .values()
                .map(|t| t.file.source.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let mut tiers: BTreeMap<Option<Rarity>, u64> = BTreeMap::new();
    let mut perks: BTreeMap<String, u64> = BTreeMap::new();
    let mut mats: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut drops = 0u64;
    for i in 0..run.runs {
        let req = RollRequest {
            source: LootSourceId::of(&run.table),
            account: 1,
            seed: i.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5eed,
            contribution: run.score,
            max_rarity: Rarity::Exotic,
            pity_runs: if run.pity { lib.tiers.pity_runs } else { 0 },
            origin: None,
        };
        for d in lib.roll(&req) {
            drops += 1;
            match d {
                Drop::Item {
                    rarity, perks: p, ..
                } => {
                    *tiers.entry(Some(rarity)).or_default() += 1;
                    for c in p {
                        for o in c.options {
                            *perks
                                .entry(
                                    lib.perk_names
                                        .get(&o)
                                        .cloned()
                                        .unwrap_or_else(|| format!("{o:?}")),
                                )
                                .or_default() += 1;
                        }
                    }
                }
                Drop::Material { id, amount } => {
                    *tiers.entry(None).or_default() += 1;
                    let key = lib
                        .materials
                        .iter()
                        .find(|m| m.id == id)
                        .map_or(format!("{id:?}"), |m| m.key.clone());
                    let e = mats.entry(key).or_default();
                    e.0 += 1;
                    e.1 += amount as u64;
                }
            }
        }
    }
    let odds = lib.odds(table, run.pity);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{}: {} runs, {} drops ({:.2} per run), pity {}",
        run.table,
        run.runs,
        drops,
        drops as f64 / run.runs as f64,
        if run.pity { "on" } else { "off" }
    );
    let _ = writeln!(
        out,
        "\n{:<10} {:>10} {:>10} {:>8}",
        "tier", "simulated", "configured", "diff"
    );
    for (k, p) in &odds {
        let s = tiers.get(k).copied().unwrap_or(0) as f64 / drops.max(1) as f64;
        let name = k.map_or("Material".into(), |r| format!("{r:?}"));
        let _ = writeln!(
            out,
            "{name:<10} {:>9.2}% {:>9.2}% {:>+7.2}",
            100.0 * s,
            100.0 * p,
            100.0 * (s - p)
        );
    }
    if !perks.is_empty() {
        let _ = writeln!(out, "\n{:<24} {:>10}", "perk", "rolled");
        let mut v: Vec<_> = perks.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        for (name, n) in v {
            let _ = writeln!(out, "{name:<24} {n:>10}");
        }
    }
    if !mats.is_empty() {
        let _ = writeln!(
            out,
            "\n{:<20} {:>8} {:>12}",
            "material", "drops", "mean amount"
        );
        for (k, (n, total)) in mats {
            let _ = writeln!(out, "{k:<20} {n:>8} {:>12.2}", total as f64 / n as f64);
        }
    }
    Ok(out)
}

/// Loads the library and runs.
pub fn loot_cmd(root: &Path, run: &LootRun) -> Result<String, String> {
    let lib = crate::loot_gen::library(root).map_err(|e| e.to_string())?;
    loot(&lib, run)
}
