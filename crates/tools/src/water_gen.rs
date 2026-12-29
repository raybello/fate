//! Reference for water (FATE-137), from `data/water.ron`: each kind's fill,
//! wave octaves and look.

use std::fmt::Write as _;
use std::path::Path;

use fate_world::water::WaterParams;

use crate::docs_gen::{BANNER, DocsGenError, GENERATED_DIR, GeneratedFile};

fn render(p: &WaterParams) -> String {
    let mut s = String::from(BANNER);
    s.push_str("<!-- Source: data/water.ron -->\n\n");
    let _ = writeln!(
        s,
        "The surface stands {} m below the uncut ground, and a column has water where it is at least {} m deep.\n",
        p.freeboard_m, p.min_depth_m
    );
    let c = p.channel;
    let _ = writeln!(
        s,
        "A dug channel holds water once the camp has the Water utility: its surface stands at {} of the depth dug at the centre line above the centre's bed, once the centre is dug at least {} m, and columns up to {} m past the planned half width can hold water.\n",
        c.fill, c.min_dug_m, c.bank_m
    );
    s.push_str(
        "| Kind | First octave (amplitude, wavelength) | Octaves (vertex / fragment) | Lacunarity | Persistence | Phase speed | Drift | Absorption | Foam below | Roughness |\n",
    );
    s.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for t in &p.types {
        let w = t.waves;
        let _ = writeln!(
            s,
            "| {:?} | {} m, {} m | {} / {} | {} | {} | {} m/s | {} m/s | {} m | {} m | {} |",
            t.kind,
            w.amplitude_m,
            w.wavelength_m,
            w.vertex_octaves,
            w.octaves,
            w.lacunarity,
            w.persistence,
            w.speed_mps,
            w.flow_mps,
            t.absorb_m,
            t.foam_depth_m,
            t.roughness
        );
    }
    s.push_str(
        "\nWhat of the bed gets through the water (red, green, blue), `transmit_1m` raised to the depth:\n\n| Kind | 0.1 m | 0.35 m (the ford) | 1 m | 2.85 m (the river) |\n| --- | --- | --- | --- | --- |\n",
    );
    for t in &p.types {
        let (r, g, b) = t.transmit_1m;
        let at = |d: f32| format!("{:.2}, {:.2}, {:.2}", r.powf(d), g.powf(d), b.powf(d));
        let _ = writeln!(
            s,
            "| {:?} | {} | {} | {} | {} |",
            t.kind,
            at(0.1),
            at(0.35),
            at(1.0),
            at(2.85)
        );
    }
    s.push_str("\nEach kind's octaves, as the fragment shader sums them:\n\n");
    s.push_str("| Kind | Octave | Amplitude (m) | Wavelength (m) | Direction from the flow |\n| --- | --- | --- | --- | --- |\n");
    for t in &p.types {
        let w = t.waves;
        let (mut a, mut l) = (w.amplitude_m, w.wavelength_m);
        for i in 0..w.octaves {
            let deg = (i as f32 * w.angle_step_rad).to_degrees() % 360.0;
            let _ = writeln!(
                s,
                "| {:?} | {i} | {a:.4} | {l:.3} | {deg:.0}° |",
                t.kind
            );
            a *= w.persistence;
            l /= w.lacunarity;
        }
    }
    s
}

/// The water reference file.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let rel = root.join("data/water.ron");
    let text = std::fs::read_to_string(&rel).map_err(|source| DocsGenError::Io {
        path: rel.clone(),
        source,
    })?;
    let p = WaterParams::parse(&text).map_err(|message| DocsGenError::Data {
        path: rel.clone(),
        message,
    })?;
    Ok(vec![GeneratedFile {
        path: format!("{GENERATED_DIR}/water.md"),
        contents: render(&p),
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_water_table_lists_every_kind_and_octave() {
        let p = WaterParams::builtin();
        let s = render(p);
        for t in &p.types {
            assert!(s.contains(&format!("| {:?} | {} m, {} m |", t.kind, t.waves.amplitude_m, t.waves.wavelength_m)));
            assert!(s.contains(&format!("| {:?} | {} |", t.kind, t.waves.octaves - 1)));
        }
    }
}
