//! Reference tables for crafting materials, salvage loot and the scavenging
//! rules (FATE-34): `data/materials_items.ron`, `data/loot/salvage_*.ron`
//! and `data/scavenging.ron`.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::craft::{CraftRules, Recipe};
use fate_game::items::{MaterialDefs, ScavengeRules};
use fate_meta::loot::LootTableFile;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn err(path: &Path, e: impl ToString) -> DocsGenError {
    DocsGenError::Data {
        path: path.to_path_buf(),
        message: e.to_string(),
    }
}

fn read(root: &Path, rel: &str) -> Result<String, DocsGenError> {
    let path = root.join(rel);
    std::fs::read_to_string(&path).map_err(|source| DocsGenError::Io { path, source })
}

fn kg(g: f64) -> String {
    format!("{:.1}", g / 1000.0)
}

/// Renders the material table.
pub fn render_materials(defs: &MaterialDefs) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/materials_items.ron -->\n\n");
    t.push_str("| Id | Name | Tier | Unit | Mined from |\n| --- | --- | --- | --- | --- |\n");
    for m in &defs.materials {
        let unit = if m.unit_g >= 1000 && m.unit_g.is_multiple_of(1000) {
            format!("{} kg", m.unit_g / 1000)
        } else {
            format!("{} g", m.unit_g)
        };
        let from = m
            .from_voxel
            .map_or("—".to_string(), |v| format!("`{v:?}` voxels"));
        let _ = writeln!(
            t,
            "| `{}` | {} | {:?} | {} | {} |",
            m.id, m.name, m.tier, unit, from
        );
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/materials-items.md"),
        contents: t,
    }
}

/// Renders the salvage tables (the store's, FATE-136) and a chart of each
/// one's expected grams per scavenge.
pub fn render_loot(defs: &MaterialDefs, tables: &[(String, LootTableFile)]) -> Vec<GeneratedFile> {
    let unit = |m: &str| f64::from(defs.get(m).map_or(0, |d| d.unit_g));
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/loot/scavenge_*.ron -->\n");
    let mut rows = Vec::new();
    for (rel, f) in tables {
        let total: f64 = f.entries.iter().map(|e| f64::from(e.weight)).sum();
        let n = f64::from(f.drops.base);
        let _ = writeln!(
            t,
            "\n**`{}`** (`{rel}`): the fixed lines, then {} picks per scavenge.\n",
            f.source, f.drops.base
        );
        t.push_str("| Material | Units | Chance | Expected per scavenge (kg) |\n| --- | --- | --- | --- |\n");
        let mut sum = 0.0;
        for fl in &f.fixed {
            let (a, b) = fl.amount;
            let x = f64::from(a + b) / 2.0 * unit(&fl.material);
            sum += x;
            rows.push(format!(
                "    {{\"table\": \"{}\", \"material\": \"{}\", \"expected_kg\": {:.3}}}",
                f.source,
                fl.material,
                x / 1000.0
            ));
            let _ = writeln!(t, "| `{}` | {a}–{b} | every scavenge | {} |", fl.material, kg(x));
        }
        for e in &f.entries {
            let Some((a, b)) = e.amount else { continue };
            if b == 0 {
                let _ = writeln!(t, "| (nothing) | | {:.0} % | |", 100.0 * f64::from(e.weight) / total);
                continue;
            }
            for m in &e.pool {
                let x = n * f64::from(e.weight) / total * f64::from(a + b) / 2.0 / e.pool.len() as f64
                    * unit(m);
                sum += x;
                rows.push(format!(
                    "    {{\"table\": \"{}\", \"material\": \"{m}\", \"expected_kg\": {:.3}}}",
                    f.source,
                    x / 1000.0
                ));
                let _ = writeln!(
                    t,
                    "| `{m}` | {a}–{b} | {:.0} % | {} |",
                    100.0 * f64::from(e.weight) / total,
                    kg(x)
                );
            }
        }
        let _ = writeln!(t, "| **Total** | | | **{}** |", kg(sum));
    }

    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/loot/scavenge_*.ron -->\n\n");
    c.push_str(
        "```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    c.push_str("  \"description\": \"Expected kilograms per scavenge, by salvage table\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 260,\n  \"data\": {\"values\": [\n");
    c.push_str(&rows.join(",\n"));
    c.push_str("\n  ]},\n  \"mark\": {\"type\": \"bar\", \"tooltip\": true},\n  \"encoding\": {\n");
    c.push_str("    \"y\": {\"field\": \"table\", \"type\": \"nominal\", \"title\": null},\n");
    c.push_str("    \"x\": {\"field\": \"expected_kg\", \"type\": \"quantitative\", \"stack\": true, \"title\": \"kg per scavenge\"},\n");
    c.push_str("    \"color\": {\"field\": \"material\", \"type\": \"nominal\"}\n  }\n}\n```\n");

    vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/loot-tables.md"),
            contents: t,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/loot-chart.md"),
            contents: c,
        },
    ]
}

