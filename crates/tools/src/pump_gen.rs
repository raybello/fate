//! Reference for the pump station (FATE-52), from `data/pump_station.ron`:
//! its moving parts, each with its pivot, axis and limits.

use std::fmt::Write as _;
use std::path::Path;

use fate_game::pump::PumpRules;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn render(r: &PumpRules) -> String {
    let mut s = String::from(BANNER);
    s.push_str("<!-- Source: data/pump_station.ron -->\n\n");
    s.push_str("| Part | Node | Pivot (in the station's frame, m) | Axis | Limits |\n| --- | --- | --- | --- | --- |\n");
    let f = |(x, y, z): (f32, f32, f32)| format!("({x}, {y}, {z})");
    let (h, c) = (r.body.half, r.body.centre);
    let _ = writeln!(
        s,
        "| Housing | `pump_station` | on the ground at its centre | — | fixed; collision box {:.2} × {:.2} × {:.2} m centred at {} |",
        2.0 * h.0,
        2.0 * h.1,
        2.0 * h.2,
        f(c)
    );
    let _ = writeln!(
        s,
        "| Handwheel | `wheel` | {} | +Z (the axle) | unlimited; {} rad/s while the pump runs |",
        f(r.wheel_at),
        r.wheel_rad_s
    );
    let _ = writeln!(
        s,
        "| Lever | `lever` | {} | +X | {}° (off) to {}° (on), thrown in {} s |",
        f(r.lever_at),
        r.lever_deg.0,
        r.lever_deg.1,
        r.lever_s
    );
    s
}

/// The pump station reference file.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/pump_station.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let r = PumpRules::parse(&text).map_err(|message| DocsGenError::Data {
        path: rel.clone(),
        message,
    })?;
    Ok(vec![GeneratedFile {
        path: format!("{GENERATED_DIR}/pump-station.md"),
        contents: render(&r),
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_lists_both_moving_parts() {
        let t = render(PumpRules::builtin());
        assert!(t.contains("| Handwheel | `wheel` |") && t.contains("| Lever | `lever` |"), "{t}");
    }
}
