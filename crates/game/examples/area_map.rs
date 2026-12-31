//! World enemy areas (FATE-128): a top-down map of a seed's areas, and a
//! chart of areas and drones by distance from the settlement over many
//! seeds, for `docs/design/world-areas.md`.
//!
//! ```text
//! cargo run -p fate-game --example area_map -- map <seed> <out.png> [size_m] [px]
//! cargo run -p fate-game --example area_map -- chart <seeds> <out.svg>
//! ```
//!
//! Map: the ground shaded by height (plains green, other biomes brown,
//! water blue), the settlement (white square) and its safe ring, the tier
//! rings (grey), nests (red), patrols (orange, with their loops) and hot
//! zones (magenta), each sized by its most drones per fill; loot caches as
//! small squares (crates cyan, vans yellow, supply pods white).

use std::fmt::Write as _;
use std::io::BufWriter;

use fate_core::Vec3;
use fate_game::world_areas::{self, AreaKind, SpawnArea};
use fate_world::worldgen::{Biome, Generator};

fn pois(g: &Generator) -> Vec<Vec3> {
    // Until the road network lands, the town's prefabs are the only points
    // of interest the generator has: one per prefab kind.
    let mut out: Vec<Vec3> = Vec::new();
    let o = fate_core::WorldOrigin::default();
    for p in g.placements() {
        let at = o.to_local(p.pos);
        if out.iter().all(|q| (*q - at).length() > 200.0) {
            out.push(at);
        }
    }
    out
}

fn place(seed: u64) -> (Generator, Vec<SpawnArea>) {
    let g = Generator::new(seed);
    let a = world_areas::place_in_world(world_areas::areas(), seed, &g, &pois(&g));
    (g, a)
}

