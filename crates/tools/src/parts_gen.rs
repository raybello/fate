//! Part and vehicle reference tables for `fate-tools docs-gen` (FATE-22),
//! rendered from `data/parts/*.ron` and `data/vehicles/*.ron`.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use fate_sim::vehicle::{
    JointKindDef, JointTemplate, MeshRef, PartLibrary, PrimShape, Surface, VehicleDef, mount_joints,
};

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn err(path: &Path, e: impl ToString) -> DocsGenError {
    DocsGenError::Data {
        path: path.to_path_buf(),
        message: e.to_string(),
    }
}

fn mesh_label(s: &str) -> String {
    match MeshRef::parse(s) {
        Some(MeshRef::Node { node, .. }) => format!("glb `{node}`"),
        Some(MeshRef::Prim(PrimShape::Box(x, y, z))) => format!("box {x}×{y}×{z}"),
        Some(MeshRef::Prim(PrimShape::Cylinder(r, hw))) => format!("cylinder r {r}, hw {hw}"),
        Some(MeshRef::Prim(PrimShape::Ball(r))) => format!("ball r {r}"),
        Some(MeshRef::Compound) => "compound".into(),
        Some(MeshRef::Wheel) => "wheel (from tyre size)".into(),
        Some(MeshRef::None) => "none (mass only)".into(),
        None => format!("`{s}`"),
    }
}

/// One-line description of a joint template.
pub fn joint_label(t: &JointTemplate) -> String {
    let mut s = match t.kind {
        JointKindDef::Fixed => "Fixed".to_string(),
        JointKindDef::Revolute(None) => "Revolute, free".to_string(),
        JointKindDef::Revolute(Some((a, b))) => format!("Revolute, {a} to {b} rad"),
        JointKindDef::Prismatic(None) => "Prismatic".to_string(),
        JointKindDef::Prismatic(Some((a, b))) => format!("Prismatic, {a} to {b} m"),
        JointKindDef::Spring {
            rest,
            stiffness,
            damping,
        } => format!("Spring, rest {rest} m, k {stiffness} N/m, c {damping} N·s/m"),
        JointKindDef::Spherical => "Spherical".to_string(),
        JointKindDef::Distance(a, b) => format!("Distance {a} to {b} m"),
    };
    if t.motor {
        s.push_str(", motor");
    }
    s
}

fn brk(t: &JointTemplate) -> String {
    t.break_impulse
        .map_or_else(|| "—".to_string(), |b| format!("{b:.0}"))
}

fn grip_chart(desc: &str, x_title: &str, rows: &[(String, f32, f32)]) -> String {
    let mut t = String::from(
        "```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    let _ = writeln!(t, "  \"description\": \"{desc}\",");
    t.push_str("  \"width\": \"container\",\n  \"height\": 240,\n  \"data\": {\"values\": [\n");
    let n = rows.len();
    for (i, (series, x, y)) in rows.iter().enumerate() {
        let sep = if i + 1 < n { "," } else { "" };
        let _ = writeln!(
            t,
            "    {{\"series\": \"{series}\", \"x\": {x:.3}, \"y\": {y:.4}}}{sep}"
        );
    }
    t.push_str("  ]},\n  \"mark\": {\"type\": \"line\", \"tooltip\": true},\n  \"encoding\": {\n");
    let _ = writeln!(
        t,
        "    \"x\": {{\"field\": \"x\", \"type\": \"quantitative\", \"title\": \"{x_title}\"}},"
    );
    t.push_str(
        "    \"y\": {\"field\": \"y\", \"type\": \"quantitative\", \"title\": \"Force / Fz\"},\n",
    );
    t.push_str("    \"color\": {\"field\": \"series\", \"type\": \"nominal\", \"title\": null}\n  }\n}\n```\n");
    t
}

