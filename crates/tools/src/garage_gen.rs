//! Reference tables for the garage (FATE-98): the rules in
//! `data/garage.ron`, and every garageable vehicle's weapon mounts, stock
//! carried mass and frame rating, as a table and a chart.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::garage::GarageRules;
use fate_game::garage::fitting::stock_kg;
use fate_sim::vehicle::{PartLibrary, VehicleDef};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn err(path: &Path, e: impl ToString) -> DocsGenError {
    DocsGenError::Data {
        path: path.to_path_buf(),
        message: e.to_string(),
    }
}

/// One garageable vehicle's numbers.
struct Row {
    id: String,
    class: String,
    mounts: String,
    stock_kg: f32,
    rating_kg: f32,
}

fn rows(rules: &GarageRules, lib: &PartLibrary, vehicles: &[VehicleDef]) -> Vec<Row> {
    vehicles
        .iter()
        .filter(|d| rules.garageable(d))
        .map(|d| {
            let stock_kg = stock_kg(d, lib);
            let mounts: Vec<String> = d.weapon_mounts.iter().map(|m| m.label.clone()).collect();
            Row {
                id: d.id.clone(),
                class: format!("{:?}", d.class),
                mounts: if mounts.is_empty() {
                    "—".into()
                } else {
                    mounts.join(", ")
                },
                stock_kg,
                rating_kg: rules.frame_rating * stock_kg,
            }
        })
        .collect()
}

fn render_rules(r: &GarageRules) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/garage.ron -->\n\n| Rule | Value |\n| --- | --- |\n");
    let needs: Vec<String> = r.needs.iter().map(|k| format!("{k:?}")).collect();
    let rows = [
        (
            "Capacity",
            format!(
                "{} + {} per settlement tier",
                r.capacity_base, r.capacity_per_tier
            ),
        ),
        ("Exotic parts per vehicle", r.max_exotic_parts.to_string()),
        (
            "Exotic weapons per vehicle",
            r.max_exotic_weapons.to_string(),
        ),
        (
            "Frame rating $f$",
            format!("{} × the stock parts' mass", r.frame_rating),
        ),
        ("Needed part kinds", needs.join(", ")),
        (
            "Construction machines (no weapons, no garage)",
            r.construction
                .iter()
                .map(|c| format!("`{c}`"))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        ("Longest name", format!("{} characters", r.name_max_chars)),
        (
            "Loaner",
            format!(
                "{} (`{}`): {}; every part at {:.0}–{:.0} % condition; no weapons; scrap finish (tint {:?}, {:.0} % mix, roughness ≥ {})",
                r.loaner.name,
                r.loaner.vehicle,
                if r.loaner.parts.is_empty() {
                    "stock parts".to_string()
                } else {
                    let mut swaps: Vec<String> = r
                        .loaner
                        .parts
                        .iter()
                        .map(|(_, p)| format!("`{p}`"))
                        .collect();
                    swaps.dedup();
                    format!("{} in place of the file's", swaps.join(", "))
                },
                r.loaner.condition.0 * 100.0,
                r.loaner.condition.1 * 100.0,
                r.loaner.look.tint,
                r.loaner.look.amount * 100.0,
                r.loaner.look.roughness,
            ),
        ),
    ];
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/garage-rules.md"),
        contents: t,
    }
}

fn render_ratings(rows: &[Row]) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/garage.ron, data/vehicles/*.ron, data/parts/*.ron -->\n\n");
    t.push_str("| Vehicle | Class | Weapon mounts | Stock parts (kg) | Frame rating (kg) | Headroom (kg) |\n");
    t.push_str("| --- | --- | --- | --- | --- | --- |\n");
    for r in rows {
        let _ = writeln!(
            t,
            "| `{}` | {} | {} | {:.0} | {:.0} | {:.0} |",
            r.id,
            r.class,
            r.mounts,
            r.stock_kg,
            r.rating_kg,
            r.rating_kg - r.stock_kg
        );
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/garage-ratings.md"),
        contents: t,
    }
}

fn render_chart(rows: &[Row]) -> GeneratedFile {
    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/garage.ron, data/vehicles/*.ron, data/parts/*.ron -->\n\n```vegalite\n{\n");
    c.push_str("  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    c.push_str("  \"description\": \"Stock carried mass and frame rating per garageable vehicle (tunable)\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 300,\n");
    let vals: Vec<String> = rows
        .iter()
        .flat_map(|r| {
            let name = r.id.trim_start_matches("vehicle.");
            [
                format!(
                    "{{\"vehicle\": \"{name}\", \"what\": \"Stock parts\", \"kg\": {:.0}}}",
                    r.stock_kg
                ),
                format!(
                    "{{\"vehicle\": \"{name}\", \"what\": \"Headroom to the rating\", \"kg\": {:.0}}}",
                    r.rating_kg - r.stock_kg
                ),
            ]
        })
        .collect();
    let _ = writeln!(c, "  \"data\": {{\"values\": [{}]}},", vals.join(", "));
    c.push_str("  \"mark\": {\"type\": \"bar\"},\n");
    c.push_str("  \"encoding\": {\n");
    c.push_str("    \"y\": {\"field\": \"vehicle\", \"type\": \"nominal\", \"sort\": \"-x\", \"title\": null},\n");
    c.push_str("    \"x\": {\"field\": \"kg\", \"type\": \"quantitative\", \"stack\": true, \"title\": \"Carried mass (kg)\"},\n");
    c.push_str("    \"color\": {\"field\": \"what\", \"type\": \"nominal\", \"title\": null, \"sort\": [\"Stock parts\", \"Headroom to the rating\"]}\n");
    c.push_str("  }\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/garage-rating-chart.md"),
        contents: c,
    }
}

/// The garage reference files.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/garage.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let rules = GarageRules::parse(&text).map_err(|e| err(&rel, e))?;
    let lib = PartLibrary::load_dir(root).map_err(|e| err(&root.join("data/parts"), e))?;
    let dir = root.join("data/vehicles");
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|source| DocsGenError::Io {
            path: dir.clone(),
            source,
        })?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ron"))
        .collect();
    paths.sort();
    let mut vehicles = Vec::new();
    for p in paths {
        let text = std::fs::read_to_string(&p).map_err(|source| DocsGenError::Io {
            path: p.clone(),
            source,
        })?;
        vehicles.push(VehicleDef::parse(&text, &p.to_string_lossy()).map_err(|e| err(&p, e))?);
    }
    vehicles.sort_by(|a, b| a.id.cmp(&b.id));
    let rows = rows(&rules, &lib, &vehicles);
    Ok(vec![
        render_rules(&rules),
        render_ratings(&rows),
        render_chart(&rows),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sedan_carries_604_kg_and_is_rated_for_755() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let lib = PartLibrary::load_dir(&root).expect("parts");
        let d = fate_game::content::vehicle("vehicle.sedan").expect("sedan");
        let r = rows(GarageRules::builtin(), &lib, &[d]);
        assert_eq!(r[0].stock_kg.round(), 604.0);
        assert_eq!(r[0].rating_kg.round(), 755.0);
    }
}
