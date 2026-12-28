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

/// `data/progression.ron`: the model behind `balance craft`.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progression {
    /// File version (1).
    pub version: u32,
    /// Hours of play until each station is available.
    pub stations: Vec<(fate_meta::craft::Station, f64)>,
    /// Salvage nodes per hour, by salvage table id.
    pub salvage_per_hour: Vec<(String, f64)>,
    /// The mining vehicle class.
    pub mining_class: String,
    /// Minutes of digging per hour of play.
    pub mining_minutes_per_hour: f64,
    /// Share of the maximum yield actually mined.
    pub mining_efficiency: f64,
}

/// The time to a first craft, and what decides it.
#[derive(Clone, Debug)]
pub struct CraftTime {
    /// Hours until the stations it needs exist.
    pub gate_h: f64,
    /// Hours to gather the raw materials.
    pub gather_h: f64,
    /// The slowest raw material.
    pub bottleneck: String,
    /// Hours of play to the first craft: `max(gate, gather)`.
    pub total_h: f64,
    /// Raw grams needed, by material key.
    pub raw: std::collections::BTreeMap<String, u64>,
}

/// Grams per hour of each material from the model's salvage and mining.
pub fn income(
    p: &Progression,
    rules: &fate_meta::MetaRules,
) -> std::collections::BTreeMap<String, f64> {
    let mut out: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();
    let defs = fate_game::items::MaterialDefs::builtin();
    // Nodes an hour of each salvage source, each giving every charge's
    // expected loot (the store tables, FATE-136); a node's charges are its
    // prefab's.
    for (id, per_h) in &p.salvage_per_hour {
        let charges = fate_world::prefab::library()
            .iter()
            .filter_map(|d| d.salvage.as_ref())
            .find(|s| &s.table == id)
            .map_or(1, |s| s.charges);
        for (m, g) in fate_game::loot::expected_node_g(id, charges) {
            *out.entry(m).or_default() += g * per_h;
        }
    }
    for (class, mats) in &rules.economy.max_yield_per_min {
        if class != &p.mining_class {
            continue;
        }
        for (m, y) in mats {
            let unit = defs.get(m).map_or(1000, |d| d.unit_g) as f64;
            *out.entry(m.clone()).or_default() +=
                *y as f64 * unit * p.mining_minutes_per_hour * p.mining_efficiency;
        }
    }
    out
}

/// Hours of play to the first craft of `archetype` at `rarity`: the pattern
/// (Common crafts dismantled until it unlocks, if it needs one), the craft
/// cost, refined materials expanded through their refining recipes, the
/// stations they need, and the model's income.
pub fn craft_time(
    content: &fate_meta::content::Content,
    rules: &fate_meta::MetaRules,
    p: &Progression,
    archetype: &str,
    rarity: Rarity,
) -> Result<CraftTime, String> {
    use std::collections::BTreeMap;
    let cat = &content.catalog;
    let a = cat
        .archetypes
        .get(&fate_meta::ArchetypeId::of(archetype))
        .ok_or(format!("no archetype {archetype}"))?;
    if a.base_cost.is_empty() {
        return Err(format!("no recipe makes {archetype}"));
    }
    let key = |m: fate_meta::MaterialId| {
        cat.materials
            .get(&m)
            .map_or(format!("{m:?}"), |d| d.key.clone())
    };
    let mut need: BTreeMap<fate_meta::MaterialId, i64> = BTreeMap::new();
    for (m, g) in rules.craft_cost(cat, a, rarity) {
        *need.entry(m).or_default() += g as i64;
    }
    let mut stations: Vec<fate_meta::Utility> =
        vec![*rules.craft_gate.get(&rarity).ok_or("not craftable")?];
    // The pattern: Common crafts, each making craft_count copies, dismantled
    // three at a time; the dismantles pay some of it back.
    if rarity != Rarity::Common || a.common_needs_pattern {
        let copies = rules.file.pattern_dismantles as u32;
        let crafts = copies.div_ceil(a.craft_count.max(1));
        stations.push(fate_meta::Utility::Workbench);
        for (m, g) in rules.craft_cost(cat, a, Rarity::Common) {
            let back = (g as f64 * rules.file.dismantle_return as f64 / a.craft_count.max(1) as f64)
                .floor() as i64
                * copies as i64;
            *need.entry(m).or_default() += g as i64 * crafts as i64 - back;
        }
    }
    // Refined materials become their inputs.
    let mut raw: BTreeMap<fate_meta::MaterialId, i64> = BTreeMap::new();
    let mut work: Vec<(fate_meta::MaterialId, i64)> = need.into_iter().collect();
    let mut guard = 0;
    while let Some((m, g)) = work.pop() {
        guard += 1;
        if guard > 10_000 || g <= 0 {
            continue;
        }
        match cat.refining.values().find(|r| r.output == m) {
            Some(r) => {
                let per_run = (r.count * cat.unit_g(m)) as i64;
                let runs = (g + per_run - 1) / per_run;
                stations.push(r.station);
                for &(i, ig) in &r.inputs {
                    work.push((i, ig as i64 * runs));
                }
            }
            None => *raw.entry(m).or_default() += g,
        }
    }
    let gate_h = stations
        .iter()
        .map(|u| {
            p.stations
                .iter()
                .find(|(s, _)| s.utility() == *u)
                .map_or(f64::INFINITY, |x| x.1)
        })
        .fold(0.0, f64::max);
    let inc = income(p, rules);
    let mut gather_h = 0.0f64;
    let mut bottleneck = String::new();
    for (m, g) in &raw {
        let k = key(*m);
        let rate = inc.get(&k).copied().unwrap_or(0.0);
        let h = if rate > 0.0 {
            *g as f64 / rate
        } else {
            f64::INFINITY
        };
        if h > gather_h {
            gather_h = h;
            bottleneck = k;
        }
    }
    Ok(CraftTime {
        gate_h,
        gather_h,
        bottleneck,
        total_h: gate_h.max(gather_h),
        raw: raw
            .into_iter()
            .map(|(m, g)| (key(m), g.max(0) as u64))
            .collect(),
    })
}

/// Loads the model and the content.
pub fn progression_inputs(
    root: &Path,
) -> Result<
    (
        fate_meta::content::Content,
        fate_meta::MetaRules,
        Progression,
    ),
    String,
> {
    let data = root.join("data");
    let rules = fate_meta::MetaRules::load(&data).map_err(|e| e.to_string())?;
    let content = fate_meta::content::Content::load(&data, &rules).map_err(|e| e.to_string())?;
    let text = std::fs::read_to_string(data.join("progression.ron")).map_err(|e| e.to_string())?;
    let p: Progression = ron::from_str(&text).map_err(|e| format!("progression.ron: {e}"))?;
    Ok((content, rules, p))
}

/// `fate-tools balance craft --archetype <id> [--rarity R]`.
pub fn craft_cmd(root: &Path, archetype: &str, rarity: Rarity) -> Result<String, String> {
    let (content, rules, p) = progression_inputs(root)?;
    let t = craft_time(&content, &rules, &p, archetype, rarity)?;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "first {rarity:?} {archetype}: {:.2} h of play",
        t.total_h
    );
    let _ = writeln!(
        out,
        "  stations ready at {:.2} h; materials gathered in {:.2} h (slowest: {})",
        t.gate_h, t.gather_h, t.bottleneck
    );
    let _ = writeln!(out, "\n{:<26} {:>10}", "raw material", "kg");
    for (k, g) in &t.raw {
        let _ = writeln!(out, "{k:<26} {:>10.2}", *g as f64 / 1000.0);
    }
    Ok(out)
}