/// Grip-against-slip charts and the model constants, from
/// `data/tire_model.ron` and the tyre parts (FATE-25).
fn tire_charts(root: &Path, lib: &PartLibrary) -> Result<Vec<GeneratedFile>, DocsGenError> {
    use fate_sim::tire::{TireModelDef, brush_force};
    let rel = root.join("data/tire_model.ron");
    let text = std::fs::read_to_string(&rel).map_err(|e| err(&rel, e))?;
    let d = TireModelDef::parse(&text, "data/tire_model.ron").map_err(|e| err(&rel, e))?;
    let fz = d.nominal_load_n;
    let v = 20.0f32; // ground speed for the slide-speed blend, m/s
    let kappas: Vec<f32> = (0..=40).map(|i| i as f32 * 0.0125).collect();
    let alphas_deg: Vec<f32> = (0..=30).map(|i| i as f32 * 0.5).collect();
    let long =
        |g: &fate_sim::vehicle::SurfaceGrip, k: f32| brush_force(&d, g, k, 0.0, fz, k * v).0 / fz;
    let lat = |g: &fate_sim::vehicle::SurfaceGrip, a_deg: f32| {
        let ta = a_deg.to_radians().tan();
        (-brush_force(&d, g, 0.0, ta, fz, ta * (v + d.slip_min_speed_mps)).1) / fz
    };
    let mut out = Vec::new();

    // Per surface, for the stock all-terrain tyre.
    let src = "<!-- Source: data/tire_model.ron, data/parts/tire_*.ron -->\n\n";
    if let Some(at) = lib.part("tire.all_terrain").and_then(|p| p.tire()) {
        let mut lrows = Vec::new();
        let mut arows = Vec::new();
        for (s, g) in &at.surfaces {
            for &k in &kappas {
                lrows.push((format!("{s:?}"), k, long(g, k)));
            }
            for &a in &alphas_deg {
                arows.push((format!("{s:?}"), a, lat(g, a)));
            }
        }
        let mut t = String::from(BANNER);
        t.push_str(src);
        t.push_str("Longitudinal, `tire.all_terrain`, Fz = nominal load, 20 m/s:\n\n");
        t.push_str(&grip_chart(
            "All-terrain tyre: longitudinal force against slip ratio, per surface",
            "Slip ratio κ",
            &lrows,
        ));
        t.push_str("\nLateral, same tyre:\n\n");
        t.push_str(&grip_chart(
            "All-terrain tyre: lateral force against slip angle, per surface",
            "Slip angle α (°)",
            &arows,
        ));
        out.push(GeneratedFile {
            path: format!("{GENERATED_DIR}/tire-grip-surfaces.md"),
            contents: t,
        });
    }

    // Combined slip (FATE-121): the lateral force left as the wheel brakes
    // towards a lock, at several slip angles. At κ = −1 the patch slides,
    // and the friction circle leaves only μ Fz sin α to the side.
    if let Some(g) = lib
        .part("tire.all_terrain")
        .and_then(|p| p.tire())
        .and_then(|s| {
            s.surfaces
                .get(&fate_sim::vehicle::Surface::Asphalt)
                .copied()
        })
    {
        let mut rows = Vec::new();
        for a_deg in [2.0f32, 5.0, 10.0, 20.0] {
            let ta = a_deg.to_radians().tan();
            for i in 0..=40 {
                let k = -(i as f32) * 0.025;
                let slide = ((k * v).powi(2) + (ta * v).powi(2)).sqrt();
                let fy = -brush_force(&d, &g, k, ta, fz, slide).1 / fz;
                rows.push((format!("α = {a_deg}°"), k, fy));
            }
        }
        let mut t = String::from(BANNER);
        t.push_str(src);
        t.push_str("Lateral force while braking, `tire.all_terrain` on asphalt, Fz = nominal load, 20 m/s:\n\n");
        t.push_str(&grip_chart(
            "All-terrain tyre on asphalt: lateral force against slip ratio while braking, per slip angle",
            "Slip ratio κ (−1 is locked)",
            &rows,
        ));
        out.push(GeneratedFile {
            path: format!("{GENERATED_DIR}/tire-combined-slip.md"),
            contents: t,
        });
    }

    // Per archetype, on asphalt and on mud.
    let mut t = String::from(BANNER);
    t.push_str(src);
    for surf in [
        fate_sim::vehicle::Surface::Asphalt,
        fate_sim::vehicle::Surface::Mud,
    ] {
        let mut rows = Vec::new();
        for p in lib.parts.values() {
            let Some(s) = p.tire() else { continue };
            let Some(g) = s.surfaces.get(&surf) else {
                continue;
            };
            for &k in &kappas {
                rows.push((p.id.clone(), k, long(g, k)));
            }
        }
        let _ = writeln!(t, "Longitudinal grip on {surf:?}, every tyre archetype:\n");
        t.push_str(&grip_chart(
            &format!("Longitudinal force against slip ratio on {surf:?}, per tyre archetype"),
            "Slip ratio κ",
            &rows,
        ));
        t.push('\n');
    }
    out.push(GeneratedFile {
        path: format!("{GENERATED_DIR}/tire-grip-archetypes.md"),
        contents: t,
    });

    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/tire_model.ron -->\n\n| Constant | Value |\n| --- | --- |\n");
    let rows: [(&str, String); 13] = [
        (
            "Contact ray margin below the radius",
            format!("{} m", d.contact_margin_m),
        ),
        (
            "Speed floor in the slip denominators",
            format!("{} m/s", d.slip_min_speed_mps),
        ),
        (
            "Slide speed for the μ half-blend",
            format!("{} m/s", d.slide_ref_mps),
        ),
        (
            "Load sensitivity",
            format!("{} per unit of Fz/Fz₀ − 1", d.load_sensitivity),
        ),
        ("Nominal load Fz₀", format!("{} N", d.nominal_load_n)),
        (
            "Static bristle below",
            format!("{} m/s", d.static_speed_mps),
        ),
        (
            "Bristle stiffness (of m/dt²)",
            format!("{}", d.bristle_stiffness),
        ),
        (
            "Bristle damping (of m/dt)",
            format!("{}", d.bristle_damping),
        ),
        ("Dead-beat fraction", format!("{}", d.deadbeat)),
        (
            "Pneumatic trail at zero slip",
            format!("{} m", d.pneumatic_trail_m),
        ),
        ("Puncture grip", format!("× {}", d.puncture_grip)),
        (
            "Puncture rolling radius",
            format!("× {}", d.puncture_radius),
        ),
        (
            "Foot-brake ABS slip target (FATE-121)",
            format!("κ = {}", d.abs_slip),
        ),
    ];
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    out.push(GeneratedFile {
        path: format!("{GENERATED_DIR}/tire-model-constants.md"),
        contents: t,
    });
    Ok(out)
}

