//! Reference tables for the damage model (FATE-31): the rules and material
//! bills in `data/damage.ron`, a chart of damage against impulse, and every
//! part's health from `data/parts/`.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::damage::DamageRules;
use fate_sim::vehicle::PartLibrary;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn err(path: &Path, e: impl ToString) -> DocsGenError {
    DocsGenError::Data {
        path: path.to_path_buf(),
        message: e.to_string(),
    }
}

fn kinds(k: &[fate_sim::vehicle::PartKind]) -> String {
    k.iter()
        .map(|k| format!("{k:?}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `12345.6` as `12,346`.
fn thousands(v: f32) -> String {
    let n = v.round() as i64;
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// The impulse whose direct hit takes `health`, N·s.
fn destroying_impulse(r: &DamageRules, health: f32) -> f32 {
    r.threshold_ns + health / r.per_ns
}

fn render_rules(r: &DamageRules) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/damage.ron -->\n\n");
    t.push_str("| Rule | Value |\n| --- | --- |\n");
    let rows = [
        (
            "Threshold $J_0$",
            format!("{} N·s per substep", thousands(r.threshold_ns)),
        ),
        ("Damage per N·s $k$", format!("{}", r.per_ns)),
        ("Spread radius $r$", format!("{} m", r.spread_m)),
        ("Underbody share", format!("{}", r.underbody_share)),
        ("Landing gap", format!("{} s", r.landing_gap_s)),
        (
            "Landing: no damage below",
            format!("{} m drop", r.landing_safe_m),
        ),
        (
            "Landing: whole health at",
            format!("{} m drop", r.landing_destroy_m),
        ),
        ("Fall off at 0 health", kinds(&r.detach_at_zero)),
        ("Vital parts", kinds(&r.vital)),
        ("Landing damages", kinds(&r.landing_kinds)),
        (
            "Vital parts destroyed to wreck",
            format!("{}", r.wreck_vital_count),
        ),
        ("Debris lifetime", format!("{} s", r.debris_life_s)),
        (
            "Salvage share of the bill",
            format!("{:.0}%", r.salvage_fraction * 100.0),
        ),
        (
            "Steam below",
            format!("{:.0}% health", r.steam_below * 100.0),
        ),
        (
            "Smoke below",
            format!("{:.0}% health", r.smoke_below * 100.0),
        ),
        (
            "Next vehicle after a wreck (loaner where permanent)",
            match r.loaner_mode {
                fate_game::damage::LoanerMode::AfterSpark => {
                    "when the spark ends (owner's rule)".to_string()
                }
                fate_game::damage::LoanerMode::Fixed => format!("{} s", r.loaner_after_s),
            },
        ),
        ("Spark: longest flight", format!("{} s", r.spark_max_s)),
        ("Spark: speed", format!("{} m/s", r.spark_speed_mps)),
        ("Spark: possesses within", format!("{} m", r.spark_range_m)),
        ("A wreck's husk stays", format!("{} s", r.husk_life_s)),
    ];
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    t.push_str("\n| Kind | Material bill (g per kg of part) |\n| --- | --- |\n");
    for (kind, bill) in &r.bills {
        let b: Vec<String> = bill.iter().map(|(m, g)| format!("`{m}` {g:.0}")).collect();
        let _ = writeln!(t, "| {kind:?} | {} |", b.join(", "));
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/damage-rules.md"),
        contents: t,
    }
}

/// Damage against impulse, with a rule at each art-pickup part's health.
fn render_chart(r: &DamageRules, lib: &PartLibrary) -> GeneratedFile {
    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/damage.ron, data/parts/*.ron -->\n\n```vegalite\n{\n");
    c.push_str("  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    c.push_str("  \"description\": \"Damage from one contact against its impulse, with the health of the art pickup's parts (tunable)\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 280,\n  \"layer\": [\n");
    let pts: Vec<String> = (0..=40)
        .map(|i| {
            let j = i as f32 * 1000.0;
            format!("{{\"impulse\": {j:.0}, \"damage\": {:.1}}}", r.damage(j))
        })
        .collect();
    let _ = writeln!(
        c,
        "    {{\"data\": {{\"values\": [{}]}}, \"mark\": {{\"type\": \"line\"}},",
        pts.join(", ")
    );
    c.push_str("     \"encoding\": {\"x\": {\"field\": \"impulse\", \"type\": \"quantitative\", \"title\": \"Contact impulse J (N·s)\"},\n");
    c.push_str("                  \"y\": {\"field\": \"damage\", \"type\": \"quantitative\", \"title\": \"Damage\"}}},\n");
    let parts = [
        ("Fender", "panel.pickup_fender"),
        ("Hood", "panel.pickup_hood"),
        ("Tyre", "tire.all_terrain"),
        ("Engine", "engine.inline4_rusted"),
    ];
    let rules: Vec<String> = parts
        .iter()
        .filter_map(|(name, id)| {
            let h = lib.part(id)?.health;
            Some(format!(
                "{{\"part\": \"{name} ({h:.0})\", \"health\": {h:.0}}}"
            ))
        })
        .collect();
    let _ = writeln!(
        c,
        "    {{\"data\": {{\"values\": [{}]}}, \"mark\": {{\"type\": \"rule\", \"strokeDash\": [4, 3]}},",
        rules.join(", ")
    );
    c.push_str("     \"encoding\": {\"y\": {\"field\": \"health\", \"type\": \"quantitative\"}, \"color\": {\"field\": \"part\", \"type\": \"nominal\", \"title\": \"Health\"}}}\n");
    c.push_str("  ]\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/damage-chart.md"),
        contents: c,
    }
}

fn render_parts(r: &DamageRules, lib: &PartLibrary) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/parts/*.ron, data/damage.ron -->\n\n");
    t.push_str("| Part | Kind | Mass (kg) | Health | Direct hit that destroys it (N·s) | Salvage as debris |\n");
    t.push_str("| --- | --- | --- | --- | --- | --- |\n");
    for (id, p) in &lib.parts {
        let salvage: Vec<String> = r
            .salvage(p.kind, p.mass)
            .into_iter()
            .map(|(m, g)| {
                format!(
                    "{} {:.1} kg",
                    m.trim_start_matches("mat."),
                    g as f32 / 1000.0
                )
            })
            .collect();
        let _ = writeln!(
            t,
            "| `{id}` | {:?} | {} | {} | {} | {} |",
            p.kind,
            thousands(p.mass),
            thousands(p.health),
            thousands(destroying_impulse(r, p.health)),
            salvage.join(", ")
        );
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/part-health.md"),
        contents: t,
    }
}

/// Health left after one landing against the drop height, for the landing
/// kinds (tyres, suspension, the frame): the frame at 0 is a wreck.
fn render_landing_chart(r: &DamageRules) -> GeneratedFile {
    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/damage.ron -->\n\n```vegalite\n{\n");
    c.push_str("  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    c.push_str("  \"description\": \"Health left after one landing against the drop height: the frame at 0 wrecks the vehicle (tunable)\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 260,\n  \"layer\": [\n");
    let mut pts = Vec::new();
    for k in &r.landing_kinds {
        for i in 0..=30 {
            let h = i as f32;
            let share = (h - r.landing_safe_m).max(0.0)
                / (r.landing_destroy_m - r.landing_safe_m).max(0.01)
                * r.underbody_share;
            pts.push(format!(
                "{{\"m\": {h}, \"left\": {:.1}, \"part\": \"{k:?}\"}}",
                ((1.0 - share).max(0.0) * 100.0)
            ));
        }
    }
    let _ = writeln!(
        c,
        "    {{\"data\": {{\"values\": [{}]}}, \"mark\": {{\"type\": \"line\"}},",
        pts.join(", ")
    );
    c.push_str("     \"encoding\": {\"x\": {\"field\": \"m\", \"type\": \"quantitative\", \"title\": \"Drop height h (m)\"},\n");
    c.push_str("                  \"y\": {\"field\": \"left\", \"type\": \"quantitative\", \"title\": \"Health left (%)\"},\n");
    c.push_str("                  \"color\": {\"field\": \"part\", \"type\": \"nominal\", \"title\": \"Part kind\"},\n");
    c.push_str(
        "                  \"strokeDash\": {\"field\": \"part\", \"type\": \"nominal\"}}},\n",
    );
    let _ = writeln!(
        c,
        "    {{\"data\": {{\"values\": [{{\"m\": {}}}]}}, \"mark\": {{\"type\": \"rule\", \"strokeDash\": [4, 3]}}, \"encoding\": {{\"x\": {{\"field\": \"m\", \"type\": \"quantitative\"}}}}}}",
        r.landing_destroy_m
    );
    c.push_str("  ]\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/damage-landing-chart.md"),
        contents: c,
    }
}

/// What breaking down each garageable vehicle's frame gives (FATE-46).
fn render_frame_scrap(root: &Path, lib: &PartLibrary) -> Result<GeneratedFile, DocsGenError> {
    let rules = fate_game::garage::GarageRules::builtin();
    let w = fate_game::garage::WreckRules::builtin();
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/vehicles/*.ron, data/parts/*.ron, data/damage.ron, data/meta.ron -->\n\n");
    let _ = writeln!(
        t,
        "| Vehicle | Frame | Frame mass (kg) | Craft cost (`{}`, kg) | Breakdown gives (kg, {:.0}%) |",
        w.scrap_material,
        w.frame_scrap_fraction * 100.0
    );
    t.push_str("| --- | --- | --- | --- | --- |\n");
    let mut files: Vec<_> = std::fs::read_dir(root.join("data/vehicles"))
        .map_err(|source| DocsGenError::Io {
            path: root.join("data/vehicles"),
            source,
        })?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    files.sort();
    for f in files {
        let text = std::fs::read_to_string(&f).map_err(|source| DocsGenError::Io {
            path: f.clone(),
            source,
        })?;
        let Ok(d) = fate_sim::vehicle::VehicleDef::parse(&text, &f.display().to_string()) else {
            continue;
        };
        if !rules.garageable(&d) {
            continue;
        }
        let Some(frame) = lib.part(&d.frame) else {
            continue;
        };
        let _ = writeln!(
            t,
            "| `{}` | `{}` | {} | {:.1} | {:.1} |",
            d.id,
            d.frame,
            thousands(frame.mass),
            w.frame_cost_g(frame.mass) as f32 / 1000.0,
            w.frame_scrap_g(frame.mass) as f32 / 1000.0
        );
    }
    Ok(GeneratedFile {
        path: format!("{GENERATED_DIR}/wreck-frame-scrap.md"),
        contents: t,
    })
}

/// The damage reference files.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/damage.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let rules = DamageRules::parse(&text).map_err(|e| err(&rel, e))?;
    let lib = PartLibrary::load_dir(root).map_err(|e| err(&root.join("data/parts"), e))?;
    Ok(vec![
        render_rules(&rules),
        render_chart(&rules, &lib),
        render_parts(&rules, &lib),
        render_landing_chart(&rules),
        render_frame_scrap(root, &lib)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hood_falls_to_a_16_500_ns_hit() {
        let r = DamageRules::builtin();
        assert_eq!(destroying_impulse(r, 300.0), 16_500.0);
        assert_eq!(thousands(16_500.0), "16,500");
        assert_eq!(thousands(950.0), "950");
        assert_eq!(thousands(1_234_567.0), "1,234,567");
    }
}
