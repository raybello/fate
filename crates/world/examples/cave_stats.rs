//! FATE-133 cave numbers: how much of the world has caves, how much of the
//! cave band is air, where the nearest entrance to spawn is, and what caves
//! cost in generation and in loaded chunks.
//!
//! ```text
//! cargo run --release -p fate-world --example cave_stats -- [seed]
//! ```
//!
//! - Coverage: share of land columns (on a 16 m grid, 6 km square around
//!   spawn) with caves, and share whose loaded layers reach the cave floor.
//! - Air: share of the samples between the roof and the floor that are cave
//!   air, in cave columns; entrances: share of cave columns open at the top.
//! - Generation: median and p95 time per LOD 0 chunk of a 256 m square in a
//!   cave district, version 1 against version 2 (budget 2 ms).
//! - Residency: chunks the residency manager wants there (game rings),
//!   version 1 against version 2.
//! - Digs: what a shovel, a 4 m dig into a tunnel and an 8 m crater above a
//!   tunnel cost to apply and to check for islands, on version 1 and
//!   version 2 ground at the same place (medians of 9).

use std::time::Instant;

use fate_core::{Vec3, WorldPos};
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::Generator;
use fate_world::{
    ChunkCoord, ChunkSource, Edit, EditOp, Material, Residency, ResidencyConfig, WorldData,
};

fn chunk_times(g: &Generator, cx: i64, cz: i64) -> (f64, f64, usize) {
    let mut t = Vec::new();
    for z in cz - 8..cz + 8 {
        for x in cx - 8..cx + 8 {
            let (lo, hi) = g.surface_layers(x, z, 0);
            for y in lo..=hi {
                let s = Instant::now();
                std::hint::black_box(g.chunk(ChunkCoord::new(x, y, z)));
                t.push(s.elapsed().as_secs_f64() * 1e3);
            }
        }
    }
    t.sort_by(f64::total_cmp);
    (t[t.len() / 2], t[t.len() * 95 / 100], t.len())
}

fn wanted(g: &Generator, at: WorldPos) -> usize {
    let w = WorldData::new(g.seed, Box::new(g.clone()));
    let r = Residency::new(ResidencyConfig {
        cap: usize::MAX,
        loads_per_update: usize::MAX,
        ..Default::default()
    });
    r.wanted_set(&w, at).len()
}

