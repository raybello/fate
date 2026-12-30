//! What `WorldData::sample_exact` costs (FATE-128), as JSON: a query whose
//! LOD 0 chunk is not loaded builds it (the generator plus edits), the worst
//! case; the next query in it hits the cache. Native, and wasm32 under Node
//! WASI:
//!
//! ```text
//! cargo run --release -p fate-world --example sample_exact_bench -- [--out f.json]
//! cargo build --release -p fate-world --example sample_exact_bench --target wasm32-wasip1
//! node crates/tools/scripts/run_wasi.mjs target/wasm32-wasip1/release/examples/sample_exact_bench.wasm out -- --out /out/f.json
//! ```
//!
//! The probes are on the ground in the first full-strength cave district
//! east of spawn (seed 1), where a chunk costs the most to generate, each in
//! a different LOD 0 chunk, on an empty world.

use std::time::Instant;

use fate_core::{Vec3, WorldPos};
use fate_world::WorldData;
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::Generator;

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let g = Generator::new(1);
    let mut x = 0.0f32;
    while g.cave_strength(x, 8.0) < 1.0 {
        x += 16.0;
    }
    let w = WorldData::new(1, Box::new(g.clone()));
    let (mut miss, mut hit) = (Vec::new(), Vec::new());
    for i in 0..48 {
        let (px, pz) = (x + (i % 8) as f32 * 16.0 + 3.0, 8.0 + (i / 8) as f32 * 16.0);
        let p = WorldPos::new(I64Vec3::ZERO, Vec3::new(px, g.column(px, pz).height, pz));
        let t = Instant::now();
        std::hint::black_box(w.sample_exact(p));
        miss.push(t.elapsed().as_secs_f64() * 1e3);
        let t = Instant::now();
        std::hint::black_box(w.sample_exact(p));
        hit.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let stat = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[v.len() * 95 / 100], v[v.len() - 1])
    };
    let (m50, m95, mmax) = stat(&mut miss);
    let (h50, _, hmax) = stat(&mut hit);
    let json = format!(
        "{{\"miss_median_ms\": {m50:.3}, \"miss_p95_ms\": {m95:.3}, \"miss_max_ms\": {mmax:.3}, \"hit_median_ms\": {h50:.4}, \"hit_max_ms\": {hmax:.4}, \"platform\": \"{}-{}\"}}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
