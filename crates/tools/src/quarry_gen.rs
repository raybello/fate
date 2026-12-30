//! Quarry Rush's rules tables (FATE-63), from
//! `data/activities/quarry_rush.ron`: the rules, the quota and the waves by
//! player count, and what the map generator places for a few seeds.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::activity::ActivityDef;
use fate_game::quarry::{QuarryDef, QuarryLayout};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// The activity file.
const FILE: &str = "data/activities/quarry_rush.ron";

fn render(a: &ActivityDef, q: &QuarryDef) -> GeneratedFile {
    let mut t = String::from(BANNER);
    let _ = writeln!(t, "<!-- Source: {FILE} -->\n");
    let rows: Vec<(&str, String)> = vec![
        ("Players", format!("{} to 12 (30 in Phase 4)", a.min_players)),
        ("Timer", a.duration_s.map_or("none".into(), |d| format!("{} min", d / 60.0))),
        ("Quota", format!("{} ore units per player", q.quota_per_player)),
        ("Ore unit", format!("{} kg of ore", 1.0 / q.units_per_kg)),
        ("Veins hold", format!("at least {}× the 12-player quota", q.vein_factor)),
        (
            "Waves",
            format!(
                "every {} s from {} s: ⌊{} + {} × players⌋ drones, {}% Wasps",
                q.waves.every_s,
                q.waves.first_s,
                q.waves.base,
                q.waves.per_player,
                q.waves.wasp_share * 100.0
            ),
        ),
        (
            "Mining tool",
            format!(
                "a {} m Remove sphere every {} ticks, {} m ahead, under {} m/s",
                q.tool.radius_m, q.tool.every_ticks, q.tool.reach_m, q.tool.max_speed_mps
            ),
        ),
        ("Bed", format!("{} ore units", q.bed_units)),
        (
            "Pile pick-up",
            format!("within {} m, under {} m/s, not mining", q.load_m, q.load_speed_mps),
        ),
        ("Terrain edits", format!("{} per tick across all players", q.edits_per_tick)),
        (
            "Contribution",
            format!(
                "Σ (metric / team mean) × {}, capped at {}",
                q.contribution.per_role, q.contribution.cap
            ),
        ),
        (
            "Guard metric",
            format!(
                "{} per kill + {} per hit point on drones within {} m of an ally",
                q.contribution.guard_per_kill, q.contribution.guard_per_hp, q.contribution.guard_radius_m
            ),
        ),
        (
            "Outcome",
            format!(
                "quota met: win; ≥ {:.0}%: partial at {}× drops; less: consolation",
                q.outcome.partial_at * 100.0,
                q.outcome.partial_drops
            ),
        ),
        ("Loot", format!("`{}`, origin `{}`", q.loot.table, q.loot.origin)),
    ];
    t.push_str("| Rule | Value |\n| --- | --- |\n");
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    t.push_str("\n**By player count**\n\n");
    t.push_str("| Players | Quota (units) | Per minute | Wave (Skitters + Wasps) | Waves in the timer |\n");
    t.push_str("| --- | --- | --- | --- | --- |\n");
    let length = a.duration_s.unwrap_or(0.0);
    // Waves due before the timer runs out (one due at the end never comes).
    let waves = if length > q.waves.first_s {
        ((length - q.waves.first_s) / q.waves.every_s).ceil() as u32
    } else {
        0
    };
    for n in [4, 6, 8, 10, 12] {
        let (s, w) = q.wave_mix(n);
        let _ = writeln!(
            t,
            "| {n} | {} | {:.0} | {} + {} | {waves} |",
            q.quota(n),
            q.quota(n) / (length / 60.0).max(1.0),
            s,
            w
        );
    }
    t.push_str("\n**The map for a few seeds** (12 players)\n\n");
    t.push_str("| Seed | Veins | Ore in them (units) | Times the quota | Nests |\n");
    t.push_str("| --- | --- | --- | --- | --- |\n");
    for seed in [1, 2, 3] {
        let l = QuarryLayout::new(q, seed, 12);
        let ore = l.ore_units(q);
        let _ = writeln!(
            t,
            "| {seed} | {} | {ore:.0} | {:.2} | {} |",
            l.veins.len(),
            ore / q.quota(12),
            l.nests.len()
        );
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/quarry-rush.md"),
        contents: t,
    }
}

/// The Quarry Rush reference file.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let path = root.join(FILE);
    let text = std::fs::read_to_string(&path).map_err(|source| DocsGenError::Io {
        path: path.clone(),
        source,
    })?;
    let a = ActivityDef::parse(&text).map_err(|message| DocsGenError::Data {
        path: path.clone(),
        message,
    })?;
    let q = a.quarry.clone().ok_or_else(|| DocsGenError::Data {
        path,
        message: "no quarry rules".into(),
    })?;
    Ok(vec![render(&a, &q)])
}
