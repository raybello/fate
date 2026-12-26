//! Draws the residency wanted set (FATE-26) as an SVG: one square per chunk
//! column, coloured by LOD, with the 256/512/1,024 m rings.
//!
//! ```text
//! cargo run --release -p fate-world --example residency_map -- out.svg
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fate_core::WorldPos;
use fate_world::source::TestTerrain;
use fate_world::{Residency, WorldData};

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "residency.svg".into());
    let w = WorldData::new(1, Box::new(TestTerrain::new(1)));
    let full = Residency::new(fate_world::ResidencyConfig {
        cap: usize::MAX,
        ..Default::default()
    });
    let all = full.wanted_set(&w, WorldPos::default());
    let mut cols = std::collections::BTreeSet::new();
    for c in &all {
        cols.insert((c.x, c.z, c.lod));
    }
    let mut by = [0usize; 3];
    for c in &cols {
        by[c.2 as usize] += 1;
    }
    println!("uncapped: {} chunks, columns per lod {:?}", all.len(), by);
    let r = Residency::default();
    let set = r.wanted_set(&w, WorldPos::default());
    let mut columns: BTreeMap<(i64, i64, u8), usize> = BTreeMap::new();
    let mut per_lod = [0usize; 3];
    for c in &set {
        *columns.entry((c.x, c.z, c.lod)).or_default() += 1;
        per_lod[c.lod as usize] += 1;
    }
    let scale = 0.32; // px per metre
    let half = 1100.0 * scale;
    let mut svg = String::new();
    let size = 2.0 * half;
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {}" font-family="sans-serif" font-size="12">"#,
        size + 56.0
    );
    let _ = writeln!(
        svg,
        r##"<rect width="100%" height="100%" fill="#ffffff"/>"##
    );
    let fill = ["#2a78d6", "#55a868", "#e3a33b"];
    for ((x, z, lod), layers) in &columns {
        let s = 16.0 * (1 << lod) as f32;
        let px = half + *x as f32 * s * scale;
        let pz = half + *z as f32 * s * scale;
        let op = 0.45 + 0.2 * (*layers as f32).min(3.0);
        let _ = writeln!(
            svg,
            r##"<rect x="{px:.1}" y="{pz:.1}" width="{:.1}" height="{:.1}" fill="{}" fill-opacity="{op:.2}" stroke="#ffffff" stroke-width="0.4"/>"##,
            s * scale,
            s * scale,
            fill[*lod as usize]
        );
    }
    for (rad, label) in [(256.0, "256 m"), (512.0, "512 m"), (1024.0, "1,024 m")] {
        let _ = writeln!(
            svg,
            r##"<circle cx="{half}" cy="{half}" r="{:.1}" fill="none" stroke="#222" stroke-width="1.2" stroke-dasharray="5 4"/><text x="{:.1}" y="{:.1}" fill="#222">{label}</text>"##,
            rad * scale,
            half + rad * scale * 0.707 + 4.0,
            half - rad * scale * 0.707 - 4.0
        );
    }
    let _ = writeln!(
        svg,
        r##"<text x="8" y="{:.0}" fill="#222">LOD 0 (16 m): {} chunks · LOD 1 (32 m): {} · LOD 2 (64 m): {} </text><text x="8" y="{:.0}" fill="#222">Total {} (cap 3,000; the full rings want {}). Darker squares have more vertical layers.</text>"##,
        size + 26.0,
        per_lod[0],
        per_lod[1],
        per_lod[2],
        size + 42.0,
        set.len(),
        all.len()
    );
    svg.push_str("</svg>\n");
    std::fs::write(&out, svg).expect("write svg");
    println!("{out}: {} chunks {:?}", set.len(), per_lod);
}
