//! FATE-26 terrain numbers against the 06b budgets, as one JSON object.
//!
//! ```text
//! cargo run --release -p fate-world --example terrain_bench
//! ```
//!
//! - `apply_1m_ms`: median time of a 1 m sphere Remove on a loaded region
//!   (budget 0.2 ms).
//! - `generate_ms`: median time to generate one test-terrain chunk.
//! - `save_bytes`: encoded size of every surface chunk in a 16 × 16 area
//!   (budget 8 KB for typical terrain).

use std::time::Instant;

use fate_core::{Vec3, WorldPos};
use fate_world::source::TestTerrain;
use fate_world::voxel::I64Vec3;
use fate_world::{ChunkCoord, ChunkSource, Edit, EditOp, Material, WorldData, serial};

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    let t = TestTerrain::new(1);
    let mut w = WorldData::new(1, Box::new(t));
    let mut gen_ms = Vec::new();
    for z in -8..8 {
        for x in -8..8 {
            let (lo, hi) = t.surface_layers(x, z, 0);
            for y in lo..=hi {
                let c = ChunkCoord::new(x, y, z);
                let s = Instant::now();
                let chunk = w.build(c);
                gen_ms.push(s.elapsed().as_secs_f64() * 1e3);
                w.insert(c, chunk);
            }
        }
    }
    let mut apply_ms = Vec::new();
    for i in 0..400 {
        let x = (i % 20) as f32 * 3.1 - 30.0;
        let z = (i / 20) as f32 * 2.7 - 27.0;
        let y = t.height(x, z);
        let e = Edit::sphere(
            WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z)),
            1.0,
            EditOp::Remove,
            Material::Air,
        );
        let s = Instant::now();
        let _ = w.apply(&e);
        apply_ms.push(s.elapsed().as_secs_f64() * 1e3);
    }
    let mut sizes: Vec<usize> = w
        .chunks()
        .filter(|(_, c)| !c.is_uniform())
        .map(|(c, ch)| serial::encode(*c, ch).len())
        .collect();
    sizes.sort();
    let mean = sizes.iter().sum::<usize>() as f64 / sizes.len() as f64;
    println!(
        "{{\"chunks\": {}, \"generate_ms\": {:.3}, \"apply_1m_ms\": {:.4}, \"apply_1m_p99_ms\": {:.4}, \"save_bytes_mean\": {:.0}, \"save_bytes_p50\": {}, \"save_bytes_max\": {}, \"save_bytes\": {:?}}}",
        w.loaded(),
        median(gen_ms),
        median(apply_ms.clone()),
        {
            let mut a = apply_ms;
            a.sort_by(f64::total_cmp);
            a[a.len() * 99 / 100]
        },
        mean,
        sizes[sizes.len() / 2],
        sizes[sizes.len() - 1],
        sizes
    );
}
