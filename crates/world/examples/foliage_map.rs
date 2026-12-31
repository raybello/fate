//! A top-down map of the open world's trees (FATE-128): each 32 m cell
//! coloured by the species with the most trees in it, over the ground
//! (grey) and water (blue), so the variant areas show.
//!
//! ```text
//! cargo run --release -p fate-world --example foliage_map -- <seed> <out.png> [size_m]
//! ```

use std::io::BufWriter;

use fate_world::foliage::{FoliageKind, FoliageParams, cell_of, scatter_cell};
use fate_world::worldgen::Generator;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(26);
    let out = a.get(2).cloned().unwrap_or_else(|| "foliage.png".into());
    let size: f32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(4096.0);
    let g = Generator::open_world(seed);
    let p = FoliageParams::builtin();
    let palette: [[u8; 3]; 16] = [
        [230, 230, 120],
        [30, 90, 40],
        [120, 190, 90],
        [70, 120, 110],
        [150, 120, 100],
        [200, 120, 40],
        [110, 60, 30],
        [60, 160, 60],
        [200, 200, 230],
        [20, 60, 80],
        [180, 150, 60],
        [110, 140, 90],
        [240, 160, 160],
        [90, 90, 180],
        [160, 90, 160],
        [90, 200, 200],
    ];
    let trees: Vec<usize> = (0..p.species.len())
        .filter(|&i| p.species[i].kind == FoliageKind::Tree)
        .collect();
    let n = (size / p.cell_m) as usize;
    let mut img = vec![0u8; n * n * 3];
    let (c0x, c0z) = cell_of(p, -size * 0.5, -size * 0.5);
    for j in 0..n {
        for i in 0..n {
            let cell = (c0x + i as i64, c0z + j as i64);
            let mut count = vec![0usize; p.species.len()];
            for f in scatter_cell(&g, p, cell) {
                count[f.species as usize] += 1;
            }
            let best = trees
                .iter()
                .copied()
                .max_by_key(|&s| (count[s], usize::MAX - s));
            let (x, z) = (
                (cell.0 as f32 + 0.5) * p.cell_m,
                (cell.1 as f32 + 0.5) * p.cell_m,
            );
            let col = g.column(x, z);
            let rgb = match best {
                Some(s) if count[s] > 0 => {
                    palette[trees.iter().position(|&t| t == s).unwrap() % 16]
                }
                _ if col.height < g.params().sea_level_m || col.water.is_some() => [60, 100, 170],
                _ => [140, 140, 135],
            };
            img[(j * n + i) * 3..(j * n + i) * 3 + 3].copy_from_slice(&rgb);
        }
    }
    let w = BufWriter::new(std::fs::File::create(&out).expect("create"));
    let mut e = png::Encoder::new(w, n as u32, n as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .expect("header")
        .write_image_data(&img)
        .expect("png");
    for (k, &s) in trees.iter().enumerate() {
        println!("{} = {:?}", p.species[s].id, palette[k % 16]);
    }
}
