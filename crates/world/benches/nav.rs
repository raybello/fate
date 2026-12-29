//! FATE-126 navmesh build benchmark, on one core.
//!
//! ```text
//! cargo bench -p fate-world --bench nav -- [--out nav.json]
//! ```
//!
//! Builds the 64 tiles of a 128 m square of test terrain with 12 craters,
//! and the 25 tiles around seed 1's nearest cave district, 5 times each.
//! A tile's time is the median of its 5 runs, gathering the samples
//! included. Checked against `[world]` in `perf-budgets.toml`:
//! `nav_build_ms` is the median over the tiles, `nav_build_max_ms` the
//! slowest tile. CI also runs it as wasm32-wasip1 (`*_wasm_ms`).

use std::time::Instant;

use fate_core::{Vec3, WorldPos};
use fate_world::nav::{self, TileCoord, TileInput};
use fate_world::source::TestTerrain;
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::Generator;
use fate_world::{ChunkCoord, Edit, EditOp, Material, WorldData};

fn load(w: &mut WorldData, x: std::ops::Range<i64>, z: std::ops::Range<i64>) {
    for z in z {
        for x in x.clone() {
            let (lo, hi) = w.source().deep_layers(x, z, 0);
            for y in lo..=hi {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
}

/// Times and polygon counts of the tiles, sorted.
fn time(w: &WorldData, tiles: impl Iterator<Item = TileCoord>) -> (Vec<f64>, Vec<usize>) {
    let cfg = nav::config();
    let (mut ms, mut polys) = (Vec::new(), Vec::new());
    for c in tiles {
        let mut n = 0;
        let mut reps: Vec<f64> = (0..5)
            .map(|_| {
                let s = Instant::now();
                let i = TileInput::gather(std::hint::black_box(w), c, cfg).expect("loaded");
                let t = nav::build_tile(&i, cfg);
                let ms = s.elapsed().as_secs_f64() * 1e3;
                n = std::hint::black_box(t).polys.len();
                ms
            })
            .collect();
        reps.sort_by(f64::total_cmp);
        ms.push(reps[2]);
        polys.push(n);
    }
    ms.sort_by(f64::total_cmp);
    polys.sort();
    (ms, polys)
}

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let hills = TestTerrain::new(1);
    let mut w = WorldData::new(1, Box::new(hills));
    load(&mut w, -5..5, -5..5);
    for k in 0..12 {
        let (x, z) = (k as f32 * 9.0 - 50.0, k as f32 * -7.0 + 40.0);
        let p = WorldPos::new(I64Vec3::ZERO, Vec3::new(x, hills.height(x, z), z));
        w.apply(&Edit::sphere(p, 3.0, EditOp::Remove, Material::Air));
    }
    let square = |x: i64, z: i64, r: i64, n: i64| {
        (z - r..z - r + n).flat_map(move |z| (x - r..x - r + n).map(move |x| TileCoord::new(x, z)))
    };
    let (mut ms, polys) = time(&w, square(0, 0, 4, 8));

    let g = Generator::new(1);
    let (cx, cz) = (-60..=60i64)
        .flat_map(|z| (-60..=60i64).map(move |x| (x, z)))
        .filter(|&(x, z)| {
            let (px, pz) = (x as f32 * 16.0, z as f32 * 16.0);
            g.cave_strength(px, pz) >= 1.0 && g.column(px, pz).height > g.params().sea_level_m + 2.0
        })
        .min_by_key(|(x, z)| x * x + z * z)
        .expect("a cave district");
    let mut w = WorldData::new(1, Box::new(g));
    load(&mut w, cx - 3..cx + 4, cz - 3..cz + 4);
    let (caves, cave_polys) = time(&w, square(cx, cz, 2, 5));

    let mid = |v: &[f64]| v[v.len() / 2];
    let (hills_ms, caves_ms) = (mid(&ms), mid(&caves));
    ms.extend(caves);
    ms.sort_by(f64::total_cmp);
    let json = format!(
        "{{\"tiles\": {}, \"nav_build_ms\": {:.4}, \"nav_build_max_ms\": {:.4}, \"hills_ms\": {hills_ms:.4}, \"caves_ms\": {caves_ms:.4}, \"polys_hills\": {}, \"polys_caves\": {}, \"platform\": \"{}-{}\"}}",
        ms.len(),
        mid(&ms),
        ms[ms.len() - 1],
        polys[polys.len() / 2],
        cave_polys[cave_polys.len() / 2],
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