fn map(seed: u64, out: &str, size: f32, px: usize) {
    let (g, mut areas) = place(seed);
    let f = world_areas::areas();
    let s = fate_core::WorldOrigin::default().to_local(g.settlement());
    // The Hollow at the landmarks, after the grid's (whose caches these are).
    let grid = areas.len();
    let props = fate_game::world_caches::generator_props(&g);
    let at = world_areas::place_at_landmarks(
        f,
        seed,
        s,
        &props,
        &areas,
        world_areas::worldgen_ground(&g),
    );
    areas.extend(at);
    let m = size / px as f32;
    let mut img = vec![0u8; px * px * 3];
    for j in 0..px {
        for i in 0..px {
            let x = s.x + (i as f32 + 0.5) * m - size * 0.5;
            let z = s.z + (j as f32 + 0.5) * m - size * 0.5;
            let c = g.column(x, z);
            let dx = g.column(x + m, z).height - c.height;
            let shade = (1.0 - dx / m * 0.8).clamp(0.6, 1.3);
            let lift = (c.height / 160.0).clamp(0.0, 1.0);
            let rgb = if c.water.is_some() || c.river > 0.5 {
                [0.22, 0.42, 0.70]
            } else if c.biome == Biome::Plains {
                [0.40 + 0.25 * lift, 0.55 + 0.15 * lift, 0.32 + 0.2 * lift]
            } else {
                [0.58 + 0.3 * lift, 0.50 + 0.3 * lift, 0.40 + 0.3 * lift]
            };
            let o = (j * px + i) * 3;
            for k in 0..3 {
                // Dim the ground so the markers read.
                img[o + k] = ((rgb[k] * shade * 0.8).clamp(0.0, 1.0) * 255.0) as u8;
            }
        }
    }
    let to_px = |x: f32, z: f32| {
        (
            ((x - s.x + size * 0.5) / m) as i32,
            ((z - s.z + size * 0.5) / m) as i32,
        )
    };
    let put = |img: &mut Vec<u8>, i: i32, j: i32, col: [u8; 3]| {
        if i >= 0 && j >= 0 && (i as usize) < px && (j as usize) < px {
            let o = (j as usize * px + i as usize) * 3;
            img[o..o + 3].copy_from_slice(&col);
        }
    };
    let ring = |img: &mut Vec<u8>, c: Vec3, r_m: f32, col: [u8; 3], dash: bool| {
        let n = (r_m / m * 8.0) as i32 + 16;
        for k in 0..n {
            if dash && (k / 6) % 2 == 1 {
                continue;
            }
            let a = core::f32::consts::TAU * k as f32 / n as f32;
            let (i, j) = to_px(c.x + r_m * libm::cosf(a), c.z + r_m * libm::sinf(a));
            put(img, i, j, col);
        }
    };
    let disc = |img: &mut Vec<u8>, c: Vec3, r: i32, col: [u8; 3]| {
        let (ci, cj) = to_px(c.x, c.z);
        for dj in -r..=r {
            for di in -r..=r {
                let d2 = di * di + dj * dj;
                if d2 <= r * r {
                    let edge = d2 > (r - 1) * (r - 1);
                    put(img, ci + di, cj + dj, if edge { [20, 20, 20] } else { col });
                }
            }
        }
    };
    for t in &f.tiers {
        if t.to_m < f.max_radius_m {
            ring(&mut img, s, t.to_m, [200, 200, 200], true);
        }
    }
    ring(&mut img, s, f.max_radius_m, [235, 235, 235], false);
    ring(&mut img, s, f.safe_radius_m, [255, 255, 255], false);
    for a in &areas {
        if a.kind == AreaKind::Patrol {
            for w in 0..a.tuning.patrol.len() {
                let p = a.tuning.patrol[w];
                let q = a.tuning.patrol[(w + 1) % a.tuning.patrol.len()];
                for k in 0..=20 {
                    let t = k as f32 / 20.0;
                    let (i, j) = to_px(p.x + (q.x - p.x) * t, p.z + (q.z - p.z) * t);
                    put(&mut img, i, j, [255, 190, 90]);
                }
            }
        }
        let col = match a.kind {
            AreaKind::Nest => [225, 50, 45],
            AreaKind::Patrol => [250, 150, 30],
            AreaKind::Hot => [230, 60, 220],
        };
        let r = 3 + a.tuning.count.1 as i32 / 2;
        disc(&mut img, a.pos, r, col);
    }
    let mut caches = fate_game::world_caches::place(
        f,
        seed,
        s,
        &areas[..grid],
        &pois(&g),
        world_areas::worldgen_ground(&g),
    );
    caches.extend(fate_game::world_caches::place_on_props(
        f,
        seed,
        s,
        &props,
        world_areas::worldgen_ground(&g),
    ));
    for c in &caches {
        let col = match f.caches.kinds[c.kind].kind {
            fate_game::world_caches::CacheKind::Crate => [60, 230, 240],
            fate_game::world_caches::CacheKind::Wreck => [250, 230, 60],
            fate_game::world_caches::CacheKind::Supply => [255, 255, 255],
            fate_game::world_caches::CacheKind::Trunk
            | fate_game::world_caches::CacheKind::Locker
            | fate_game::world_caches::CacheKind::Luggage => [240, 120, 200],
        };
        let (ci, cj) = to_px(c.pos.x, c.pos.z);
        for dj in -2..=2 {
            for di in -2..=2 {
                let edge = di == -2 || di == 2 || dj == -2 || dj == 2;
                put(
                    &mut img,
                    ci + di,
                    cj + dj,
                    if edge { [20, 20, 20] } else { col },
                );
            }
        }
    }
    let (ci, cj) = to_px(s.x, s.z);
    for dj in -5..=5 {
        for di in -5..=5 {
            put(&mut img, ci + di, cj + dj, [255, 255, 255]);
        }
    }
    let file = std::fs::File::create(out).expect("create the png");
    let mut e = png::Encoder::new(BufWriter::new(file), px as u32, px as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .and_then(|mut w| w.write_image_data(&img))
        .expect("write the png");
    let by = |k| areas.iter().filter(|a| a.kind == k).count();
    println!(
        "seed {seed}: {} areas ({} nests, {} patrols, {} hot zones; {} at landmarks), {} caches -> {out}",
        areas.len(),
        by(AreaKind::Nest),
        by(AreaKind::Patrol),
        by(AreaKind::Hot),
        areas.len() - grid,
        caches.len()
    );
}

/// Areas and drones per fill by distance band, averaged over `seeds`
/// seeds, as an SVG bar chart.
fn chart(seeds: u64, out: &str) {
    let f = world_areas::areas();
    let band = 250.0;
    let bands = (f.max_radius_m / band).ceil() as usize;
    let kinds = [AreaKind::Nest, AreaKind::Patrol, AreaKind::Hot];
    let mut areas = vec![[0.0f32; 3]; bands];
    let mut drones = vec![0.0f32; bands];
    for seed in 1..=seeds {
        let (_, a) = place(seed);
        for x in &a {
            let b = ((x.from_settlement_m / band) as usize).min(bands - 1);
            let k = kinds.iter().position(|k| *k == x.kind).unwrap();
            areas[b][k] += 1.0 / seeds as f32;
            let (lo, hi) = x.tuning.count;
            drones[b] += 0.5 * (lo + hi) as f32 / seeds as f32;
        }
    }
    let (w, h, l, t, bot) = (760.0, 370.0, 56.0, 52.0, 50.0);
    let pw = w - l - 60.0;
    let ph = h - t - bot;
    let max_a = areas
        .iter()
        .map(|a| a.iter().sum::<f32>())
        .fold(1.0f32, f32::max)
        .ceil();
    let max_d = drones.iter().copied().fold(1.0f32, f32::max).ceil();
    let bw = pw / bands as f32;
    let mut svg = String::new();
    let _ = write!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" font-family="sans-serif" font-size="12">
<rect width="100%" height="100%" fill="#ffffff"/>
<text x="{l}" y="22" font-size="14" font-weight="600">Areas (bars) and mean drones per fill (line) by distance from the settlement, mean of {seeds} seeds</text>
"##
    );
    let cols = ["#d9362d", "#f0961e", "#d93cdc"];
    for (b, a) in areas.iter().enumerate() {
        let mut y = t + ph;
        for (k, v) in a.iter().enumerate() {
            let hgt = v / max_a * ph;
            y -= hgt;
            let _ = writeln!(
                svg,
                r#"<rect x="{:.1}" y="{y:.1}" width="{:.1}" height="{hgt:.1}" fill="{}"/>"#,
                l + b as f32 * bw + 2.0,
                bw - 4.0,
                cols[k]
            );
        }
        if b % 2 == 0 {
            let _ = writeln!(
                svg,
                r##"<text x="{:.1}" y="{:.1}" text-anchor="middle" fill="#444">{}</text>"##,
                l + b as f32 * bw,
                t + ph + 16.0,
                b as f32 * band
            );
        }
    }
    let pts: Vec<String> = drones
        .iter()
        .enumerate()
        .map(|(b, d)| {
            format!(
                "{:.1},{:.1}",
                l + (b as f32 + 0.5) * bw,
                t + ph - d / max_d * ph
            )
        })
        .collect();
    let _ = writeln!(
        svg,
        r##"<polyline points="{}" fill="none" stroke="#2a4d8f" stroke-width="2.5"/>"##,
        pts.join(" ")
    );
    for i in 0..=4 {
        let v = i as f32 / 4.0;
        let y = t + ph - v * ph;
        let _ = writeln!(
            svg,
            r##"<line x1="{l}" x2="{:.1}" y1="{y:.1}" y2="{y:.1}" stroke="#e5e5e5"/><text x="{:.1}" y="{:.1}" text-anchor="end" fill="#444">{:.1}</text><text x="{:.1}" y="{:.1}" fill="#2a4d8f">{:.0}</text>"##,
            l + pw,
            l - 6.0,
            y + 4.0,
            v * max_a,
            l + pw + 6.0,
            y + 4.0,
            v * max_d
        );
    }
    for t2 in &f.tiers {
        if t2.to_m < f.max_radius_m {
            let x = l + t2.to_m / band * bw;
            let _ = writeln!(
                svg,
                r##"<line x1="{x:.1}" x2="{x:.1}" y1="{t}" y2="{:.1}" stroke="#888" stroke-dasharray="4 4"/><text x="{:.1}" y="{:.1}" text-anchor="end" fill="#666">{} ends</text>"##,
                t + ph,
                x - 4.0,
                t - 4.0,
                t2.name
            );
        }
    }
    let _ = write!(
        svg,
        r##"<text x="{:.1}" y="{:.1}" text-anchor="middle" fill="#444">metres from the settlement</text>
<text x="14" y="{:.1}" transform="rotate(-90 14 {:.1})" text-anchor="middle" fill="#444">areas per 250 m band</text>
<text x="{:.1}" y="{:.1}" transform="rotate(90 {:.1} {:.1})" text-anchor="middle" fill="#2a4d8f">drones per fill in the band</text>
<rect x="{:.1}" y="{:.1}" width="10" height="10" fill="{}"/><text x="{:.1}" y="{:.1}">nest</text>
<rect x="{:.1}" y="{:.1}" width="10" height="10" fill="{}"/><text x="{:.1}" y="{:.1}">patrol</text>
<rect x="{:.1}" y="{:.1}" width="10" height="10" fill="{}"/><text x="{:.1}" y="{:.1}">hot zone</text>
</svg>
"##,
        l + pw / 2.0,
        h - 12.0,
        t + ph / 2.0,
        t + ph / 2.0,
        w - 14.0,
        t + ph / 2.0,
        w - 14.0,
        t + ph / 2.0,
        l + 10.0,
        t + 4.0,
        cols[0],
        l + 24.0,
        t + 13.0,
        l + 80.0,
        t + 4.0,
        cols[1],
        l + 94.0,
        t + 13.0,
        l + 150.0,
        t + 4.0,
        cols[2],
        l + 164.0,
        t + 13.0,
    );
    std::fs::write(out, svg).expect("write the svg");
    println!("chart over {seeds} seeds -> {out}");
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("chart") => {
            let seeds = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(20);
            chart(
                seeds,
                a.get(3).map_or("areas-by-distance.svg", String::as_str),
            );
        }
        _ => {
            let seed = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
            let out = a
                .get(3)
                .cloned()
                .unwrap_or_else(|| format!("areas-{seed}.png"));
            let size = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(6400.0);
            let px = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(800);
            map(seed, &out, size, px);
        }
    }
}
