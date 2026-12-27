//! Loot reference pages and the module's loot bundle (FATE-44):
//!
//! - `loot-odds.md`: each table's chance per drop of each tier, without and
//!   with pity, as a table and a stacked bar chart;
//! - `loot-pity.md`: the chance of at least one Legendary within k runs;
//! - `perk-pools.md`: every perk column with its weights and modifiers;
//! - `backend/spacetime/content/content.ron`: the resolved
//!   `fate_meta::content::Content` (catalog, loot, recipes) the SpacetimeDB
//!   module embeds, so `docs-gen --check` keeps it fresh.

use std::fmt::Write as _;
use std::path::Path;

use fate_meta::loot::{LootLibrary, LootTable, ModOp};
use fate_meta::{MetaRules, Rarity};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// Where the SpacetimeDB module reads its content bundle.
pub const BUNDLE: &str = "backend/spacetime/content/content.ron";

const TIERS: [Option<Rarity>; 6] = [
    Some(Rarity::Common),
    Some(Rarity::Uncommon),
    Some(Rarity::Rare),
    Some(Rarity::Legendary),
    Some(Rarity::Exotic),
    None,
];

fn tier_name(t: Option<Rarity>) -> String {
    t.map_or("Material".into(), |r| format!("{r:?}"))
}

fn pct(x: f64) -> String {
    format!("{:.1} %", 100.0 * x)
}

