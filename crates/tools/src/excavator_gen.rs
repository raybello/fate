//! Reference for the excavator (FATE-52), from `data/excavator.ron`: its
//! rig (each part's pivot, axis and limits), its tuning, and a chart of the
//! teeth's path through a dig stroke at a few boom angles.

use std::fmt::Write as _;
use std::path::Path;

use fate_core::{Quat, Vec3};
use fate_game::excavator::ExcavatorRules;
use fate_sim::Isometry;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// Boom angles the chart draws, degrees.
pub const CHART_BOOM_DEG: [f32; 3] = [20.0, 8.0, 0.0];

fn rig(r: &ExcavatorRules) -> String {
    let mut s = String::from(BANNER);
    s.push_str("<!-- Source: data/excavator.ron -->\n\n");
    s.push_str("| Part | Node | Parent | Pivot (in the parent's frame, m) | Axis | Limits |\n| --- | --- | --- | --- | --- | --- |\n");
    let f = |(x, y, z): (f32, f32, f32)| format!("({x}, {y}, {z})");
    let _ = writeln!(
        s,
        "| Undercarriage | `excavator` | — | on the ground at its centre | — | drives at {} m/s, turns at {} rad/s on the spot |",
        r.drive_mps, r.turn_rad_s
    );
    let _ = writeln!(
        s,
        "| House | `house` | `excavator` | {} | +Y (slew) | unlimited, {} rad/s |",
        f((0.0, r.ring_height_m, 0.0)),
        r.slew_rad_s
    );
    let _ = writeln!(
        s,
        "| Boom | `boom` | `house` | {} | +X (luff) | {}° to {}°, {} rad/s; rests at {}° |",
        f(r.boom_foot),
        r.boom_deg.0,
        r.boom_deg.1,
        r.boom_rad_s,
        r.rest_boom_deg
    );
    let _ = writeln!(
        s,
        "| Stick | `stick` | `boom` | {} | +X | {}° to {}° over a stroke |",
        f((0.0, 0.0, -r.boom_m)),
        r.stick_deg.0,
        r.stick_deg.1
    );
    let _ = writeln!(
        s,
        "| Bucket | `bucket` | `stick` | {} | +X | {}° to {}° over a stroke; teeth {} m out |",
        f((0.0, 0.0, -r.stick_m)),
        r.bucket_deg.0,
        r.bucket_deg.1,
        r.bucket_m
    );
    s
}

fn tuning(r: &ExcavatorRules) -> String {
    let mut s = String::from(BANNER);
    s.push_str("<!-- Source: data/excavator.ron -->\n\n| Setting | Value |\n| --- | --- |\n");
    for (k, v) in [
        ("Stroke time (Interact held)", format!("{} s", r.stroke_s)),
        ("Return time", format!("{} s", r.return_s)),
        ("Dig sphere radius", format!("{} m", r.dig_radius_m)),
        (
            "Dig interval",
            format!(
                "every {} ticks while the stroke advances in the ground",
                r.dig_every_ticks
            ),
        ),
        (
            "Track gauge and length",
            format!("{} m, {} m", r.track_gauge_m, r.track_length_m),
        ),
    ] {
        let _ = writeln!(s, "| {k} | {v} |");
    }
    s
}

/// The treads' look (FATE-135).
fn treads(r: &ExcavatorRules) -> String {
    let t = &r.treads;
    let mut s = String::from(BANNER);
    s.push_str("<!-- Source: data/excavator.ron `treads` -->\n\n| Setting | Value |\n| --- | --- |\n");
    for (k, v) in [
        ("Tread nodes (left, right)", t.nodes.join(", ")),
        (
            "Wheel nodes turning with each tread",
            t.wheels
                .iter()
                .zip(&t.nodes)
                .map(|(w, n)| format!("{n}: {}", w.join(", ")))
                .collect::<Vec<_>>()
                .join("; "),
        ),
        ("Groove pitch (rounded to fit the loop)", format!("{} m", t.pitch_m)),
        ("Groove darkening", format!("{}", t.groove)),
        ("Texture flattened to plain links", format!("{}", t.flatten)),
        ("Link grey (linear)", format!("{}", t.plate)),
        (
            "Loop axis",
            t.axis.map_or("the mesh's longer axis".into(), |a| {
                if a == 0 { "x".into() } else { "z".into() }
            }),
        ),
    ] {
        let _ = writeln!(s, "| {k} | {v} |");
    }
    s
}

/// The teeth (forward, up) relative to the ground under the centre, every
/// tenth of a stroke at `boom_deg`.
pub fn teeth_path(r: &ExcavatorRules, boom_deg: f32) -> Vec<(f32, f32)> {
    let base = Isometry {
        pos: Vec3::ZERO,
        rot: Quat::IDENTITY,
    };
    (0..=10)
        .map(|k| {
            let p = r.poses(base, 0.0, boom_deg.to_radians(), k as f32 / 10.0);
            let t = r.teeth(&p[4]);
            (-t.z, t.y)
        })
        .collect()
}

