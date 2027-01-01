//! World landmarks (FATE-128): a top-down map of one open-world seed with its
//! roads, roadside props and landmarks, for `docs/reference/world-landmarks.md`.
//!
//! ```text
//! cargo run --release -p fate-world --example landmark_map -- <seed> <out.png> [size_m] [px]
//! ```
//!
//! The ground is shaded by height (plains green, other biomes brown, water
//! blue), roads dark grey, the town (white ring) at the centre and the
//! settlement (white square); roadside props are small grey dots, landmark
//! parts their collider boxes, and each landmark a ring in its colour
//! (airliner orange, apartment block magenta, gas station red, overpass
//! cyan, water tower blue, radio mast white, the rest yellow). The map
//! prints every landmark's centre and distance from the town.

use std::io::BufWriter;

use fate_core::Vec2;
use fate_world::foliage::{FoliageCollider, FoliageParams};
use fate_world::landmarks::LandmarkParams;
use fate_world::roadside::{footprint, layout};
use fate_world::worldgen::{Biome, Generator};

fn colour(id: &str) -> [u8; 3] {
    match id {
        "airliner_crashed" => [255, 140, 20],
        "building_demolished" => [230, 40, 210],
        "gas_station_burnt" => [220, 30, 30],
        "overpass_collapsed" => [40, 230, 230],
        "water_tower_toppled" => [40, 90, 240],
        "radio_mast_toppled" => [255, 255, 255],
        _ => [250, 230, 40],
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(26);
    let out = a
        .get(2)
        .cloned()
        .unwrap_or_else(|| format!("landmarks-{seed}.png"));
    let size: f32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(5600.0);
    let px: usize = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(1400);
    let g = Generator::open_world(seed);
    let l = layout(&g);
    let fp = FoliageParams::builtin();
    let lp = LandmarkParams::builtin();
    let m = size / px as f32;
    let to_px = |p: Vec2| {
        (
            ((p.x + size * 0.5) / m) as i64,
            ((p.y + size * 0.5) / m) as i64,
        )
    };
    let mut img = vec![0u8; px * px * 3];
    let set = |img: &mut Vec<u8>, (i, j): (i64, i64), c: [u8; 3]| {
        if (0..px as i64).contains(&i) && (0..px as i64).contains(&j) {
            let k = (j as usize * px + i as usize) * 3;
            img[k..k + 3].copy_from_slice(&c);
        }
    };
    let net = g.roads().expect("an open world has roads");
    let band = net.params.width_m * 0.5 + net.params.shoulder_m;
    for j in 0..px {
        for i in 0..px {
            let x = (i as f32 + 0.5) * m - size * 0.5;
            let z = (j as f32 + 0.5) * m - size * 0.5;
            let c = g.column(x, z);
            let dx = g.column(x + m, z).height - c.height;
            let shade = (1.0 - dx / m * 0.8).clamp(0.6, 1.3);
            let lift = (c.height / 160.0).clamp(0.0, 1.0);
            let on_road = net
                .nearest(Vec2::new(x, z))
                .is_some_and(|h| h.dist < band.max(m * 0.8));
            let rgb = if on_road {
                [0.16, 0.16, 0.17]
            } else if c.water.is_some() || c.river > 0.5 || c.height < g.params().sea_level_m {
                [0.22, 0.42, 0.70]
            } else if c.biome == Biome::Plains {
                [0.40 + 0.25 * lift, 0.55 + 0.15 * lift, 0.32 + 0.2 * lift]
            } else {
                [0.52 + 0.3 * lift, 0.44 + 0.3 * lift, 0.33 + 0.3 * lift]
            };
            let k = (j * px + i) * 3;
            for ch in 0..3 {
                img[k + ch] = ((rgb[ch] * shade).clamp(0.0, 1.0) * 255.0) as u8;
            }
        }
    }
    // Roadside props: grey dots; landmark parts: their footprints.
    let landmark_species: Vec<&str> = lp
        .kinds
        .iter()
        .flat_map(|k| {
            k.parts
                .iter()
                .map(|p| p.species.as_str())
                .chain(k.scatter.iter().map(|s| s.species.as_str()))
        })
        .collect();
    for props in l.cells.values() {
        for f in props {
            let s = &fp.species[f.species as usize];
            let at = f.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + f.pos.local;
            if landmark_species.contains(&s.id.as_str())
                && matches!(s.collider, Some(FoliageCollider::Box { .. }))
            {
                for p in footprint(s, at.x, at.z, f.yaw) {
                    set(&mut img, to_px(p), [20, 20, 20]);
                }
            } else {
                set(&mut img, to_px(Vec2::new(at.x, at.z)), [90, 90, 90]);
            }
        }
    }
    // The town ring and the settlement square.
    let town_r = g.params().town.radius_m;
    for k in 0..720 {
        let t = k as f32 / 720.0 * core::f32::consts::TAU;
        set(
            &mut img,
            to_px(Vec2::new(town_r * libm::cosf(t), town_r * libm::sinf(t))),
            [255, 255, 255],
        );
    }
    let s = g.settlement();
    let s = s.chunk.as_vec3() * fate_core::CHUNK_SIZE + s.local;
    let (si, sj) = to_px(Vec2::new(s.x, s.z));
    for d in -6..=6 {
        for (di, dj) in [(d, -6), (d, 6), (-6, d), (6, d)] {
            set(&mut img, (si + di, sj + dj), [255, 255, 255]);
        }
    }
    // Landmarks: two rings in their colour.
    for site in &l.landmarks {
        let k = &lp.kinds[site.kind];
        let c = colour(&k.id);
        for r in [k.radius_m.max(m * 10.0), k.radius_m.max(m * 10.0) + m * 2.0] {
            for n in 0..720 {
                let t = n as f32 / 720.0 * core::f32::consts::TAU;
                set(
                    &mut img,
                    to_px(site.centre + Vec2::new(r * libm::cosf(t), r * libm::sinf(t))),
                    c,
                );
            }
        }
        println!(
            "{:<18} at ({:7.1}, {:7.1}), {:6.0} m from the town",
            k.id,
            site.centre.x,
            site.centre.y,
            site.centre.length()
        );
    }
    let file = std::fs::File::create(&out).expect("create the png");
    let mut e = png::Encoder::new(BufWriter::new(file), px as u32, px as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .and_then(|mut w| w.write_image_data(&img))
        .expect("write the png");
    println!("wrote {out}");
}