/// Cargo prefabs and rules (FATE-32): `data/cargo/*.ron`.
/// The loose props' chunks (FATE-109), from `data/props/*.ron`.
fn props_docs(root: &Path) -> Result<GeneratedFile, DocsGenError> {
    let dir = root.join("data/props");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|e| err(&dir, e))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ron"))
        .collect();
    names.sort();
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/props/*.ron -->\n\n");
    t.push_str("| Prop | Chunk | Hulls | Mass (kg) | Breaks above (N·s) | Salvage bill | Scavenge table |\n");
    t.push_str("| --- | --- | --- | --- | --- | --- | --- |\n");
    for path in names {
        let text = std::fs::read_to_string(&path).map_err(|e| err(&path, e))?;
        let p = fate_game::props::PropDef::parse(&text, &path.display().to_string())
            .map_err(|e| err(&path, e))?;
        for c in &p.chunks {
            let _ = writeln!(
                t,
                "| `{}` | `{}` | {} | {} | {} | {:?} | {} |",
                p.id,
                c.node,
                c.hulls.len(),
                c.mass,
                c.break_impulse_ns,
                c.kind,
                p.salvage
                    .as_deref()
                    .map_or("—".into(), |s| format!("`{s}`"))
            );
        }
    }
    Ok(GeneratedFile {
        path: format!("{GENERATED_DIR}/props.md"),
        contents: t,
    })
}

fn cargo_docs(root: &Path) -> Result<GeneratedFile, DocsGenError> {
    use fate_sim::cargo::{CargoLibrary, CargoRules, CargoShape};
    let dir = root.join("data/cargo");
    let mut names: Vec<String> = fs::read_dir(&dir)
        .map_err(|source| DocsGenError::Io {
            path: dir.clone(),
            source,
        })?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".ron"))
        .collect();
    names.sort();
    let mut texts = Vec::new();
    for n in &names {
        let rel = format!("data/cargo/{n}");
        let text = fs::read_to_string(root.join(&rel)).map_err(|source| DocsGenError::Io {
            path: root.join(&rel),
            source,
        })?;
        texts.push((rel.clone(), text));
    }
    let mut lib = CargoLibrary::default();
    lib.add(
        texts
            .iter()
            .filter(|(p, _)| !p.ends_with("rules.ron"))
            .map(|(p, t)| (p.as_str(), t.as_str())),
    )
    .map_err(|e| err(&dir, e))?;
    let (rp, rt) = texts
        .iter()
        .find(|(p, _)| p.ends_with("rules.ron"))
        .ok_or_else(|| DocsGenError::Data {
            path: dir.join("rules.ron"),
            message: "missing".into(),
        })?;
    let r = CargoRules::parse(rt, rp).map_err(|e| err(&root.join(rp), e))?;
    let mut t = String::from(BANNER);
    t.push_str(
        "<!-- Source: data/cargo/*.ron -->

",
    );
    t.push_str("| Item | Name | Shape | Mass (kg) | μ | Slides past | Restitution | Breaks |\n");
    t.push_str("| --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for d in lib.items.values() {
        let shape = match d.shape {
            CargoShape::Box((x, y, z)) => {
                format!("box {:.2} × {:.2} × {:.2} m", 2.0 * x, 2.0 * y, 2.0 * z)
            }
            CargoShape::Cylinder { half_h, r, lying } => format!(
                "cylinder ⌀ {:.2} × {:.2} m, {}",
                2.0 * r,
                2.0 * half_h,
                if lying { "lying" } else { "standing" }
            ),
        };
        // FATE-52: a breakable item breaks on a hard hit or a fall out.
        let breaks = d.break_impulse_ns.map_or("—".to_string(), |b| {
            format!("over {b} N·s, or falling out")
        });
        let _ = writeln!(
            t,
            "| `{}` | {} | {} | {} | {} | {:.1}° | {} | {} |",
            d.id,
            d.name,
            shape,
            d.mass_kg,
            d.friction,
            d.friction.atan().to_degrees(),
            d.restitution,
            breaks
        );
    }
    t.push_str("\n| Rule | Value |\n| --- | --- |\n");
    let rows = [
        (
            "Weld when slower than",
            format!(
                "{} m/s and {} rad/s relative to the bed, for {} s",
                r.weld_lin_mps, r.weld_ang_rad_s, r.weld_settle_s
            ),
        ),
        (
            "Release on a contact impulse over",
            format!("{} N·s", r.release_impulse_ns),
        ),
        (
            "Release when the normal load falls under",
            format!("{} g", r.release_min_normal_g),
        ),
        ("Bed acceleration filter", format!("{} s", r.accel_filter_s)),
        (
            "Release every weld on a Δv per tick over",
            format!("{} m/s", r.release_delta_v_mps),
        ),
        (
            "Strap slack, break impulse",
            format!("{} m, {} N·s", r.strap_slack_m, r.strap_break_impulse_ns),
        ),
        (
            "Stow after parked, or farther than",
            format!(
                "{} s below {} m/s, {} m",
                r.stow_parked_s, r.parked_mps, r.stow_far_m
            ),
        ),
        (
            "Fallen out beyond the load volume by",
            format!("{} m", r.fall_out_margin_m),
        ),
    ];
    for (k, v) in rows {
        let _ = writeln!(t, "| {k} | {v} |");
    }
    Ok(GeneratedFile {
        path: format!("{GENERATED_DIR}/cargo.md"),
        contents: t,
    })
}

/// Engine torque and power curves, gear ratio and differential tables (FATE-24).
fn drivetrain_docs(lib: &PartLibrary) -> Vec<GeneratedFile> {
    use fate_sim::drivetrain::DiffKind;
    use fate_sim::vehicle::PartStats;
    let mut out = Vec::new();
    let src =
        "<!-- Source: data/parts/engine_*.ron, trans_*.ron, diff_*.ron, battery_*.ron -->\n\n";
    let mut t = String::from(BANNER);
    t.push_str(src);
    for p in lib.parts.values() {
        let PartStats::Engine(e) = &p.stats else {
            continue;
        };
        let _ = writeln!(
            t,
            "`{}`: idle {} rpm, redline {} rpm, inertia {} kg·m², engine brake {} N·m, rated {:.0} kW, cooling {} s.\n",
            p.id,
            e.idle_rpm,
            e.redline_rpm,
            e.inertia,
            e.engine_brake,
            e.rated_kw(),
            e.cool_s
        );
        t.push_str(
            "```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
        );
        let _ = writeln!(
            t,
            "  \"description\": \"{} torque (N·m) and power (kW) at full throttle\",",
            p.id
        );
        t.push_str("  \"width\": \"container\",\n  \"height\": 240,\n  \"data\": {\"values\": [\n");
        let mut rows = Vec::new();
        let mut rpm = e.idle_rpm;
        while rpm <= e.redline_rpm + 1.0 {
            let tq = e.curve(rpm);
            let kw = tq * rpm / (60.0 / core::f32::consts::TAU) / 1000.0;
            rows.push(format!(
                "    {{\"rpm\": {rpm:.0}, \"quantity\": \"Torque (N·m)\", \"value\": {tq:.1}}}"
            ));
            rows.push(format!(
                "    {{\"rpm\": {rpm:.0}, \"quantity\": \"Power (kW)\", \"value\": {kw:.1}}}"
            ));
            rpm += 250.0;
        }
        t.push_str(&rows.join(",\n"));
        t.push_str(
            "\n  ]},\n  \"mark\": {\"type\": \"line\", \"tooltip\": true},\n  \"encoding\": {\n",
        );
        t.push_str("    \"x\": {\"field\": \"rpm\", \"type\": \"quantitative\", \"title\": \"Engine speed (rpm)\"},\n");
        t.push_str(
            "    \"y\": {\"field\": \"value\", \"type\": \"quantitative\", \"title\": null},\n",
        );
        t.push_str("    \"color\": {\"field\": \"quantity\", \"type\": \"nominal\", \"title\": null}\n  }\n}\n```\n\n");
    }
    out.push(GeneratedFile {
        path: format!("{GENERATED_DIR}/drivetrain-engines.md"),
        contents: t,
    });

    let mut t = String::from(BANNER);
    t.push_str(src);
    let engine = lib.parts.values().find_map(|p| match &p.stats {
        PartStats::Engine(e) => Some(e.clone()),
        _ => None,
    });
    let radius = lib
        .part("tire.all_terrain")
        .and_then(|p| p.tire())
        .map_or(0.375, |s| s.radius_m);
    for p in lib.parts.values() {
        let PartStats::Gearbox(g) = &p.stats else {
            continue;
        };
        let _ = writeln!(
            t,
            "`{}`: final drive {}, efficiency {}, shift {} s, clutch {} N·m (engages in {} s, launch {} rpm), low range ×{}, auto upshift at {} to {} of the redline.\n",
            p.id,
            g.final_drive,
            g.efficiency,
            g.shift_time_s,
            g.clutch_max_nm,
            g.clutch_engage_s,
            g.launch_rpm,
            g.low_range,
            g.upshift_light,
            g.upshift_full
        );
        t.push_str("| Gear | Ratio | Overall | Road speed at redline (km/h) | Wheel torque at peak (N·m, all four) |\n| --- | --- | --- | --- | --- |\n");
        let peak = engine.as_ref().map_or(0.0, |e| {
            e.torque_curve.iter().map(|x| x.1).fold(0.0, f32::max)
        });
        let red = engine.as_ref().map_or(0.0, |e| e.redline_rpm);
        let mut gears: Vec<(String, f32)> = g
            .ratios
            .iter()
            .enumerate()
            .map(|(i, r)| (format!("{}", i + 1), *r))
            .collect();
        gears.push(("R".into(), g.reverse));
        for (name, r) in gears {
            let overall = r * g.final_drive;
            let v = red / (60.0 / core::f32::consts::TAU) / overall * radius * 3.6;
            let _ = writeln!(
                t,
                "| {name} | {r} | {overall:.2} | {v:.0} | {:.0} |",
                peak * overall * g.efficiency
            );
        }
        t.push('\n');
    }
    out.push(GeneratedFile {
        path: format!("{GENERATED_DIR}/drivetrain-gearboxes.md"),
        contents: t,
    });

    let mut t = String::from(BANNER);
    t.push_str(src);
    t.push_str("| Part | Kind | Behaviour |\n| --- | --- | --- |\n");
    for p in lib.parts.values() {
        match &p.stats {
            PartStats::Diff(d) => {
                let what = match d.kind {
                    DiffKind::Open => "Open: 50/50 split".to_string(),
                    DiffKind::LimitedSlip {
                        preload_nm,
                        lock_ratio,
                    } => format!(
                        "Limited slip: up to {preload_nm} + {lock_ratio}·\\|T_in\\| N·m toward the slower side"
                    ),
                    DiffKind::Locking => "Locking: both sides turn together".to_string(),
                };
                let _ = writeln!(t, "| `{}` | Differential | {what} |", p.id);
            }
            PartStats::Battery(b) => {
                let _ = writeln!(
                    t,
                    "| `{}` | Power cell | {} kWh; empty, power capped at {:.0}% of rated |",
                    p.id,
                    b.capacity_kwh,
                    b.limp_power_frac * 100.0
                );
            }
            _ => {}
        }
    }
    out.push(GeneratedFile {
        path: format!("{GENERATED_DIR}/drivetrain-diffs-cells.md"),
        contents: t,
    });
    out
}

/// The tyres' vertical springs (FATE-113): a table and a stiffness chart.
fn tire_springs(root: &Path, lib: &PartLibrary) -> Result<Vec<GeneratedFile>, DocsGenError> {
    use fate_sim::tire::TireModelDef;
    let rel = root.join("data/tire_model.ron");
    let text = std::fs::read_to_string(&rel).map_err(|e| err(&rel, e))?;
    let model = TireModelDef::parse(&text, "data/tire_model.ron").map_err(|e| err(&rel, e))?;
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/parts/*.ron (tyre stats), data/tire_model.ron -->\n\n");
    t.push_str("| Tyre | Nominal load (N) | Stiffness (N/m) | Damping (N·s/m) | Preload (mm) | Travel to the rim (mm) | Backstop radius (m) |\n");
    t.push_str("| --- | --- | --- | --- | --- | --- | --- |\n");
    let mut points = Vec::new();
    for p in lib.parts.values() {
        let Some(s) = p.tire() else { continue };
        let Some(v) = s.vertical else { continue };
        let load = s.nominal_load_n.unwrap_or(model.nominal_load_n);
        let _ = writeln!(
            t,
            "| `{}` | {:.0} | {:.0} | {:.0} | {:.1} | {:.0} | {:.3} |",
            p.id,
            load,
            v.stiffness_n_m,
            v.damping_ns_m,
            load / v.stiffness_n_m * 1e3,
            v.travel_m * 1e3,
            s.radius_m - v.travel_m
        );
        points.push(format!(
            "{{\"tyre\": \"{}\", \"load_kn\": {:.2}, \"k_kn_m\": {:.1}}}",
            p.id.trim_start_matches("tire."),
            load / 1e3,
            v.stiffness_n_m / 1e3
        ));
    }
    let mut c = String::from(BANNER);
    c.push_str("<!-- Source: data/parts/*.ron (tyre stats), data/tire_model.ron -->\n\n");
    c.push_str(
        "```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    c.push_str("  \"description\": \"Tyre spring stiffness against nominal load: the fleet's tyres sit on the 18 mm sag line; the art pickup's tyres are stiffer (tunable)\",\n");
    c.push_str("  \"width\": \"container\",\n  \"height\": 280,\n");
    let _ = writeln!(c, "  \"data\": {{\"values\": [{}]}},", points.join(", "));
    c.push_str("  \"mark\": {\"type\": \"point\", \"filled\": true, \"tooltip\": true},\n");
    c.push_str("  \"encoding\": {\"x\": {\"field\": \"load_kn\", \"type\": \"quantitative\", \"title\": \"Nominal load (kN)\"},\n");
    c.push_str("               \"y\": {\"field\": \"k_kn_m\", \"type\": \"quantitative\", \"title\": \"Stiffness (kN/m)\"},\n");
    c.push_str("               \"tooltip\": [{\"field\": \"tyre\"}, {\"field\": \"load_kn\"}, {\"field\": \"k_kn_m\"}]}\n}\n```\n");
    Ok(vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/parts-tire-springs.md"),
            contents: t,
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/parts-tire-springs-chart.md"),
            contents: c,
        },
    ])
}

/// Renders the part, tyre and vehicle tables.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let lib = PartLibrary::load_dir(root).map_err(|e| err(&root.join("data/parts"), e))?;
    let mut files = Vec::new();
    files.extend(drivetrain_docs(&lib));
    files.push(cargo_docs(root)?);
    files.push(props_docs(root)?);
    files.extend(tire_charts(root, &lib)?);

    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/parts/*.ron -->\n\n");
    t.push_str(
        "| Part | Kind | Geometry | Mass (kg) | Inertia × | Health | Anchors | Perk slots |\n",
    );
    t.push_str("| --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for p in lib.parts.values() {
        let hulls = if p.hulls.is_empty() {
            String::new()
        } else {
            format!(", {} hulls", p.hulls.len())
        };
        let _ = writeln!(
            t,
            "| `{}` | {:?} | {}{} | {} | {} | {} | {} | {} |",
            p.id,
            p.kind,
            mesh_label(&p.mesh),
            hulls,
            p.mass,
            p.inertia_scale,
            p.health,
            p.anchors.len(),
            p.perk_slots
        );
    }
    files.push(GeneratedFile {
        path: format!("{GENERATED_DIR}/parts-all.md"),
        contents: t,
    });

    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/parts/tire_*.ron -->\n\n");
    t.push_str("| Tyre | Mass (kg) | Radius (m) | Width (m) | Asphalt grip | Off-road traction | Durability | μ asphalt | μ dirt | μ mud | μ sand | μ rock |\n");
    t.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for p in lib.parts.values() {
        let Some(s) = p.tire() else { continue };
        let mu = |k: Surface| {
            s.surfaces
                .get(&k)
                .map_or_else(|| "—".to_string(), |g| format!("{:.2}", g.mu_peak))
        };
        let _ = writeln!(
            t,
            "| `{}` | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            p.id,
            p.mass,
            s.radius_m,
            s.width_m,
            s.asphalt_grip,
            s.offroad_traction,
            s.durability,
            mu(Surface::Asphalt),
            mu(Surface::Dirt),
            mu(Surface::Mud),
            mu(Surface::Sand),
            mu(Surface::Rock)
        );
    }
    files.push(GeneratedFile {
        path: format!("{GENERATED_DIR}/parts-tires.md"),
        contents: t,
    });
    files.extend(tire_springs(root, &lib)?);

    let vdir = root.join("data/vehicles");
    let mut names: Vec<_> = std::fs::read_dir(&vdir)
        .map_err(|e| err(&vdir, e))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ron"))
        .collect();
    names.sort();
    let mut fleet = Vec::new();
    for path in names {
        let text = std::fs::read_to_string(&path).map_err(|e| err(&path, e))?;
        let v = VehicleDef::parse(&text, &path.display().to_string()).map_err(|e| err(&path, e))?;
        let joints = mount_joints(&v, &lib).map_err(|e| err(&path, e))?;
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut t = String::from(BANNER);
        let _ = writeln!(t, "<!-- Source: data/vehicles/{stem}.ron -->\n");
        let mass: f32 = lib.part(&v.frame).map_or(0.0, |p| p.mass)
            + v.mounts
                .iter()
                .filter_map(|m| lib.part(&m.part))
                .map(|p| p.mass)
                .sum::<f32>();
        let _ = writeln!(
            t,
            "`{}`: frame `{}`, {} bodies, {} joints ({} mounts + {} links), {:.0} kg.\n",
            v.id,
            v.frame,
            v.mounts.len() + 1,
            v.mounts.len() + v.links.len(),
            v.mounts.len(),
            v.links.len(),
            mass
        );
        t.push_str("| # | Anchor | On part | Part mounted | Joint | Break (N·s) |\n");
        t.push_str("| --- | --- | --- | --- | --- | --- |\n");
        for (i, (m, (owner, j))) in v.mounts.iter().zip(&joints).enumerate() {
            let node = m
                .node
                .as_ref()
                .map(|n| format!(" (node `{n}`)"))
                .unwrap_or_default();
            let _ = writeln!(
                t,
                "| {} | `{}` | `{}` | `{}`{} | {} | {} |",
                i + 1,
                m.anchor,
                owner,
                m.part,
                node,
                joint_label(j),
                brk(j)
            );
        }
        for (i, l) in v.links.iter().enumerate() {
            let _ = writeln!(
                t,
                "| L{} | `{}` ↔ `{}` | | link | {} | {} |",
                i + 1,
                l.a,
                l.b,
                joint_label(&l.joint),
                brk(&l.joint)
            );
        }
        // Tuning (FATE-23).
        if v.controller.is_some() || !v.anti_roll.is_empty() || v.impact_break.is_some() {
            t.push_str("\n| Tuning | Value |\n| --- | --- |\n");
            if let Some(c) = &v.controller {
                let st = &c.steering;
                let b = &c.brakes;
                let _ = writeln!(
                    t,
                    "| Steering lock, stopped / at {:.0} km/h | {} / {} rad |",
                    st.min_at_mps * 3.6,
                    st.max_rad,
                    st.min_rad
                );
                let _ = writeln!(t, "| Steering rate | {} rad/s |", st.rate_rad_s);
                let _ = writeln!(
                    t,
                    "| Steering hold: P, I, torque | {} 1/s, {} 1/s², {} N·m |",
                    st.gain, st.integral_gain, st.max_torque_nm
                );
                let _ = writeln!(
                    t,
                    "| Caster trail, centred hold torque | {} m, {} N·m |",
                    st.caster_trail_m, st.centred_torque_nm
                );
                let _ = writeln!(
                    t,
                    "| Ackermann, bump steer, steering damper | {}%, {} rad/m, {} N·m·s/rad |",
                    st.ackermann_pct, st.bump_steer_rad_per_m, st.damper_nms_rad
                );
                let _ = writeln!(
                    t,
                    "| Brake / handbrake torque per wheel | {} / {} N·m |",
                    b.brake_torque_nm, b.handbrake_torque_nm
                );
                if st.trim_rad != 0.0 {
                    let _ = writeln!(
                        t,
                        "| Steering trim (FATE-109) | {} rad ({:.4}°) |",
                        st.trim_rad,
                        st.trim_rad.to_degrees()
                    );
                }
            }
            if let Some(al) = &v.alignment {
                let _ = writeln!(
                    t,
                    "| Toe-in, camber: front / rear | {}°, {}° / {}°, {}° |",
                    al.front.toe_deg, al.front.camber_deg, al.rear.toe_deg, al.rear.camber_deg
                );
                let _ = writeln!(
                    t,
                    "| Caster, kingpin inclination | {}°, {}° |",
                    al.caster_deg, al.kpi_deg
                );
            }
            if let Some(su) = &v.suspension {
                for (axle, c) in [("front", &su.front), ("rear", &su.rear)] {
                    let _ = writeln!(
                        t,
                        "| Damper {axle}: bump low / high, rebound low / high, knee | {} / {}, {} / {} N·s/m, {} m/s |",
                        c.bump_low_ns_m,
                        c.bump_high_ns_m,
                        c.rebound_low_ns_m,
                        c.rebound_high_ns_m,
                        c.knee_mps
                    );
                    let _ = writeln!(
                        t,
                        "| Spring and stops {axle}: progressive, bump stop at / rate, droop stop at / rate | {} 1/m, {} m / {} N/m², {} m / {} N/m² |",
                        c.progressive_per_m,
                        c.bump_stop_at_m,
                        c.bump_stop_n_m2,
                        c.droop_at_m,
                        c.droop_stop_n_m2
                    );
                }
            }
            for b in &v.anti_roll {
                let _ = writeln!(
                    t,
                    "| Anti-roll bar `{}` ↔ `{}` | {} N·m/rad |",
                    b.left, b.right, b.stiffness_nm_rad
                );
            }
            if let Some(dt) = &v.drivetrain {
                let _ = writeln!(
                    t,
                    "| Differentials: front, rear, centre | `{}`, `{}`, `{}` |",
                    dt.front_diff, dt.rear_diff, dt.centre_diff
                );
                let _ = writeln!(
                    t,
                    "| Driven axles, drive reaction (FATE-109) | {}, {:?} |",
                    driven_label(&dt.driven),
                    dt.reaction
                );
            }
            if !v.weapon_mounts.is_empty() {
                let list: Vec<String> = v
                    .weapon_mounts
                    .iter()
                    .map(|m| format!("{} (`{}`, {:?})", m.label, m.anchor, m.size))
                    .collect();
                let _ = writeln!(t, "| Weapon mounts (FATE-109) | {} |", list.join(", "));
            }
            if let Some((x, y, z)) = v.frame_com {
                let _ = writeln!(
                    t,
                    "| Frame centre of mass, vehicle space (FATE-109) | ({x}, {y}, {z}) m |"
                );
            }
            if let Some(tg) = &v.targets {
                let _ = writeln!(
                    t,
                    "| Class targets: 0-{} km/h, top speed (FATE-109) | {}–{} s, {}–{} km/h |",
                    tg.accel_to_kmh, tg.accel_s.0, tg.accel_s.1, tg.top_kmh.0, tg.top_kmh.1
                );
            }
            if let Some(a) = &v.aero {
                let _ = writeln!(
                    t,
                    "| Drag: C_d·A, rolling, air density | {} m², {}, {} kg/m³ |",
                    a.cd_a_m2, a.rolling, a.air_density
                );
            }
            if let Some(b) = &v.impact_boost {
                let _ = writeln!(
                    t,
                    "| Impact solver boost: trigger impulse, Δv, look-ahead | {} N·s, {} m/s, {} s above {} m/s |",
                    b.contact_impulse_ns, b.delta_v_mps, b.lookahead_s, b.min_speed_mps
                );
                let _ = writeln!(
                    t,
                    "| Impact solver boost: extra iterations × ticks | {} × {} |",
                    b.iterations, b.ticks
                );
            }
            if let Some(c) = &v.cargo {
                let walls: Vec<&str> = c.walls.iter().map(|w| w.name.as_str()).collect();
                let _ = writeln!(
                    t,
                    "| Cargo area (FATE-32): part, load surfaces, tie-downs | `{}`, {}, {} |",
                    c.part,
                    if walls.is_empty() {
                        "none".to_string()
                    } else {
                        walls.join(", ")
                    },
                    c.ties.len()
                );
            }
            if let Some(i) = &v.impact_break {
                let _ = writeln!(
                    t,
                    "| Impact breakage: contact impulse, radius | {} N·s, {} m |",
                    i.min_impulse_ns, i.radius_m
                );
            }
        }

        // Mass by part kind, as a bar chart.
        let mut by_kind: std::collections::BTreeMap<String, f32> = Default::default();
        for id in std::iter::once(&v.frame).chain(v.mounts.iter().map(|m| &m.part)) {
            if let Some(p) = lib.part(id) {
                *by_kind.entry(format!("{:?}", p.kind)).or_default() += p.mass;
            }
        }
        t.push_str("\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n");
        let _ = writeln!(t, "  \"description\": \"Mass of {} by part kind\",", v.id);
        t.push_str("  \"width\": \"container\",\n  \"height\": 200,\n  \"data\": {\"values\": [\n");
        let n = by_kind.len();
        for (i, (k, m)) in by_kind.iter().enumerate() {
            let sep = if i + 1 < n { "," } else { "" };
            let _ = writeln!(t, "    {{\"kind\": \"{k}\", \"kg\": {m}}}{sep}");
        }
        t.push_str(
            "  ]},\n  \"mark\": {\"type\": \"bar\", \"tooltip\": true},\n  \"encoding\": {\n",
        );
        t.push_str("    \"y\": {\"field\": \"kind\", \"type\": \"nominal\", \"sort\": \"-x\", \"title\": null},\n");
        t.push_str("    \"x\": {\"field\": \"kg\", \"type\": \"quantitative\", \"title\": \"Mass (kg)\"}\n  }\n}\n```\n");
        files.push(GeneratedFile {
            path: format!("{GENERATED_DIR}/vehicle-{stem}.md"),
            contents: t,
        });
        fleet.push(fleet_row(&stem, &v, &lib, mass));
    }
    files.push(fleet_table(&fleet));
    Ok(files)
}

/// `f, r` for a driven-axle list; empty means every axle.
fn driven_label(driven: &[String]) -> String {
    if driven.is_empty() {
        "all".into()
    } else {
        driven.join(", ")
    }
}

/// One row of the fleet table (FATE-109).
struct FleetRow {
    stem: String,
    class: String,
    mass: f32,
    kw: f32,
    axles: usize,
    wheels: usize,
    driven: String,
    reaction: String,
    targets: Option<fate_sim::vehicle::TargetsDef>,
    trim_rad: f32,
    mounts: String,
}

fn fleet_row(stem: &str, v: &VehicleDef, lib: &PartLibrary, mass: f32) -> FleetRow {
    use fate_sim::vehicle::PartStats;
    let kw = v
        .mounts
        .iter()
        .filter_map(|m| lib.part(&m.part))
        .find_map(|p| match &p.stats {
            PartStats::Engine(e) => Some(e.rated_kw()),
            _ => None,
        })
        .unwrap_or(0.0);
    let wheel_anchors: Vec<&str> = v
        .mounts
        .iter()
        .filter_map(|m| m.anchor.strip_prefix("ANCHOR_wheel_"))
        .collect();
    let mut axles: Vec<char> = wheel_anchors
        .iter()
        .filter_map(|a| a.chars().next())
        .collect();
    axles.sort_unstable();
    axles.dedup();
    FleetRow {
        stem: stem.to_owned(),
        class: format!("{:?}", v.class),
        mass,
        kw,
        axles: axles.len(),
        wheels: wheel_anchors.len(),
        driven: v
            .drivetrain
            .as_ref()
            .map_or("—".into(), |d| driven_label(&d.driven)),
        reaction: v
            .drivetrain
            .as_ref()
            .map_or("—".into(), |d| format!("{:?}", d.reaction)),
        targets: v.targets.clone(),
        trim_rad: v.controller.as_ref().map_or(0.0, |c| c.steering.trim_rad),
        mounts: if v.weapon_mounts.is_empty() {
            "—".into()
        } else {
            v.weapon_mounts
                .iter()
                .map(|m| m.label.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        },
    }
}

/// Every vehicle file side by side, with a power-to-weight chart (FATE-109).
fn fleet_table(rows: &[FleetRow]) -> GeneratedFile {
    let mut t = String::from(BANNER);
    t.push_str("<!-- Source: data/vehicles/*.ron, data/parts/*.ron -->\n\n");
    t.push_str("| Vehicle | Class | Mass (kg) | Engine (kW) | kW/t | Axles (wheels) | Driven | Drive reaction | Accel target | Top speed target | Trim (°) | Weapon mounts |\n");
    t.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for r in rows {
        let (accel, top) = r.targets.as_ref().map_or(("—".into(), "—".into()), |tg| {
            (
                format!(
                    "0-{} km/h in {}–{} s",
                    tg.accel_to_kmh, tg.accel_s.0, tg.accel_s.1
                ),
                format!("{}–{} km/h", tg.top_kmh.0, tg.top_kmh.1),
            )
        });
        // The fleet vehicles have sections on the page; the pickups do not.
        let name = if r.targets.is_some() {
            format!("[`{0}`](#{0})", r.stem)
        } else {
            format!("`{}`", r.stem)
        };
        let _ = writeln!(
            t,
            "| {name} | {} | {:.0} | {:.0} | {:.0} | {} ({}) | {} | {} | {accel} | {top} | {:.4} | {} |",
            r.class,
            r.mass,
            r.kw,
            r.kw / (r.mass / 1000.0),
            r.axles,
            r.wheels,
            r.driven,
            r.reaction,
            r.trim_rad.to_degrees(),
            r.mounts,
        );
    }
    t.push_str(
        "\n```vegalite\n{\n  \"$schema\": \"https://vega.github.io/schema/vega-lite/v5.json\",\n",
    );
    t.push_str(
        "  \"description\": \"Power to weight (kW per tonne) and mass of every vehicle\",\n",
    );
    t.push_str("  \"width\": \"container\",\n  \"height\": 280,\n  \"data\": {\"values\": [\n");
    let n = rows.len();
    for (i, r) in rows.iter().enumerate() {
        let sep = if i + 1 < n { "," } else { "" };
        let _ = writeln!(
            t,
            "    {{\"vehicle\": \"{}\", \"class\": \"{}\", \"kw_per_t\": {:.1}, \"tonnes\": {:.2}}}{sep}",
            r.stem,
            r.class,
            r.kw / (r.mass / 1000.0),
            r.mass / 1000.0
        );
    }
    t.push_str("  ]},\n  \"mark\": {\"type\": \"bar\", \"tooltip\": true},\n  \"encoding\": {\n");
    t.push_str("    \"y\": {\"field\": \"vehicle\", \"type\": \"nominal\", \"sort\": \"-x\", \"title\": null},\n");
    t.push_str("    \"x\": {\"field\": \"kw_per_t\", \"type\": \"quantitative\", \"title\": \"Power to weight (kW/t)\"},\n");
    t.push_str("    \"color\": {\"field\": \"class\", \"type\": \"nominal\", \"title\": \"Class\"}\n  }\n}\n```\n");
    GeneratedFile {
        path: format!("{GENERATED_DIR}/vehicle-fleet.md"),
        contents: t,
    }
}