/// An inline SVG of the teeth's path through a stroke at each of
/// [`CHART_BOOM_DEG`], against the ground and the channel's required depth.
fn chart(r: &ExcavatorRules) -> String {
    const W: f32 = 560.0;
    const H: f32 = 320.0;
    // Forward 2..10 m, up -2.5..2.5 m.
    let x = |f: f32| 50.0 + (f - 2.0) / 8.0 * (W - 80.0);
    let y = |u: f32| 30.0 + (2.5 - u) / 5.0 * (H - 70.0);
    let colours = ["#2a78d6", "#eb6834", "#1baf7a"];
    let mut s = String::from(BANNER);
    s.push_str("<!-- Source: data/excavator.ron -->\n\n");
    let _ = writeln!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {W} {H}\" width=\"{W}\" role=\"img\" \
         aria-label=\"The teeth's path through a dig stroke at three boom angles\" font-family=\"sans-serif\" font-size=\"12\">\n\
         <rect width=\"{W}\" height=\"{H}\" fill=\"#fcfcfb\"/>"
    );
    for k in 2..=10 {
        let px = x(k as f32);
        let _ = writeln!(
            s,
            "<line x1=\"{px}\" y1=\"30\" x2=\"{px}\" y2=\"{}\" stroke=\"#e6e5e1\"/><text x=\"{px}\" y=\"{}\" fill=\"#52514e\" text-anchor=\"middle\">{k}</text>",
            H - 40.0,
            H - 26.0
        );
    }
    for k in [-2, -1, 0, 1, 2] {
        let py = y(k as f32);
        let _ = writeln!(
            s,
            "<line x1=\"50\" y1=\"{py}\" x2=\"{}\" y2=\"{py}\" stroke=\"#e6e5e1\"/><text x=\"44\" y=\"{}\" fill=\"#52514e\" text-anchor=\"end\">{k}</text>",
            W - 30.0,
            py + 4.0
        );
    }
    // The ground, and the depth the teeth must reach for a 1 m channel.
    let _ = writeln!(
        s,
        "<line x1=\"50\" y1=\"{0}\" x2=\"{1}\" y2=\"{0}\" stroke=\"#8c8b86\" stroke-width=\"2\"/><text x=\"{2}\" y=\"{3}\" fill=\"#52514e\" text-anchor=\"end\">ground</text>",
        y(0.0),
        W - 30.0,
        W - 34.0,
        y(0.0) - 5.0
    );
    let need = -(1.0 - r.dig_radius_m);
    let _ = writeln!(
        s,
        "<line x1=\"50\" y1=\"{0}\" x2=\"{1}\" y2=\"{0}\" stroke=\"#8c8b86\" stroke-dasharray=\"4 3\"/><text x=\"{2}\" y=\"{3}\" fill=\"#52514e\">1 m deep (teeth, r {4} m)</text>",
        y(need),
        W - 30.0,
        56.0,
        y(need) + 15.0,
        r.dig_radius_m
    );
    for (i, b) in CHART_BOOM_DEG.iter().enumerate() {
        let pts = teeth_path(r, *b);
        let d: Vec<String> = pts
            .iter()
            .map(|(f, u)| format!("{:.1},{:.1}", x(*f), y(*u)))
            .collect();
        let _ = writeln!(
            s,
            "<polyline points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"2\"/>",
            d.join(" "),
            colours[i]
        );
        let (f0, u0) = pts[0];
        let _ = writeln!(
            s,
            "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\" fill=\"{}\"/>",
            x(f0),
            y(u0),
            colours[i]
        );
        let _ = writeln!(
            s,
            "<rect x=\"{}\" y=\"{}\" width=\"12\" height=\"3\" fill=\"{}\"/><text x=\"{}\" y=\"{}\" fill=\"#52514e\">boom {b}°</text>",
            60.0,
            40.0 + 16.0 * i as f32,
            colours[i],
            78.0,
            45.0 + 16.0 * i as f32
        );
    }
    let _ = writeln!(
        s,
        "<text x=\"{}\" y=\"{}\" fill=\"#52514e\" text-anchor=\"middle\">ahead of the excavator's centre, m (a dot marks the stroke's start)</text>\n</svg>",
        W / 2.0,
        H - 8.0
    );
    s
}

/// The excavator reference files.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/excavator.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let r = ExcavatorRules::parse(&text).map_err(|message| DocsGenError::Data {
        path: rel.clone(),
        message,
    })?;
    Ok(vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/excavator-rig.md"),
            contents: rig(&r),
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/excavator-tuning.md"),
            contents: tuning(&r),
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/excavator-treads.md"),
            contents: treads(&r),
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/excavator-stroke.md"),
            contents: chart(&r),
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_the_dig_angle_the_teeth_reach_the_depth_for_a_1_m_channel() {
        let r = ExcavatorRules::builtin();
        let low = teeth_path(r, 8.0)
            .iter()
            .map(|p| p.1)
            .fold(f32::MAX, f32::min);
        assert!(low < -(1.0 - r.dig_radius_m), "{low}");
    }
}
