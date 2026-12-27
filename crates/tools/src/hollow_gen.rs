//! Hollow drone reference pages (FATE-50): the drone kinds from
//! `data/enemies/hollow.ron`, their damage per second and time to kill, the
//! senses and spawn rules, and ram damage against speed with a chart.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::ai::anim::PartMotion;
use fate_game::ai::{Attack, HollowFile, Motion};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// Example vehicle masses for the ram chart, kg: a light car, the pickup's
/// class and a box truck.
const RAM_MASSES: [(&str, f32); 3] = [
    ("1,200 kg car", 1200.0),
    ("2,400 kg pickup", 2400.0),
    ("7,500 kg truck", 7500.0),
];

/// Every Hollow page.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let path = root.join("data/enemies/hollow.ron");
    let text = std::fs::read_to_string(&path).map_err(|e| DocsGenError::Data {
        path: path.clone(),
        message: e.to_string(),
    })?;
    let f = HollowFile::parse(&text).map_err(|message| DocsGenError::Data { path, message })?;

    let mut kinds = String::from(BANNER);
    kinds.push_str("<!-- Source: data/enemies/hollow.ron -->\n\n");
    kinds.push_str("| Kind | Id | Moves | HP | Speed | Attack | Damage per second | Flees below | Loot |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for k in &f.kinds {
        let moves = match k.motion {
            Motion::Ground => "ground (flow field)".to_string(),
            Motion::Air { hover_m } => format!("air, {hover_m} m up (velocity obstacles)"),
        };
        let (attack, dps) = match k.attack {
            Attack::Melee {
                damage,
                interval_s,
                reach_m,
            } => (
                format!("melee {damage} every {interval_s} s, {reach_m} m reach"),
                damage / interval_s,
            ),
            Attack::Beam {
                damage,
                rate_hz,
                range_m,
            } => (
                format!("beam {damage} × {rate_hz}/s to {range_m} m"),
                damage * rate_hz,
            ),
        };
        let flee = k
            .flee_below_hp_frac
            .map_or("–".to_string(), |x| format!("{:.0} % HP", x * 100.0));
        let _ = writeln!(
            kinds,
            "| {} | `{}` | {moves} | {} | {} m/s ({:.0} km/h) | {attack} | {dps:.1} | {flee} | `{}` |",
            k.name,
            k.id,
            k.hp,
            k.speed_mps,
            k.speed_mps * 3.6,
            k.loot
        );
    }

    let mut rules = String::from(BANNER);
    rules.push_str("<!-- Source: data/enemies/hollow.ron -->\n\n| Rule | Value |\n| --- | --- |\n");
    let s = &f.senses;
    let sp = &f.spawn;
    let n = &f.nav;
    let rows: Vec<(&str, String)> = vec![
        ("Sight (line of sight needed)", format!("{} m", s.sight_m)),
        ("Gunfire heard within", format!("{} m", s.gunfire_m)),
        (
            "Wind-up from first sight to the chase",
            format!("{} s", s.alert_s),
        ),
        (
            "Target lost for this long: go home",
            format!("{} s", s.lose_target_s),
        ),
        ("A chase gives up beyond", format!("{} m", s.give_up_m)),
        (
            "Line-of-sight ray per drone, every",
            format!("{} s", s.look_s),
        ),
        (
            "Skitter close-in (off the nose)",
            format!(
                "within {} m plus its braking distance, at most {} m/s",
                s.close_in_m, s.close_in_mps
            ),
        ),
        (
            "Ram: counts above, damage",
            format!("{} km/h, mass × Δv / {}", f.ram.min_kmh, f.ram.divisor),
        ),
        (
            "Most active drones near a player",
            format!("{} within {} m", sp.max_active, sp.active_within_m),
        ),
        (
            "No spawn within",
            format!("{} m of a player, or in view", sp.min_player_m),
        ),
        (
            "Drones per nest",
            format!("{} to {}", sp.nest_min, sp.nest_max),
        ),
        (
            "Nest refills after it is cleared",
            format!("{} s ({} min)", sp.nest_respawn_s, sp.nest_respawn_s / 60.0),
        ),
        ("Spawn scatter", format!("{} m", sp.scatter_m)),
        (
            "A quiet nest sleeps with no player within",
            format!("{} m", sp.sleep_beyond_m),
        ),
        (
            "Nav grid",
            format!(
                "{} m cells, {} × {} per tile, ground normal up ≥ {}, step ≤ {} m",
                n.cell_m, n.tile_cells, n.tile_cells, n.min_normal_y, n.max_step_m
            ),
        ),
        (
            "Flow field",
            format!(
                "{} m around the target, rebuilt every {} s as it moves",
                n.reach_m, n.rebuild_s
            ),
        ),
        (
            "Wasp avoidance",
            format!(
                "{} headings, {} s horizon, {} m gap",
                f.avoid.samples, f.avoid.horizon_s, f.avoid.separation_m
            ),
        ),
        (
            "Skitter separation",
            format!(
                "closer than both radii plus {} m: push apart at up to {} m/s",
                f.avoid.separation_m, f.avoid.push_mps
            ),
        ),
    ];
    for (k, v) in rows {
        let _ = writeln!(rules, "| {k} | {v} |");
    }

    let mut ram = String::from(BANNER);
    ram.push_str("<!-- Source: data/enemies/hollow.ron (ram, kinds) -->\n\n");
    ram.push_str(
        "```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    ram.push_str("  \"description\": \"Ram damage against closing speed for three example vehicle masses, with each drone's hit points\",\n");
    ram.push_str("  \"width\": \"container\",\n  \"height\": 260,\n");
    let mut pts = Vec::new();
    let mut kmh = 0.0_f32;
    while kmh <= 120.0 {
        for (label, m) in RAM_MASSES {
            let dmg = if kmh >= f.ram.min_kmh {
                m * (kmh / 3.6) / f.ram.divisor
            } else {
                0.0
            };
            pts.push(format!(
                "{{\"kmh\": {kmh}, \"vehicle\": \"{label}\", \"damage\": {dmg:.1}}}"
            ));
        }
        kmh += 5.0;
    }
    let hp: Vec<String> = f
        .kinds
        .iter()
        .map(|k| format!("{{\"hp\": {}, \"kind\": \"{} HP\"}}", k.hp, k.name))
        .collect();
    let _ = writeln!(
        ram,
        "  \"layer\": [\n    {{\"data\": {{\"values\": [\n      {}\n    ]}},",
        pts.join(",\n      ")
    );
    ram.push_str("     \"mark\": {\"type\": \"line\", \"tooltip\": true, \"interpolate\": \"step-after\"},\n");
    ram.push_str("     \"encoding\": {\"x\": {\"field\": \"kmh\", \"type\": \"quantitative\", \"title\": \"closing speed, km/h\"},\n");
    ram.push_str("       \"y\": {\"field\": \"damage\", \"type\": \"quantitative\", \"title\": \"ram damage\", \"scale\": {\"domain\": [0, 200], \"clamp\": true}},\n");
    ram.push_str(
        "       \"color\": {\"field\": \"vehicle\", \"type\": \"nominal\", \"title\": null}}},\n",
    );
    let _ = writeln!(ram, "    {{\"data\": {{\"values\": [{}]}},", hp.join(", "));
    ram.push_str(
        "     \"mark\": {\"type\": \"rule\", \"strokeDash\": [6, 4], \"color\": \"#c62828\"},\n",
    );
    ram.push_str("     \"encoding\": {\"y\": {\"field\": \"hp\", \"type\": \"quantitative\"}, \"tooltip\": [{\"field\": \"kind\"}]}}\n  ]\n}\n```\n");
    let _ = writeln!(
        ram,
        "\nNo damage below {} km/h. The dashed lines are the drones' hit points: a ram above a line kills that kind in one hit. The masses are examples; the game uses the vehicle's attached mass.",
        f.ram.min_kmh
    );

    Ok(vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/hollow-kinds.md"),
            contents: kinds,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/hollow-rules.md"),
            contents: rules,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/hollow-ram.md"),
            contents: ram,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/hollow-parts.md"),
            contents: parts_page(&f),
        },
    ])
}

