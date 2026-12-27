//! Reference tables for the vehicle stats (FATE-33): the constants in
//! `data/stats.ron`, and the nine stats of every vehicle in `data/vehicles/`
//! computed by `fate_game::stats`.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::stats::{StatsConfig, VehicleStats, preview};
use fate_sim::vehicle::{PartLibrary, VehicleDef};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn err(path: &Path, e: impl ToString) -> DocsGenError {
    DocsGenError::Data {
        path: path.to_path_buf(),
        message: e.to_string(),
    }
}

/// The stat names, in display order, with how to read each one's raw value.
fn rows(s: &VehicleStats) -> [(&'static str, f32, String); 9] {
    let d = &s.detail;
    [
        (
            "Top speed",
            s.top_speed.score,
            format!("{:.0} km/h", s.top_speed.raw),
        ),
        (
            "Acceleration",
            s.acceleration.score,
            format!("0–100 in {:.1} s", d.zero_to_100_s),
        ),
        (
            "Handling",
            s.handling.score,
            format!("{:.2}", s.handling.raw),
        ),
        ("Grip", s.grip.score, format!("μ {:.2}", s.grip.raw)),
        (
            "Traction",
            s.traction.score,
            format!("μ {:.2}", s.traction.raw),
        ),
        (
            "Durability",
            s.durability.score,
            format!("{:.0}", s.durability.raw),
        ),
        (
            "Payload",
            s.payload.score,
            format!("{:.0} kg", s.payload.raw),
        ),
        (
            "Efficiency",
            s.efficiency.score,
            format!("{:.1} km/kWh", s.efficiency.raw),
        ),
        (
            "Resonance",
            s.resonance.score,
            format!("{:.0}", s.resonance.raw),
        ),
    ]
}

/// Renders the constants table.
pub fn render_constants(c: &StatsConfig) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/stats.ron -->\n\n| Stat | Physical value x | x_min | x_max |\n| --- | --- | --- | --- |\n");
    let r = |name: &str, what: &str, (lo, hi): (f32, f32), unit: &str| {
        format!("| {name} | {what} | {lo} {unit} | {hi} {unit} |\n")
    };
    t += &r(
        "Top speed",
        "v_max: drive force = drag + rolling, best gear",
        c.top_speed_kmh,
        "km/h",
    );
    t += &r(
        "Acceleration",
        "1 / (0–100 km/h time)",
        c.accel_per_s,
        "1/s",
    );
    t += &r(
        "Handling: steering",
        "steering rate",
        c.steer_rate_rad_s,
        "rad/s",
    );
    t += &r(
        "Handling: CoG",
        "1 / CoG height",
        c.inv_cog_height_per_m,
        "1/m",
    );
    t += &r(
        "Handling: roll",
        "roll stiffness (springs + bars)",
        c.roll_stiffness_nm_rad,
        "N·m/rad",
    );
    t += &r("Grip", "asphalt μ_peak × load sensitivity", c.grip_mu, "");
    t += &r(
        "Traction",
        "mean off-road μ_peak × diff factor",
        c.traction_mu,
        "",
    );
    t += &r(
        "Durability",
        "frame + armour health + Σ break impulse / 1000",
        c.durability,
        "",
    );
    t += &r(
        "Payload",
        "min(spring capacity, frame rating, bed limit)",
        c.payload_kg,
        "kg",
    );
    t += &r(
        "Efficiency",
        "1 / (kWh per km at the efficiency speed)",
        c.efficiency_km_per_kwh,
        "km/kWh",
    );
    t += &r("Resonance", "core chip energy capacity", c.resonance, "");
    let (a, b, w) = c.handling_weights;
    let _ = write!(
        t,
        "\n| Estimator constant | Value |\n| --- | --- |\n\
         | Handling weights (steering, CoG, roll) | {a}, {b}, {w} |\n\
         | Diff factor: open, limited slip, locking | {}, {}, {} |\n\
         | Auto upshift point | {:.0} % of redline |\n\
         | 0–100 integration step | {} s |\n\
         | Efficiency speed | {} km/h |\n\
         | Suspension travel (spring capacity) | {} m |\n\
         | Frame rating | {} kg per point of frame health |\n\
         | Cargo density (bed limit) | {} kg/m³ |\n\
         | Gravity | {} m/s² |\n",
        c.diff_factor_open,
        c.diff_factor_limited_slip,
        c.diff_factor_locking,
        c.shift_rpm_frac * 100.0,
        c.accel_dt_s,
        c.efficiency_speed_kmh,
        c.spring_travel_m,
        c.frame_rating_kg_per_hp,
        c.cargo_density_kg_m3,
        c.gravity_mps2
    );
    for (id, cap) in &c.chip_capacity {
        let _ = writeln!(t, "| Chip capacity: `{id}` | {cap} |");
    }
    GeneratedFile {
        path: format!("{GENERATED_DIR}/stats-constants.md"),
        contents: t,
    }
}