/// A Remove sphere of radius `r` centred `depth` m under the ground at
/// `(x, z)`, timed on a world of `g` loaded around it: (apply ms, island
/// detection ms, islands), medians of 9.
fn dig(g: &Generator, x: f32, z: f32, depth: f32, r: f32) -> (f64, f64, usize) {
    let (cx, cz) = ((x / 16.0).floor() as i64, (z / 16.0).floor() as i64);
    let (mut apply, mut detect, mut found) = (Vec::new(), Vec::new(), 0);
    for _ in 0..9 {
        let mut w = WorldData::new(g.seed, Box::new(g.clone()));
        for zz in cz - 3..=cz + 3 {
            for xx in cx - 3..=cx + 3 {
                let (lo, hi) = g.surface_layers(xx, zz, 0);
                for y in lo - 1..=hi {
                    w.load(ChunkCoord::new(xx, y, zz));
                }
            }
        }
        let h = g.column(x, z).height;
        let e = Edit::sphere(
            WorldPos::new(I64Vec3::ZERO, Vec3::new(x, h - depth, z)),
            r,
            EditOp::Remove,
            Material::Air,
        );
        let t0 = Instant::now();
        w.apply(&e);
        apply.push(t0.elapsed().as_secs_f64() * 1e3);
        let t0 = Instant::now();
        found = w.detached_islands(&e).len();
        detect.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    apply.sort_by(f64::total_cmp);
    detect.sort_by(f64::total_cmp);
    (apply[4], detect[4], found)
}

fn main() {
    let seed = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let g = Generator::new(seed);
    let v1 = g.clone().with_gen_version(1);
    let p = g.params().caves;
    // Coverage on a 16 m grid.
    let (mut land, mut caves, mut near, mut open) = (0u32, 0u32, 0u32, 0u32);
    let (mut band, mut air) = (0u64, 0u64);
    let mut best: Option<(f32, Vec3)> = None;
    let mut district: Option<(f32, Vec3)> = None;
    for k in -187..=187 {
        for i in -187..=187 {
            let (x, z) = (i as f32 * 16.0, k as f32 * 16.0);
            let col = g.column(x, z);
            if col.height < g.params().sea_level_m {
                continue;
            }
            land += 1;
            let s = g.cave_strength(x, z);
            let (lo, _) = g.surface_layers((x / 16.0).floor() as i64, (z / 16.0).floor() as i64, 0);
            let (lo1, _) =
                v1.surface_layers((x / 16.0).floor() as i64, (z / 16.0).floor() as i64, 0);
            near += u32::from(lo < lo1);
            if s <= 0.0 {
                continue;
            }
            caves += 1;
            let r = (x * x + z * z).sqrt();
            if s >= 1.0 && district.is_none_or(|(d, _)| r < d) {
                district = Some((r, Vec3::new(x, col.height, z)));
            }
            // Every 1 m of the band (sparse in x and z: every 4th column).
            if i % 4 == 0 && k % 4 == 0 {
                let mut d = 0.0;
                while d <= p.floor_m {
                    band += 1;
                    air += u64::from(g.cave_air(Vec3::new(x, col.height - d, z)) < 0.0);
                    d += 1.0;
                }
            }
            if g.cave_air(Vec3::new(x, col.height - 0.75, z)) < 0.0 {
                open += 1;
                if best.is_none_or(|(d, _)| r < d) {
                    best = Some((r, Vec3::new(x, col.height, z)));
                }
            }
        }
    }
    println!(
        "seed {seed}: land columns {land}; with caves {:.1} %; loaded down to the cave floor {:.1} %; open at the top {:.2} % of cave columns",
        100.0 * caves as f64 / land as f64,
        100.0 * near as f64 / land as f64,
        100.0 * open as f64 / caves.max(1) as f64
    );
    println!(
        "cave band air: {:.1} % of {band} samples",
        100.0 * air as f64 / band.max(1) as f64
    );
    if let Some((r, at)) = best {
        println!(
            "nearest entrance to spawn: {r:.0} m, at ({:.0}, {:.1}, {:.0})",
            at.x, at.y, at.z
        );
    }
    let Some((r, at)) = district else {
        println!("no full-strength cave district in range");
        return;
    };
    println!(
        "nearest full-strength district column: {r:.0} m, at ({:.0}, {:.0})",
        at.x, at.z
    );
    let (cx, cz) = ((at.x / 16.0).floor() as i64, (at.z / 16.0).floor() as i64);
    // A column over a tunnel: cave air 5 m down.
    let mut over = None;
    'find: for k in -40..40 {
        for i in -40..40 {
            let (x, z) = (at.x + i as f32 * 2.0, at.z + k as f32 * 2.0);
            let h = g.column(x, z).height;
            if g.cave_strength(x, z) >= 1.0 && g.cave_air(Vec3::new(x, h - 5.0, z)) < -0.5 {
                over = Some((x, z));
                break 'find;
            }
        }
    }
    if let Some((x, z)) = over {
        println!("digs over a tunnel at ({x:.0}, {z:.0}):");
        println!("| Dig | Version | Apply (ms) | Island check (ms) | Islands |");
        println!("| --- | --- | --- | --- | --- |");
        for (what, depth, r) in [
            ("shovel, r = 1 m", 0.0, 1.0),
            ("into the tunnel, r = 4 m", 3.0, 4.0),
            ("crater, r = 8 m", 0.0, 8.0),
        ] {
            for (name, generator) in [("1", &v1), ("2", &g)] {
                let (a, d, n) = dig(generator, x, z, depth, r);
                println!("| {what} | {name} | {a:.3} | {d:.3} | {n} |");
            }
        }
    }
    for (name, generator) in [("version 1", &v1), ("version 2", &g)] {
        let (med, p95, n) = chunk_times(generator, cx, cz);
        let focus = WorldPos::new(I64Vec3::ZERO, at);
        println!(
            "{name}: {n} LOD 0 chunks in 256 m, gen median {med:.3} ms, p95 {p95:.3} ms; residency wants {} chunks",
            wanted(generator, focus)
        );
    }
}