fn odds_page(lib: &LootLibrary) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/loot/*.ron, data/rarity.ron, data/meta.ron -->\n\n");
    t.push_str("| Table | Drops per run | Pity | Common | Uncommon | Rare | Legendary | Exotic | Material |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    let mut points = vec![];
    for table in lib.tables.values() {
        let d = &table.file.drops;
        let drops = if d.per_drop == 0 {
            format!("{}", d.base)
        } else {
            format!("{} + ⌊score / {}⌋, at most {}", d.base, d.per_drop, d.max)
        };
        for pity in [false, true] {
            let o = lib.odds(table, pity);
            let cells: Vec<String> = TIERS
                .iter()
                .map(|k| o.get(k).map_or("–".into(), |p| pct(*p)))
                .collect();
            let _ = writeln!(
                t,
                "| `{}` | {drops} | {} | {} |",
                table.file.source,
                if pity { "after 8 dry runs" } else { "no" },
                cells.join(" | ")
            );
            for k in TIERS {
                if let Some(p) = o.get(&k) {
                    points.push(format!(
                        "{{\"table\": \"{}{}\", \"tier\": \"{}\", \"order\": {}, \"p\": {:.4}}}",
                        table.file.source,
                        if pity { " (pity)" } else { "" },
                        tier_name(k),
                        TIERS.iter().position(|x| *x == k).unwrap_or(0),
                        100.0 * p
                    ));
                }
            }
        }
    }
    t.push_str(
        "\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    t.push_str("  \"description\": \"Share of drops by tier for each loot table, without and with pity (tunable)\",\n");
    t.push_str("  \"width\": \"container\",\n  \"height\": {\"step\": 22},\n");
    let _ = writeln!(
        t,
        "  \"data\": {{\"values\": [\n    {}\n  ]}},",
        points.join(",\n    ")
    );
    t.push_str("  \"mark\": {\"type\": \"bar\", \"tooltip\": true},\n  \"encoding\": {\n");
    t.push_str("    \"y\": {\"field\": \"table\", \"type\": \"nominal\", \"title\": null, \"sort\": null},\n");
    t.push_str("    \"x\": {\"field\": \"p\", \"type\": \"quantitative\", \"stack\": \"normalize\", \"title\": \"share of drops\", \"axis\": {\"format\": \"%\"}},\n");
    t.push_str("    \"color\": {\"field\": \"tier\", \"type\": \"nominal\", \"sort\": [\"Common\", \"Uncommon\", \"Rare\", \"Legendary\", \"Exotic\", \"Material\"],\n");
    t.push_str("      \"scale\": {\"domain\": [\"Common\", \"Uncommon\", \"Rare\", \"Legendary\", \"Exotic\", \"Material\"], \"range\": [\"#9e9e9e\", \"#43a047\", \"#1e88e5\", \"#8e24aa\", \"#fb8c00\", \"#6d4c41\"]}},\n");
    t.push_str("    \"order\": {\"field\": \"order\"}\n  }\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/loot-odds.md"),
        contents: t,
    }
}

/// P(at least one Legendary in a run) with `n` drops.
fn per_run(p: f64, n: u32) -> f64 {
    1.0 - (1.0 - p).powi(n as i32)
}

fn pity_page(lib: &LootLibrary) -> GeneratedFile {
    let pity_runs = lib.tiers.pity_runs as i32;
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/loot/*.ron, data/meta.ron (pity) -->\n\n");
    t.push_str("| Table | Legendary per run | With pity | Runs for 50 % (with pity) | Runs for 90 % (with pity) |\n| --- | --- | --- | --- | --- |\n");
    let mut points = vec![];
    let curve = |table: &LootTable, pity: bool, k: i32| -> f64 {
        let n = table.file.drops.base;
        let p0 = per_run(
            lib.odds(table, false)
                .get(&Some(Rarity::Legendary))
                .copied()
                .unwrap_or(0.0),
            n,
        );
        let p1 = per_run(
            lib.odds(table, true)
                .get(&Some(Rarity::Legendary))
                .copied()
                .unwrap_or(0.0),
            n,
        );
        if !pity || k <= pity_runs {
            1.0 - (1.0 - p0).powi(k)
        } else {
            1.0 - (1.0 - p0).powi(pity_runs) * (1.0 - p1).powi(k - pity_runs)
        }
    };
    for table in lib.tables.values() {
        let n = table.file.drops.base;
        let p0 = per_run(
            lib.odds(table, false)
                .get(&Some(Rarity::Legendary))
                .copied()
                .unwrap_or(0.0),
            n,
        );
        let p1 = per_run(
            lib.odds(table, true)
                .get(&Some(Rarity::Legendary))
                .copied()
                .unwrap_or(0.0),
            n,
        );
        if p0 == 0.0 {
            continue;
        }
        let first = |target: f64| {
            (1..=500)
                .find(|k| curve(table, true, *k) >= target)
                .map_or("> 500".into(), |k| k.to_string())
        };
        let _ = writeln!(
            t,
            "| `{}` | {} | {} | {} | {} |",
            table.file.source,
            pct(p0),
            pct(p1),
            first(0.5),
            first(0.9)
        );
        for k in 1..=40 {
            for pity in [false, true] {
                points.push(format!(
                    "{{\"k\": {k}, \"table\": \"{}\", \"pity\": \"{}\", \"p\": {:.2}}}",
                    table.file.source,
                    if pity { "with pity" } else { "no pity" },
                    100.0 * curve(table, pity, k)
                ));
            }
        }
    }
    t.push_str(
        "\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    t.push_str("  \"description\": \"Chance of at least one Legendary within k runs, base drops per run (tunable)\",\n");
    t.push_str("  \"width\": \"container\",\n  \"height\": 260,\n");
    let _ = writeln!(
        t,
        "  \"data\": {{\"values\": [\n    {}\n  ]}},",
        points.join(",\n    ")
    );
    t.push_str("  \"mark\": {\"type\": \"line\", \"tooltip\": true},\n  \"encoding\": {\n");
    t.push_str("    \"x\": {\"field\": \"k\", \"type\": \"quantitative\", \"title\": \"runs\"},\n");
    t.push_str("    \"y\": {\"field\": \"p\", \"type\": \"quantitative\", \"title\": \"% with at least one Legendary\", \"scale\": {\"domain\": [0, 100]}},\n");
    t.push_str("    \"color\": {\"field\": \"table\", \"type\": \"nominal\", \"title\": null},\n");
    t.push_str("    \"strokeDash\": {\"field\": \"pity\", \"type\": \"nominal\", \"title\": null}\n  }\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/loot-pity.md"),
        contents: t,
    }
}

fn perks_page(lib: &LootLibrary) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/perks/*.ron -->\n\n");
    for f in &lib.perk_files {
        let _ = writeln!(
            t,
            "### {}\n",
            f.applies_to
                .iter()
                .map(|a| format!("`{a}`"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let _ = writeln!(
            t,
            "Common items carry **{}** (`{}`).\n",
            f.stock.name, f.stock.id
        );
        t.push_str("| Column | Perk | Weight | Chance in column | Modifiers | Tags |\n| --- | --- | --- | --- | --- | --- |\n");
        for (i, c) in f.columns.iter().enumerate() {
            let total: u32 = c.perks.iter().map(|p| p.weight).sum();
            for p in &c.perks {
                let mods: Vec<String> = p
                    .mods
                    .iter()
                    .map(|m| match m.op {
                        ModOp::Add => format!("{} {:+}", m.stat, m.value),
                        ModOp::Mul => format!("{} ×{}", m.stat, m.value),
                    })
                    .collect();
                let _ = writeln!(
                    t,
                    "| {} `{}` | {} | {} | {} | {} | {} |",
                    i + 1,
                    c.name,
                    p.name,
                    p.weight,
                    pct(p.weight as f64 / total as f64),
                    if mods.is_empty() {
                        "–".into()
                    } else {
                        mods.join(", ")
                    },
                    if p.tags.is_empty() {
                        "–".into()
                    } else {
                        p.tags.join(", ")
                    }
                );
            }
        }
        t.push('\n');
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/perk-pools.md"),
        contents: t,
    }
}

/// Loads the loot library from a repository root.
pub fn library(root: &Path) -> Result<LootLibrary, DocsGenError> {
    let data = root.join("data");
    let err = |e: fate_meta::rules::RulesError| DocsGenError::Data {
        path: data.join("loot"),
        message: e.to_string(),
    };
    let rules = MetaRules::load(&data).map_err(err)?;
    LootLibrary::load(&data, &rules).map_err(err)
}

/// Every loot page, plus the module bundle.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let lib = library(root)?;
    let data = root.join("data");
    let content = MetaRules::load(&data)
        .and_then(|rules| fate_meta::content::Content::load(&data, &rules))
        .map_err(|e| DocsGenError::Data {
            path: data.clone(),
            message: e.to_string(),
        })?;
    let bundle =
        ron::ser::to_string_pretty(&content, ron::ser::PrettyConfig::default().depth_limit(4))
            .map_err(|e| DocsGenError::Data {
                path: root.join(BUNDLE),
                message: e.to_string(),
            })?;
    let header = "// Generated by `fate-tools docs-gen` from data/ (parts, vehicles, recipes, materials,\n// loot, perks; FATE-44 and FATE-45). Do not edit; the SpacetimeDB module embeds it.\n";
    Ok(vec![
        odds_page(&lib),
        pity_page(&lib),
        perks_page(&lib),
        GeneratedFile {
            path: BUNDLE.into(),
            contents: format!("{header}{bundle}\n"),
        },
    ])
}