/// Renders the scavenging rules.
pub fn render_rules(r: &ScavengeRules) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/scavenging.ron -->\n\n| Rule | Value |\n| --- | --- |\n");
    let _ = writeln!(
        t,
        "| Hold Interact to scavenge | {} s ({} ticks) |",
        r.scavenge_hold_s,
        r.hold_ticks()
    );
    let _ = writeln!(
        t,
        "| Scavenge range, from the node's footprint | {} m |",
        r.scavenge_range_m
    );
    let _ = writeln!(t, "| Pickup collection radius | {} m |", r.pickup_radius_m);
    let _ = writeln!(
        t,
        "| Pickup delay after it appears | {} s |",
        r.pickup_delay_s
    );
    let _ = writeln!(
        t,
        "| Delay before fallen-out cargo can be collected | {} s |",
        r.cargo_pickup_delay_s
    );
    let _ = writeln!(
        t,
        "| Inventory cap per material | {} t |",
        f64::from(r.material_cap_g) / 1e6
    );
    let _ = writeln!(
        t,
        "| Yield guard per material | {} kg/min |",
        r.yield_cap_kg_per_min
    );
    GeneratedFile {
        path: format!("{GENERATED_DIR}/scavenging.md"),
        contents: t,
    }
}

/// Renders the recipe table, the crafting rules and a chart of each
/// recipe's material bill (FATE-35).
pub fn render_recipes(recipes: &[(String, Recipe)], rules: &CraftRules) -> Vec<GeneratedFile> {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/recipes/*.ron, data/crafting.ron -->\n\n");
    t.push_str("| Recipe | Makes | Station | Inputs | Time | Repair at 0 % health, per item |\n| --- | --- | --- | --- | --- | --- |\n");
    for (_, r) in recipes {
        let inputs: Vec<String> = r
            .inputs
            .iter()
            .map(|(m, g)| format!("{} `{m}`", kg(f64::from(*g)) + " kg"))
            .collect();
        let repair: Vec<String> = r
            .inputs
            .iter()
            .map(|(m, g)| {
                let full = f64::from(*g) * f64::from(rules.repair_fraction) / f64::from(r.count);
                format!("{:.0} g `{m}`", full)
            })
            .collect();
        let _ = writeln!(
            t,
            "| `{}` | {} × `{}` ({:?}) | {:?} | {} | {} s | {} |",
            r.id,
            r.count,
            r.output,
            r.rarity,
            r.station,
            inputs.join(", "),
            r.time_s,
            repair.join(", ")
        );
    }
    let _ = writeln!(
        t,
        "\n| Rule | Value |\n| --- | --- |\n| Workbench radius | {} m |\n| Repair fraction of the material bill | {:.0} % |",
        rules.workbench_radius_m,
        rules.repair_fraction * 100.0
    );

    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/recipes/*.ron -->\n\n");
    c.push_str(
        "```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    c.push_str("  \"description\": \"Material bill per craft, kg\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 200,\n  \"data\": {\"values\": [\n");
    let mut rows = Vec::new();
    for (_, r) in recipes {
        for (m, g) in &r.inputs {
            rows.push(format!(
                "    {{\"recipe\": \"{}\", \"material\": \"{m}\", \"kg\": {:.3}}}",
                r.output,
                f64::from(*g) / 1000.0
            ));
        }
    }
    c.push_str(&rows.join(",\n"));
    c.push_str("\n  ]},\n  \"mark\": {\"type\": \"bar\", \"tooltip\": true},\n  \"encoding\": {\n");
    c.push_str("    \"y\": {\"field\": \"recipe\", \"type\": \"nominal\", \"title\": null},\n");
    c.push_str("    \"x\": {\"field\": \"kg\", \"type\": \"quantitative\", \"stack\": \"zero\", \"title\": \"kg per craft\"},\n");
    c.push_str("    \"color\": {\"field\": \"material\", \"type\": \"nominal\", \"title\": \"Material\"}\n  }\n}\n```\n");
    vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/recipes.md"),
            contents: t,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/recipes-chart.md"),
            contents: c,
        },
    ]
}

/// Renders the rules for getting a rolled-over vehicle back on its wheels.
pub fn render_self_right(r: &fate_game::self_right::SelfRightRules) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/self_right.ron -->\n\n| Rule | Value |\n| --- | --- |\n");
    let aside: Vec<String> = r.aside_m.iter().map(|d| format!("{d}")).collect();
    for (k, v) in [
        ("Rolled over: up axis (world y) at or below", format!("{}", r.up_y)),
        ("And slower than", format!("{} m/s", r.max_mps)),
        ("Hold", format!("{} s", r.hold_s)),
        ("Cooldown", format!("{} s", r.cooldown_s)),
        ("Wheels put down above the ground by", format!("{} m", r.clearance_m)),
        ("Goes aside for room by", format!("{} m", aside.join(" or "))),
    ] {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/self-right.md"),
        contents: t,
    }
}

/// Renders the possession rules and every possessable (FATE-36).
pub fn render_possession(
    rules: &fate_game::possess::PossessionRules,
    defs: &[fate_game::possess::PossessableDef],
) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/possession.ron, data/possessables/*.ron -->\n\n| Rule | Value |\n| --- | --- |\n");
    let _ = writeln!(t, "| Range (with line of sight) | {} m |", rules.range_m);
    let _ = writeln!(t, "| Hold Possess to jump | {} s |", rules.hold_s);
    let _ = writeln!(t, "| Camera transition | {} s |", rules.camera_transition_s);
    let _ = writeln!(
        t,
        "| Target score | distance / range + {} × angle / π |",
        rules.angle_weight
    );
    let _ = writeln!(t, "| Line-of-sight ray height | {} m |", rules.eye_height_m);
    t.push_str(
        "\n| Possessable | Kind | Verbs | Control | Cooldown | Effects |\n| --- | --- | --- | --- | --- | --- |\n",
    );
    for d in defs {
        let verbs: Vec<String> = d.verbs.iter().map(|v| format!("{v:?}")).collect();
        let control = if d.duration_s > 0.0 {
            format!("{} s", d.duration_s)
        } else {
            "permanent".into()
        };
        let cooldown = if d.cooldown_s > 0.0 {
            format!("{} s", d.cooldown_s)
        } else {
            "—".into()
        };
        let _ = writeln!(
            t,
            "| `{}` | {:?} | {} | {control} | {cooldown} | {} |",
            d.id,
            d.kind,
            verbs.join(", "),
            if d.effects { "yes" } else { "none (a tool)" }
        );
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/possession.md"),
        contents: t,
    }
}

/// Renders `data/crane.ron` (FATE-125): the crane's controls and magnet.
pub fn render_crane(r: &fate_game::crane::CraneRules) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/crane.ron -->\n\n| Rule | Value |\n| --- | --- |\n");
    let deg = |rad: f32| rad.to_degrees();
    let rows = [
        (
            "Slew speed (3 / 4)".to_string(),
            format!("{} rad/s ({:.0}°/s)", r.slew_rad_s, deg(r.slew_rad_s)),
        ),
        (
            "Slew acceleration".into(),
            format!("{} rad/s²", r.slew_accel_rad_s2),
        ),
        (
            "Slew PD gains".into(),
            format!(
                "$k_p$ {} N·m/rad, $k_d$ {} N·m·s/rad, at most {} N·m",
                r.slew_kp, r.slew_kd, r.slew_max_torque_nm
            ),
        ),
        (
            "Luff speed (1 / 2)".into(),
            format!("{} rad/s ({:.0}°/s)", r.luff_rad_s, deg(r.luff_rad_s)),
        ),
        (
            "Luff acceleration".into(),
            format!("{} rad/s²", r.luff_accel_rad_s2),
        ),
        (
            "Luff range from stowed".into(),
            format!(
                "{} to {} rad ({:.0}° to {:.0}°)",
                r.luff_limits.0,
                r.luff_limits.1,
                deg(r.luff_limits.0),
                deg(r.luff_limits.1)
            ),
        ),
        (
            "Luff PD gains".into(),
            format!(
                "$k_p$ {} N·m/rad, $k_d$ {} N·m·s/rad, at most {} N·m",
                r.luff_kp, r.luff_kd, r.luff_max_torque_nm
            ),
        ),
        (
            "Sway damping".into(),
            format!("{} N·s/m", r.sway_damping_n_s_m),
        ),
        (
            "Magnet face below the hook origin".into(),
            format!("{} m", r.magnet_face_m),
        ),
        (
            "Magnet reach: sideways".into(),
            format!("{} m", r.magnet_radius_m),
        ),
        (
            "Magnet reach: below the face".into(),
            format!("{} m", r.magnet_reach_m),
        ),
        ("Heaviest item".into(), format!("{} kg", r.magnet_max_kg)),
        ("Hold E to drop".into(), format!("{} s", r.drop_hold_s)),
    ];
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/crane.md"),
        contents: t,
    }
}

/// Renders `data/audio.ron` (FATE-39) as a table, and a chart of the four
/// engine loops' gains against rpm. Read as generic RON: the tools may not
/// depend on `fate-audio`.
pub fn render_audio(text: &str) -> Result<Vec<GeneratedFile>, String> {
    let v: ron::Value = ron::from_str(text).map_err(|e| e.to_string())?;
    let ron::Value::Map(map) = v else {
        return Err("data/audio.ron is not a struct".into());
    };
    fn show(v: &ron::Value) -> String {
        match v {
            ron::Value::Number(n) => {
                let f = n.into_f64();
                if f.fract() == 0.0 {
                    format!("{f:.0}")
                } else {
                    format!("{f}")
                }
            }
            ron::Value::Seq(s) => {
                format!("({})", s.iter().map(show).collect::<Vec<_>>().join(", "))
            }
            ron::Value::Map(m) => m
                .iter()
                .map(|(k, v)| format!("{}: {}", show(k), show(v)))
                .collect::<Vec<_>>()
                .join(", "),
            ron::Value::String(s) => s.clone(),
            other => format!("{other:?}"),
        }
    }
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/audio.ron -->\n\n| Setting | Value |\n| --- | --- |\n");
    let mut layers = Vec::new();
    for (k, v) in map.iter() {
        let key = show(k);
        if key == "version" {
            continue;
        }
        if key == "engine_layers_rpm"
            && let ron::Value::Seq(s) = v
        {
            layers = s
                .iter()
                .filter_map(|x| match x {
                    ron::Value::Number(n) => Some(n.into_f64()),
                    _ => None,
                })
                .collect();
        }
        let _ = writeln!(t, "| `{key}` | {} |", show(v));
    }
    if layers.len() != 4 {
        return Err("engine_layers_rpm needs four centres".into());
    }
    // The equal-power crossfade of crates/audio/src/synth.rs.
    let gain = |rpm: f64, i: usize| -> f64 {
        if rpm <= layers[0] {
            return f64::from(u8::from(i == 0));
        }
        if rpm >= layers[3] {
            return f64::from(u8::from(i == 3));
        }
        for k in 0..3 {
            if rpm >= layers[k] && rpm <= layers[k + 1] {
                let a =
                    (rpm - layers[k]) / (layers[k + 1] - layers[k]) * core::f64::consts::FRAC_PI_2;
                if i == k {
                    return a.cos();
                }
                if i == k + 1 {
                    return a.sin();
                }
            }
        }
        0.0
    };
    let names = ["idle", "low", "mid", "high"];
    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/audio.ron -->\n\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
    c.push_str("  \"description\": \"Engine loop gains against rpm (equal-power crossfade)\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 220,\n  \"data\": {\"values\": [\n");
    let mut rows = Vec::new();
    let mut rpm = 600.0;
    while rpm <= 6500.0 {
        for (i, n) in names.iter().enumerate() {
            rows.push(format!(
                "    {{\"rpm\": {rpm:.0}, \"loop\": \"{n}\", \"gain\": {:.3}}}",
                gain(rpm, i)
            ));
        }
        rpm += 100.0;
    }
    c.push_str(&rows.join(",\n"));
    c.push_str(
        "\n  ]},\n  \"mark\": {\"type\": \"line\", \"tooltip\": true},\n  \"encoding\": {\n",
    );
    c.push_str("    \"x\": {\"field\": \"rpm\", \"type\": \"quantitative\", \"title\": \"Engine speed (rpm)\"},\n");
    c.push_str(
        "    \"y\": {\"field\": \"gain\", \"type\": \"quantitative\", \"title\": \"Loop gain\"},\n",
    );
    c.push_str("    \"color\": {\"field\": \"loop\", \"type\": \"nominal\", \"sort\": [\"idle\", \"low\", \"mid\", \"high\"], \"title\": \"Loop\"}\n  }\n}\n```\n");
    Ok(vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/audio.md"),
            contents: t,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/audio-engine-chart.md"),
            contents: c,
        },
    ])
}

/// Generates every FATE-34 and FATE-35 reference file from the data under `root`.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = "data/materials_items.ron";
    let defs = MaterialDefs::parse(&read(root, rel)?).map_err(|e| err(&root.join(rel), e))?;
    let dir = root.join("data/loot");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map_err(|source| DocsGenError::Io {
            path: dir.clone(),
            source,
        })?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("scavenge_") && n.ends_with(".ron"))
        .collect();
    names.sort();
    let mut tables = Vec::new();
    for n in names {
        let rel = format!("data/loot/{n}");
        let t: LootTableFile = ron::from_str(&read(root, &rel)?)
            .map_err(|e| err(&root.join(&rel), e.to_string()))?;
        tables.push((rel, t));
    }
    let rel = "data/scavenging.ron";
    let rules = ScavengeRules::parse(&read(root, rel)?).map_err(|e| err(&root.join(rel), e))?;
    let mut out = vec![render_materials(&defs), render_rules(&rules)];
    out.extend(render_loot(&defs, &tables));

    let dir = root.join("data/recipes");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map_err(|source| DocsGenError::Io {
            path: dir.clone(),
            source,
        })?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".ron"))
        .collect();
    names.sort();
    let mut recipes = Vec::new();
    for n in names {
        let rel = format!("data/recipes/{n}");
        let r = Recipe::parse(&read(root, &rel)?, |m| defs.get(m).is_some())
            .map_err(|e| err(&root.join(&rel), e))?;
        recipes.push((rel, r));
    }
    let rel = "data/crafting.ron";
    let crules = CraftRules::parse(&read(root, rel)?).map_err(|e| err(&root.join(rel), e))?;
    out.extend(render_recipes(&recipes, &crules));

    let dir = root.join("data/possessables");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map_err(|source| DocsGenError::Io {
            path: dir.clone(),
            source,
        })?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".ron"))
        .collect();
    names.sort();
    let mut pdefs = Vec::new();
    for n in names {
        let rel = format!("data/possessables/{n}");
        pdefs.push(
            fate_game::possess::parse_def(&read(root, &rel)?)
                .map_err(|e| err(&root.join(&rel), e))?,
        );
    }
    let rel = "data/possession.ron";
    let prules =
        fate_game::possess::parse_rules(&read(root, rel)?).map_err(|e| err(&root.join(rel), e))?;
    out.push(render_possession(&prules, &pdefs));
    let rel = "data/self_right.ron";
    let srules = fate_game::self_right::SelfRightRules::parse(&read(root, rel)?)
        .map_err(|e| err(&root.join(rel), e))?;
    out.push(render_self_right(&srules));
    let rel = "data/crane.ron";
    let crules = fate_game::crane::CraneRules::parse(&read(root, rel)?)
        .map_err(|e| err(&root.join(rel), e))?;
    out.push(render_crane(&crules));
    let rel = "data/audio.ron";
    out.extend(render_audio(&read(root, rel)?).map_err(|e| err(&root.join(rel), e))?);
    Ok(out)
}
