//! A top-down map of the generated world around spawn (FATE-28), as a PNG.
//!
//! ```text
//! cargo run --release -p fate-world --example worldgen_map -- <seed> <out.png> [size_m] [px] [open]
//! ```
//!
//! Colours: plains green and rocky hills grey-brown, shaded by height and
//! slope; sea and river channels blue; asphalt dark grey; the dirt road
//! tan; the ford orange; the settlement pad and the town's prefabs marked.

use std::io::BufWriter;

use fate_world::Material;
use fate_world::worldgen::{Biome, Generator};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let out = a
        .get(2)
        .cloned()
        .unwrap_or_else(|| format!("worldgen-{seed}.png"));
    let size: f32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(4000.0);
    let px: usize = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(1000);
    // `open` as the fifth argument: the open-world generator (FATE-128).
    let g = if a.get(5).is_some_and(|s| s == "open") {
        Generator::open_world(seed)
    } else {
        Generator::new(seed)
    };
    let sea = g.params().sea_level_m;
    let m = size / px as f32;
    let mut img = vec![0u8; px * px * 3];
    let height = |x: f32, z: f32| g.column(x, z).height;
    for j in 0..px {
        for i in 0..px {
            let x = (i as f32 + 0.5) * m - size * 0.5;
            let z = (j as f32 + 0.5) * m - size * 0.5;
            let c = g.column(x, z);
            // Hill shade from the slope toward the north-west light.
            let dx = height(x + m, z) - c.height;
            let dz = height(x, z + m) - c.height;
            let shade = (1.0 - (dx + dz) / m * 0.6).clamp(0.55, 1.3);
            let lift = ((c.height - sea) / 160.0).clamp(0.0, 1.0);
            let mut rgb: [f32; 3] = match c.biome {
                Biome::Plains => [0.42 + 0.25 * lift, 0.62 + 0.15 * lift, 0.30 + 0.25 * lift],
                Biome::RockyHills => [0.55 + 0.3 * lift, 0.50 + 0.3 * lift, 0.43 + 0.3 * lift],
                Biome::Mesa => [0.70 + 0.2 * lift, 0.52 + 0.2 * lift, 0.32 + 0.2 * lift],
            };
            // Bare rock on steep hill and mesa slopes, as the chunks have it.
            let slope = (dx * dx + dz * dz).sqrt() / m;
            if c.biome != Biome::Plains && slope > g.params().surface.rock_slope {
                rgb = [0.45, 0.43, 0.42];
            }
            rgb = match c.surface {
                Material::Asphalt => [0.20, 0.20, 0.22],
                Material::Dirt if c.biome != Biome::Mesa => [0.72, 0.55, 0.33],
                Material::Rock if c.river > 0.3 => [0.95, 0.55, 0.15],
                Material::Sand => [0.87, 0.80, 0.58],
                _ => rgb,
            };
            if c.height < sea {
                let deep = ((sea - c.height) / 30.0).clamp(0.0, 1.0);
                rgb = [0.18 - 0.1 * deep, 0.38 - 0.15 * deep, 0.62 - 0.1 * deep];
            } else if c.river > 0.5 && c.surface != Material::Rock {
                rgb = [0.20, 0.45, 0.80];
            }
            let o = (j * px + i) * 3;
            for k in 0..3 {
                let v = if c.height < sea {
                    rgb[k]
                } else {
                    rgb[k] * shade
                };
                img[o + k] = (v.clamp(0.0, 1.0) * 255.0) as u8;
            }
        }
    }
    // Markers: prefabs (white), the settlement pad (red ring).
    let mut dot = |x: f32, z: f32, r: i32, col: [u8; 3]| {
        let ci = ((x + size * 0.5) / m) as i32;
        let cj = ((z + size * 0.5) / m) as i32;
        for dj in -r..=r {
            for di in -r..=r {
                let (i, j) = (ci + di, cj + dj);
                if i < 0 || j < 0 || i >= px as i32 || j >= px as i32 || di * di + dj * dj > r * r {
                    continue;
                }
                let o = (j as usize * px + i as usize) * 3;
                img[o..o + 3].copy_from_slice(&col);
            }
        }
    };
    for pl in g.placements() {
        let p = pl.pos.chunk.as_vec3() * 16.0 + pl.pos.local;
        dot(p.x, p.z, 2, [255, 255, 255]);
    }
    // The open world's roads (FATE-128): asphalt shows from the columns;
    // tunnels are drawn over in magenta, and the points of interest in
    // yellow.
    if let Some(net) = g.roads() {
        for road in &net.roads {
            for q in road.points.iter().filter(|q| q.tunnel) {
                dot(q.pos.x, q.pos.y, 1, [230, 40, 200]);
            }
        }
        for poi in net.pois.iter().skip(2) {
            dot(poi.x, poi.y, 6, [40, 40, 40]);
            dot(poi.x, poi.y, 4, [250, 210, 40]);
        }
    }
    let s = g.settlement();
    let sp = s.chunk.as_vec3() * 16.0 + s.local;
    for r in [9, 8] {
        dot(
            sp.x,
            sp.z,
            r,
            if r == 9 {
                [210, 40, 40]
            } else {
                [250, 250, 250]
            },
        );
    }
    dot(sp.x, sp.z, 5, [210, 40, 40]);
    let f = std::fs::File::create(&out).expect("create png");
    let mut e = png::Encoder::new(BufWriter::new(f), px as u32, px as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .expect("header")
        .write_image_data(&img)
        .expect("write");
    println!("{out}: seed {seed}, {size} m across at {m} m per pixel");
}