/// Renders the stat table and chart for every vehicle.
pub fn render_vehicles(stats: &[(String, VehicleStats)]) -> Vec<GeneratedFile> {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/vehicles/*.ron, data/parts/*.ron, data/stats.ron -->\n\n");
    t.push_str("| Stat |");
    for (id, _) in stats {
        let _ = write!(t, " `{id}` |");
    }
    t.push_str("\n| --- |");
    for _ in stats {
        t.push_str(" --- |");
    }
    t.push('\n');
    let table: Vec<[(&str, f32, String); 9]> = stats.iter().map(|(_, s)| rows(s)).collect();
    for i in 0..9 {
        let _ = write!(t, "| {} |", table.first().map_or("", |r| r[i].0));
        for r in &table {
            let _ = write!(t, " **{:.0}** ({}) |", r[i].1, r[i].2);
        }
        t.push('\n');
    }

    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/vehicles/*.ron -->\n\n");
    c.push_str(
        "```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    c.push_str("  \"description\": \"The nine stats of every vehicle, 0-100\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 260,\n  \"data\": {\"values\": [\n");
    let mut vals = Vec::new();
    for ((id, _), r) in stats.iter().zip(&table) {
        for (name, score, raw) in r {
            vals.push(format!(
                "    {{\"vehicle\": \"{id}\", \"stat\": \"{name}\", \"score\": {score:.1}, \"value\": \"{raw}\"}}"
            ));
        }
    }
    c.push_str(&vals.join(",\n"));
    c.push_str("\n  ]},\n  \"mark\": {\"type\": \"bar\", \"tooltip\": true},\n  \"encoding\": {\n");
    c.push_str("    \"x\": {\"field\": \"stat\", \"type\": \"nominal\", \"sort\": null, \"title\": null},\n");
    c.push_str("    \"xOffset\": {\"field\": \"vehicle\"},\n");
    c.push_str("    \"y\": {\"field\": \"score\", \"type\": \"quantitative\", \"scale\": {\"domain\": [0, 100]}, \"title\": \"Score (0–100)\"},\n");
    c.push_str("    \"color\": {\"field\": \"vehicle\", \"type\": \"nominal\", \"title\": \"Vehicle\"}\n  }\n}\n```\n");
    vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/vehicle-stats.md"),
            contents: t,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/vehicle-stats-chart.md"),
            contents: c,
        },
    ]
}

/// Generates the FATE-33 reference files from the data under `root`.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/stats.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let config = StatsConfig::parse(&text).map_err(|e| err(&rel, e))?;
    let dir = root.join("data/vehicles");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|source| DocsGenError::Io {
            path: dir.clone(),
            source,
        })?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ron"))
        .collect();
    files.sort();
    let mut defs = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).map_err(|source| DocsGenError::Io {
            path: f.clone(),
            source,
        })?;
        defs.push(VehicleDef::parse(&text, &f.display().to_string()).map_err(|e| err(f, e))?);
    }
    let mut lib = PartLibrary::load_dir(root).map_err(|e| err(&root.join("data/parts"), e))?;
    lib.load_models(root, defs.iter().filter_map(|d| d.model.as_deref()))
        .map_err(|e| err(&dir, e))?;
    let mut stats = Vec::new();
    for (d, f) in defs.iter().zip(&files) {
        // Props do not drive: no stats (FATE-109).
        if d.class == fate_sim::vehicle::VehicleClass::Prop {
            continue;
        }
        stats.push((d.id.clone(), preview(d, &lib).map_err(|e| err(f, e))?));
    }
    let mut out = vec![render_constants(&config)];
    out.extend(render_vehicles(&stats));
    Ok(out)
}
