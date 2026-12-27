//! Reference tables for the single-player LOD tiers (§20): the rules in
//! `data/lod.ron`, where each boundary switches up and down, and a chart of
//! the tier against the distance from the player, both ways.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::lod::LodRules;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn render_rules(r: &LodRules) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/lod.ron -->\n\n");
    t.push_str("| Rule | Value |\n| --- | --- |\n");
    let rows = [
        ("Tier 1 within", format!("{} m", r.near_m)),
        (
            "Tier 2 within (tier 3 beyond)",
            format!("{} m", r.chassis_m),
        ),
        ("Hysteresis", format!("± {} m", r.hysteresis_m)),
        (
            "Dwell before moving down",
            format!(
                "{} ticks ({:.1} s)",
                r.dwell_ticks,
                r.dwell_ticks as f32 / 60.0
            ),
        ),
        (
            "The player's own vehicle stays at tier 1 or better within",
            format!("{} m", r.home_keep_m),
        ),
        (
            "Tier 3 moves up once ground is within",
            format!("{} m below", r.ground_probe_m),
        ),
        (
            "Tier 2 ray start above the wheel centre",
            format!("{} m", r.ray_lift_m),
        ),
    ];
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    t.push_str("\n| Boundary | Moves down (going away) beyond | Moves up (coming back) inside |\n| --- | --- | --- |\n");
    let h = r.hysteresis_m;
    let _ = writeln!(
        t,
        "| Tier 1 ↔ 2 | {} m | {} m |",
        r.near_m + h,
        r.near_m - h
    );
    let _ = writeln!(
        t,
        "| Tier 2 ↔ 3 | {} m | {} m |",
        r.chassis_m + h,
        r.chassis_m - h
    );
    GeneratedFile {
        path: format!("{GENERATED_DIR}/lod-rules.md"),
        contents: t,
    }
}

/// The tier at each distance, walking out from the player and then back.
fn render_chart(r: &LodRules) -> GeneratedFile {
    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/lod.ron -->\n\n```vegalite\n{\n");
    c.push_str("  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    c.push_str("  \"description\": \"The LOD tier of a vehicle against its distance from the player, going away and coming back (tunable)\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 220,\n");
    let max = (r.chassis_m * 1.25).round() as i32;
    let step = 2;
    let mut pts = Vec::new();
    let mut t = 1u8;
    for d in (0..=max).step_by(step) {
        t = r.next_tier(t, d as f32);
        pts.push(format!(
            "{{\"d\": {d}, \"tier\": {t}, \"way\": \"Going away\"}}"
        ));
    }
    for d in (0..=max).rev().step_by(step) {
        t = r.next_tier(t, d as f32);
        pts.push(format!(
            "{{\"d\": {d}, \"tier\": {t}, \"way\": \"Coming back\"}}"
        ));
    }
    let _ = writeln!(c, "  \"data\": {{\"values\": [{}]}},", pts.join(", "));
    c.push_str(
        "  \"mark\": {\"type\": \"line\", \"interpolate\": \"step-after\", \"strokeWidth\": 2},\n",
    );
    c.push_str("  \"encoding\": {\n");
    c.push_str("    \"x\": {\"field\": \"d\", \"type\": \"quantitative\", \"title\": \"Distance from the player (m)\"},\n");
    c.push_str("    \"y\": {\"field\": \"tier\", \"type\": \"quantitative\", \"title\": \"Tier\", \"scale\": {\"domain\": [0.5, 3.5]}, \"axis\": {\"values\": [1, 2, 3]}},\n");
    c.push_str("    \"color\": {\"field\": \"way\", \"type\": \"nominal\", \"title\": null},\n");
    c.push_str(
        "    \"strokeDash\": {\"field\": \"way\", \"type\": \"nominal\", \"legend\": null}\n",
    );
    c.push_str("  }\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/lod-chart.md"),
        contents: c,
    }
}

/// The LOD reference files.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/lod.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let rules = LodRules::parse(&text).map_err(|message| DocsGenError::Data {
        path: rel.clone(),
        message,
    })?;
    Ok(vec![render_rules(&rules), render_chart(&rules)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boundaries_are_offset_by_the_hysteresis() {
        let f = render_rules(LodRules::builtin());
        assert!(
            f.contents.contains("| Tier 1 ↔ 2 | 160 m | 140 m |"),
            "{}",
            f.contents
        );
        assert!(f.contents.contains("| Tier 2 ↔ 3 | 610 m | 590 m |"));
    }
}
