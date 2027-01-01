//! Reference for the objective cues (FATE-158), from
//! `data/objective_cues.ron`: which cues each kind of target shows, and
//! the ring's, path's, marker's and arrow's parameters.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::objective_cues::CueConfig;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn kinds(c: &CueConfig) -> String {
    let mut s = String::from(BANNER);
    s.push_str("<!-- Source: data/objective_cues.ron -->\n\n");
    s.push_str("| Target | Cues | Hint line |\n| --- | --- | --- |\n");
    for k in &c.kinds {
        let cues: Vec<String> = k.cues.iter().map(|q| format!("{q:?}")).collect();
        let _ = writeln!(
            s,
            "| {:?} | {} | {} |",
            k.kind,
            cues.join(", "),
            k.hint.as_deref().map_or("—".into(), |h| format!("\"{h}\""))
        );
    }
    let _ = writeln!(
        s,
        "\nColours: the theme's `{}` (objective) and `{}` (confirm), glowing at {} × their linear value. \
         A place of radius up to {} m is a parking spot (`Park`), a bigger one an area to reach (`GoTo`). \
         The camp's stations show within {} m when no objective is in hand, \
         and the nearest world cache not yet emptied within {} m (`Loot`).",
        c.objective_color,
        c.confirm_color,
        c.glow,
        c.park_max_radius_m,
        c.station_range_m,
        c.loot_range_m
    );
    s
}

fn row(s: &mut String, k: &str, v: impl std::fmt::Display) {
    let _ = writeln!(s, "| {k} | {v} |");
}

fn look(c: &CueConfig) -> String {
    let mut s = String::from(BANNER);
    s.push_str("<!-- Source: data/objective_cues.ron -->\n\n");
    s.push_str("**Ground ring**\n\n| Parameter | Value |\n| --- | --- |\n");
    let r = &c.ring;
    row(&mut s, "Segments", r.segments);
    row(&mut s, "Band width (m)", r.width_m);
    row(&mut s, "Height above the ground (m)", r.lift_m);
    row(&mut s, "Wall height (m)", r.wall_m);
    row(&mut s, "Wall glow", r.wall_glow);
    row(&mut s, "Least drawn radius (m)", r.min_radius_m);
    row(&mut s, "Breath period (s)", r.pulse_s);
    row(&mut s, "Glow at the bottom of a breath", r.pulse_low);
    row(&mut s, "Sweep travel (share of radius)", r.sweep_grow);
    row(&mut s, "Sweep width (m)", r.sweep_width_m);
    row(&mut s, "Confirm glow", r.confirm_glow);
    row(&mut s, "Confirm hold after completion (s)", r.confirm_hold_s);
    row(&mut s, "Terrain re-sample (s)", r.resample_s);
    s.push_str("\n**Path outline**\n\n| Parameter | Value |\n| --- | --- |\n");
    let p = &c.path;
    row(&mut s, "Dash length (m)", p.dash_m);
    row(&mut s, "Gap (m)", p.gap_m);
    row(&mut s, "Dash width (m)", p.width_m);
    row(&mut s, "Edge lines from the centre (m)", p.edge_m);
    row(&mut s, "Height above the ground (m)", p.lift_m);
    row(&mut s, "Flow towards the finish (m/s)", p.flow_mps);
    row(&mut s, "Dug stretch glow", p.dug_glow);
    row(&mut s, "Start beacon height (m)", p.beacon_height_m);
    row(&mut s, "Start beacon width (m)", p.beacon_width_m);
    s.push_str("\n**Marker and edge arrow**\n\n| Parameter | Value |\n| --- | --- |\n");
    row(&mut s, "Marker size (px at 1080p)", c.marker.size_px);
    row(&mut s, "Marker height above the target (m)", c.marker.lift_m);
    row(&mut s, "Marker hidden within (m)", c.marker.hide_within_m);
    row(&mut s, "Arrow size (px at 1080p)", c.arrow.size_px);
    row(&mut s, "Arrow margin from the edge (px at 1080p)", c.arrow.margin_px);
    s
}

/// The objective cue reference files.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/objective_cues.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let c = CueConfig::parse(&text).map_err(|message| DocsGenError::Data {
        path: rel.clone(),
        message,
    })?;
    Ok(vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/objective-cues.md"),
            contents: kinds(&c),
        },
        GeneratedFile {
            path: format!("{GENERATED_DIR}/objective-cues-look.md"),
            contents: look(&c),
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_is_a_row() {
        let c = CueConfig::builtin();
        let k = kinds(c);
        for x in &c.kinds {
            assert!(k.contains(&format!("| {:?} |", x.kind)), "{:?}", x.kind);
        }
        assert!(look(c).contains("Breath period"));
    }
}
