//! FATE-27 meshing benchmark: surface nets on one core.
//!
//! ```text
//! cargo bench -p fate-world --bench mesh -- [--out mesh.json]
//! ```
//!
//! Loads the surface chunks of a 128 m square of test terrain (with a few
//! craters), then meshes every surface chunk 9 times on the calling thread.
//! Reports the median time per chunk, then the median, p95 and max over the
//! chunks, and the triangle counts. `fate-tools perf-check --mesh-ms` checks
//! `mesh_lod0_ms` (the median) against `[world] mesh_lod0_ms` in
//! `perf-budgets.toml` (06b §6: 1.0 ms native).

use std::time::Instant;

use fate_core::{Vec3, WorldPos};
use fate_world::mesher::{MeshInput, MeshOptions, surface_nets};
use fate_world::source::TestTerrain;
use fate_world::voxel::I64Vec3;
use fate_world::{ChunkCoord, ChunkSource, Edit, EditOp, Material, WorldData};

fn pct(v: &[f64], p: f64) -> f64 {
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn main() {
    let mut out = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--out" {
            out = args.next();
        }
    }
    let t = TestTerrain::new(1);
    let mut w = WorldData::new(1, Box::new(t));
    for z in -5..5 {
        for x in -5..5 {
            let (lo, hi) = t.surface_layers(x, z, 0);
            for y in lo..=hi {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
    for k in 0..12 {
        let (x, z) = (k as f32 * 9.0 - 50.0, k as f32 * -7.0 + 40.0);
        let p = WorldPos::new(I64Vec3::ZERO, Vec3::new(x, t.height(x, z), z));
        w.apply(&Edit::sphere(p, 3.0, EditOp::Remove, Material::Air));
    }
    let inputs: Vec<MeshInput> = w
        .chunks()
        .filter(|(c, ch)| !ch.is_uniform() && (-4..4).contains(&c.x) && (-4..4).contains(&c.z))
        .filter_map(|(c, _)| MeshInput::gather(&w, *c))
        .collect();
    let mut per_chunk = Vec::new();
    let mut tris = Vec::new();
    for input in &inputs {
        let mut reps: Vec<f64> = (0..9)
            .map(|_| {
                let s = Instant::now();
                let m = surface_nets(std::hint::black_box(input), MeshOptions::default());
                let ms = s.elapsed().as_secs_f64() * 1e3;
                std::hint::black_box(m);
                ms
            })
            .collect();
        reps.sort_by(f64::total_cmp);
        per_chunk.push(reps[4]);
        tris.push(surface_nets(input, MeshOptions::default()).triangle_count());
    }
    per_chunk.sort_by(f64::total_cmp);
    tris.sort();
    let json = format!(
        "{{\"chunks\": {}, \"mesh_lod0_ms\": {:.4}, \"mesh_lod0_p95_ms\": {:.4}, \"mesh_lod0_max_ms\": {:.4}, \"tris_median\": {}, \"tris_max\": {}, \"platform\": \"{}-{}\"}}",
        per_chunk.len(),
        pct(&per_chunk, 0.5),
        pct(&per_chunk, 0.95),
        pct(&per_chunk, 1.0),
        tris[tris.len() / 2],
        tris[tris.len() - 1],
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(path) = out {
        std::fs::write(path, json + "\n").expect("write --out");
    }
}
