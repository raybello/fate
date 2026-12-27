//! Crafting reference pages (FATE-45): the cost of each craftable
//! archetype per rarity, the refining recipes, and the progression model's
//! time to a first craft per rarity, with a chart.

use std::fmt::Write as _;
use std::path::Path;

use fate_meta::Rarity;

use crate::balance::{craft_time, progression_inputs};
use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

const CRAFTABLE: [Rarity; 4] = [
    Rarity::Common,
    Rarity::Uncommon,
    Rarity::Rare,
    Rarity::Legendary,
];

fn kg(g: u32) -> String {
    if g >= 1000 {
        format!("{:.2} kg", g as f64 / 1000.0)
    } else {
        format!("{g} g")
    }
}

/// Every crafting page.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let err = |message: String| DocsGenError::Data {
        path: root.join("data/progression.ron"),
        message,
    };
    let (content, rules, prog) = progression_inputs(root).map_err(err)?;
    let cat = &content.catalog;
    let key = |m: fate_meta::MaterialId| {
        cat.materials
            .get(&m)
            .map_or(format!("{m:?}"), |d| d.key.clone())
    };

    let mut costs = String::from(BANNER);
    costs.push_str("<!-- Source: data/recipes, data/meta.ron (rarity_cost, tier_materials), data/materials_items.ron -->\n\n");
    costs.push_str("| Archetype | Items per craft | Rarity | Station | Cost per craft | Repair from 0 (one item) | Dismantle at full condition (one item) |\n| --- | --- | --- | --- | --- | --- | --- |\n");
    let mut craftable: Vec<_> = cat
        .archetypes
        .values()
        .filter(|a| !a.base_cost.is_empty())
        .collect();
    craftable.sort_by(|a, b| a.key.cmp(&b.key));
    for a in &craftable {
        for r in CRAFTABLE {
            let cost = rules.craft_cost(cat, a, r);
            let list = |v: &[(fate_meta::MaterialId, u32)]| {
                v.iter()
                    .map(|(m, g)| format!("{} {}", key(*m), kg(*g)))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let repair =
                fate_meta::craft::repair_cost(&cost, a.craft_count, 1.0, rules.repair_fraction);
            let back: Vec<_> = cost
                .iter()
                .map(|(m, g)| {
                    (
                        *m,
                        (*g as f64 * rules.file.dismantle_return as f64
                            / a.craft_count.max(1) as f64)
                            .floor() as u32,
                    )
                })
                .filter(|x| x.1 > 0)
                .collect();
            let station = rules
                .craft_gate
                .get(&r)
                .map_or("–".into(), |u| format!("{u:?}"));
            let _ = writeln!(
                costs,
                "| `{}` | {} | {r:?} | {station} | {} | {} | {} |",
                a.key,
                a.craft_count,
                list(&cost),
                list(&repair),
                list(&back)
            );
        }
    }

    let mut refine = String::from(BANNER);
    refine.push_str("<!-- Source: data/recipes/refine_*.ron -->\n\n| Recipe | Station | In | Out |\n| --- | --- | --- | --- |\n");
    for (id, r) in &cat.refining {
        let ins = r
            .inputs
            .iter()
            .map(|(m, g)| format!("{} {}", key(*m), kg(*g)))
            .collect::<Vec<_>>()
            .join(" + ");
        let _ = writeln!(
            refine,
            "| `{id}` | {:?} | {ins} | {} {} |",
            r.station,
            key(r.output),
            kg(r.count * cat.unit_g(r.output))
        );
    }

    let mut prog_page = String::from(BANNER);
    prog_page.push_str("<!-- Source: data/progression.ron, data/recipes, data/meta.ron, data/loot/salvage_*.ron -->\n\n");
    prog_page.push_str("| Archetype | Rarity | Stations ready | Materials gathered | First craft | Slowest material |\n| --- | --- | --- | --- | --- | --- |\n");
    let mut points = vec![];
    for a in &craftable {
        for r in CRAFTABLE {
            let Ok(t) = craft_time(&content, &rules, &prog, &a.key, r) else {
                continue;
            };
            let gather = if t.gather_h.is_finite() {
                format!("{:.2} h", t.gather_h)
            } else {
                "never (no income)".into()
            };
            let total = if t.total_h.is_finite() {
                format!("**{:.2} h**", t.total_h)
            } else {
                "–".into()
            };
            let _ = writeln!(
                prog_page,
                "| `{}` | {r:?} | {:.2} h | {gather} | {total} | `{}` |",
                a.key, t.gate_h, t.bottleneck
            );
            if t.total_h.is_finite() {
                points.push(format!("{{\"item\": \"{}\", \"rarity\": \"{r:?}\", \"part\": \"stations\", \"h\": {:.3}}}", a.key, t.gate_h));
                points.push(format!(
                    "{{\"item\": \"{}\", \"rarity\": \"{r:?}\", \"part\": \"materials beyond that\", \"h\": {:.3}}}",
                    a.key,
                    (t.total_h - t.gate_h).max(0.0)
                ));
            }
        }
    }
    prog_page.push_str(
        "\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    prog_page.push_str("  \"description\": \"Hours of play to a first craft per rarity: waiting for the station, then gathering (model, tunable)\",\n");
    prog_page.push_str("  \"width\": \"container\",\n  \"height\": {\"step\": 16},\n");
    let _ = writeln!(
        prog_page,
        "  \"data\": {{\"values\": [\n    {}\n  ]}},",
        points.join(",\n    ")
    );
    prog_page.push_str("  \"transform\": [{\"calculate\": \"datum.item + ' ' + datum.rarity\", \"as\": \"craft\"}],\n");
    prog_page.push_str(
        "  \"layer\": [\n    {\"mark\": {\"type\": \"bar\", \"tooltip\": true}, \"encoding\": {\n",
    );
    prog_page.push_str("      \"y\": {\"field\": \"craft\", \"type\": \"nominal\", \"title\": null, \"sort\": null},\n");
    prog_page.push_str("      \"x\": {\"field\": \"h\", \"type\": \"quantitative\", \"stack\": \"zero\", \"title\": \"hours of play\"},\n");
    prog_page.push_str(
        "      \"color\": {\"field\": \"part\", \"type\": \"nominal\", \"title\": null}}},\n",
    );
    prog_page.push_str("    {\"data\": {\"values\": [{\"h\": 2}, {\"h\": 4}]}, \"mark\": {\"type\": \"rule\", \"strokeDash\": [6, 4], \"color\": \"#c62828\"}, \"encoding\": {\"x\": {\"field\": \"h\", \"type\": \"quantitative\"}}}\n  ]\n}\n```\n");
    prog_page.push_str(
        "\nThe dashed lines mark FATE-45's target for a first Rare craft: 2 to 4 hours.\n",
    );

    Ok(vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/craft-costs.md"),
            contents: costs,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/refining.md"),
            contents: refine,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/progression.md"),
            contents: prog_page,
        },
    ])
}
