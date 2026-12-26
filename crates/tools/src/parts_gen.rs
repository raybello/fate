//! Part and vehicle reference tables for `fate-tools docs-gen` (FATE-22),
//! rendered from `data/parts/*.ron` and `data/vehicles/*.ron`.

use std::fmt::Write as _;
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

/// Renders the part, tyre and vehicle tables.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let lib = PartLibrary::load_dir(root).map_err(|e| err(&root.join("data/parts"), e))?;
    let mut files = Vec::new();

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

    let vdir = root.join("data/vehicles");
    let mut names: Vec<_> = std::fs::read_dir(&vdir)
        .map_err(|e| err(&vdir, e))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ron"))
        .collect();
    names.sort();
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
                let d = &c.drive;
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
                    "| Self-centring: yaw damping, heading hold | {} s, {} rad/rad |",
                    st.yaw_damping_s, st.heading_hold
                );
                let _ = writeln!(
                    t,
                    "| Temporary drive: torque per wheel, top speed | {} N·m, {} m/s |",
                    d.drive_torque_nm, d.max_speed_mps
                );
                let _ = writeln!(
                    t,
                    "| Traction control slip, locked-diff coupling | {} m/s, {} N·m per rad/s |",
                    d.max_slip_mps, d.lock_nm_per_rad_s
                );
                let _ = writeln!(
                    t,
                    "| Brake / handbrake torque per wheel | {} / {} N·m |",
                    d.brake_torque_nm, d.handbrake_torque_nm
                );
                let _ = writeln!(t, "| Throttle rise | {} per s |", d.throttle_rate);
            }
            for b in &v.anti_roll {
                let _ = writeln!(
                    t,
                    "| Anti-roll bar `{}` ↔ `{}` | {} N·m/rad |",
                    b.left, b.right, b.stiffness_nm_rad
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
    }
    Ok(files)
}