/// The moving parts of each kind's model, from `parts` in the RON.
fn parts_page(f: &HollowFile) -> String {
    let mut out = String::from(BANNER);
    out.push_str("<!-- Source: data/enemies/hollow.ron (model, parts) -->\n\n");
    out.push_str(
        "| Kind | Model | Node | Hangs from | Motion |\n| --- | --- | --- | --- | --- |\n",
    );
    for k in &f.kinds {
        let model = k.model.as_deref().unwrap_or("–");
        for p in &k.parts {
            let motion = match &p.motion {
                PartMotion::Spin { rpm } => format!("spins about up at {rpm} rpm"),
                PartMotion::Bank { axis, max_deg } => format!(
                    "banks up to ±{max_deg}° about its length ({:.3}, {:.3}, {:.3}) into the flight direction",
                    axis.0, axis.1, axis.2
                ),
                PartMotion::Gait {
                    swing_deg,
                    lift_deg,
                    stride_m,
                    group,
                    ..
                } => format!(
                    "walks: swings ±{swing_deg}° about up, lifts up to {lift_deg}°, {stride_m} m stride, tripod {group}"
                ),
            };
            let _ = writeln!(
                out,
                "| {} | `{model}` | `{}` | {} | {motion} |",
                k.name,
                p.node,
                p.parent
                    .as_deref()
                    .map_or("the root".to_string(), |x| format!("`{x}`"))
            );
        }
    }
    out
}
