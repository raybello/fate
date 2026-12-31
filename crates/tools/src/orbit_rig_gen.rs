//! The orbit view's aim rig (FATE-158 orbit pitch) from
//! `data/orbit_camera.ron`: its keys, its hosts, its see-through fade and a
//! chart of its curves through the pitch range.

use std::fmt::Write as _;
use std::path::Path;

use fate_core::orbit_rig::OrbitRig;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

/// The reference page for `rig`.
pub fn render(rig: &OrbitRig) -> String {
    let mut s = String::from(BANNER);
    s.push_str("<!-- Source: data/orbit_camera.ron -->\n\n");
    let _ = writeln!(
        s,
        "Look pitch {}° to {}° (start {}°), shoulder {} m, ground clearance {} m, vehicle clearance {} m, zoom ×{} to ×{} about {} m.\n",
        rig.min_pitch_deg,
        rig.max_pitch_deg,
        rig.start_pitch_deg,
        rig.shoulder_m,
        rig.ground_clear_m,
        rig.body_clear_m,
        rig.zoom_min,
        rig.zoom_max,
        rig.zoom_ref_m
    );
    s.push_str("| Look pitch (°) | Boom (m) | Pivot above the top (m) | Pivot slide (share of the reach) | Low pose | Frame below centre (°) | Eye under the top (m) |\n| --- | --- | --- | --- | --- | --- | --- |\n");
    for k in &rig.keys {
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} | {} | {} |",
            k.pitch_deg,
            k.boom_m,
            k.pivot_up_m,
            k.pivot_ahead,
            k.low,
            k.frame_deg,
            k.eye_drop_m
        );
    }
    // The curves every 10°, as the rig samples them.
    let step = 10.0;
    let n = ((rig.max_pitch_deg - rig.min_pitch_deg) / step).round() as usize;
    let at: Vec<f32> = (0..=n)
        .map(|i| rig.min_pitch_deg + (rig.max_pitch_deg - rig.min_pitch_deg) * i as f32 / n as f32)
        .collect();
    let line = |f: &dyn Fn((f32, f32, f32)) -> f32| {
        at.iter()
            .map(|p| format!("{:.2}", f(rig.sample(*p))))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let top = rig
        .keys
        .iter()
        .map(|k| k.boom_m.max(k.pivot_up_m))
        .fold(1.0f32, f32::max)
        .ceil();
    s.push_str("\nThe curves through the range: the boom (top line), the pivot's height above the vehicle's top and its slide, times 4 so it reads on the same axis (a slide of 1 shows as 4):\n\n```mermaid\nxychart-beta\n    title \"Orbit rig curves by look pitch\"\n");
    let _ = writeln!(
        s,
        "    x-axis \"look pitch, degrees\" [{}]",
        at.iter()
            .map(|p| format!("{p:.0}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(s, "    y-axis \"m\" 0 --> {top}");
    let _ = writeln!(s, "    line [{}]", line(&|c| c.0));
    let _ = writeln!(s, "    line [{}]", line(&|c| c.1));
    let _ = writeln!(s, "    line [{}]", line(&|c| c.2 * 4.0));
    s.push_str("```\n\n| Host | Boom × | Pivot raised (m) |\n| --- | --- | --- |\n");
    for (id, h) in &rig.hosts {
        let _ = writeln!(s, "| `{id}` | {} | {} |", h.boom_scale, h.pivot_up_m);
    }
    let t = rig.see_through;
    let _ = writeln!(
        s,
        "\n| See-through | Value |\n| --- | --- |\n| Reticle circle (share of the screen height) | {} |\n| Target circle (share of the height) | {} |\n| Pixels removed at the centre | {:.0} % |\n| Fade in (s) | {} |\n| Fade out (s) | {} |",
        t.reticle_radius,
        t.target_radius,
        t.strength * 100.0,
        t.fade_in_s,
        t.fade_out_s
    );
    s
}

/// The orbit rig reference file.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let path = root.join("data/orbit_camera.ron");
    let text = std::fs::read_to_string(&path).map_err(|source| DocsGenError::Io {
        path: path.clone(),
        source,
    })?;
    let rig = OrbitRig::parse(&text).map_err(|message| DocsGenError::Data {
        path: path.clone(),
        message,
    })?;
    Ok(vec![GeneratedFile {
        path: format!("{GENERATED_DIR}/orbit_rig.md"),
        contents: render(&rig),
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rig_page_lists_every_key_and_host() {
        let rig = OrbitRig::builtin();
        let s = render(rig);
        for k in &rig.keys {
            assert!(s.contains(&format!("| {} | {} |", k.pitch_deg, k.boom_m)));
        }
        for id in rig.hosts.keys() {
            assert!(s.contains(&format!("`{id}`")));
        }
    }
}
