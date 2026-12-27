//! Reference tables for the meta-game store rules (FATE-42): the daily
//! caps, the solo yield table, crafting costs by rarity and the wreck rules
//! in `data/meta.ron`, with the tiers from `data/rarity.ron`.

use std::fmt::Write as _;
use std::path::Path;

use fate_meta::{MetaRules, Rarity};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn economy(r: &MetaRules) -> GeneratedFile {
    let f = &r.file;
    let mut t = String::from(BANNER);
    t.push_str(
        "<!-- Source: data/meta.ron, data/economy.ron, data/rarity.ron, data/crafting.ron -->\n\n",
    );
    t.push_str("| Rarity | Daily solo cap (units) | Craft cost factor | Extra tier materials | Crafted at | Tuning cap | Units per tuning level |\n| --- | --- | --- | --- | --- | --- | --- |\n");
    for rarity in Rarity::ALL {
        let cap = r.daily_caps.get(&rarity).copied().unwrap_or(0);
        let cost = r.rarity_cost.get(&rarity);
        let factor = cost.map_or(1.0, |c| c.factor);
        let extra = cost.map_or(String::from("none"), |c| {
            c.extra
                .iter()
                .map(|(t, n)| format!("{n} {t:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        });
        let gate = r
            .craft_gate
            .get(&rarity)
            .map_or("never".into(), |u| format!("{u:?}"));
        let tune = r
            .tune_cost
            .get(&rarity)
            .map_or("–".into(), |n| format!("k × {n}"));
        let _ = writeln!(
            t,
            "| {rarity:?} | {cap} | {factor}× | {extra} | {gate} | {} | {tune} |",
            r.tuning_cap[&rarity]
        );
    }
    t.push_str("\n| Rule | Value |\n| --- | --- |\n");
    let rows = [
        (
            "Highest rarity from a solo claim",
            format!("{:?}", r.economy.solo_max_rarity),
        ),
        (
            "Plausibility margin on the yield table",
            format!("{}×", r.economy.plausibility_margin),
        ),
        (
            "Wall clock since the last claim, at least",
            format!("{} × the ticks claimed", r.economy.min_wall_clock_ratio),
        ),
        (
            "Loot-source claims per minute",
            format!("{}", r.economy.solo_item_claims_per_min),
        ),
        (
            "Rate limit",
            format!(
                "{} mutating calls a second per account, bursts of {}",
                r.economy.rate_limit_per_s, r.economy.rate_limit_burst
            ),
        ),
        (
            "Dismantle returns",
            format!(
                "{} % of the craft cost × condition",
                f.dismantle_return * 100.0
            ),
        ),
        (
            "Dismantles that unlock a pattern",
            format!("{}", f.pattern_dismantles),
        ),
        (
            "Repair cost",
            format!("{} × craft cost × missing condition", r.repair_fraction),
        ),
        (
            "Least wreck damage per part",
            format!("{} of 1000", f.min_wreck_damage),
        ),
        (
            "Frame scrap",
            format!(
                "{} % of its craft cost, as {}",
                f.frame_scrap_fraction * 100.0,
                f.scrap_material
            ),
        ),
        (
            "Pity",
            format!(
                "Legendary weight x{} after {} dry runs of one activity",
                f.pity_legendary_multiplier, f.pity_runs
            ),
        ),
        (
            "Garage, Exotic limits, needed parts, loaner",
            "from data/garage.ron (see the garage design page)".to_string(),
        ),
    ];
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/meta-economy.md"),
        contents: t,
    }
}

fn yields(r: &MetaRules) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/economy.ron -->\n\n");
    t.push_str("| Vehicle class | Material | Units per minute | Most in a 10-minute claim |\n| --- | --- | --- | --- |\n");
    for (class, mats) in &r.economy.max_yield_per_min {
        if mats.is_empty() {
            let _ = writeln!(t, "| `{class}` | (mines nothing) | 0 | 0 |");
        }
        for (m, y) in mats {
            let most = (10.0 * y * r.economy.plausibility_margin).floor();
            let _ = writeln!(t, "| `{class}` | `{m}` | {y} | {most} |");
        }
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/meta-yields.md"),
        contents: t,
    }
}

/// Every meta-game reference file.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rules = MetaRules::load(&root.join("data")).map_err(|e| DocsGenError::Data {
        path: root.join("data/meta.ron"),
        message: e.to_string(),
    })?;
    Ok(vec![economy(&rules), yields(&rules)])
}
