//! Resident terrain memory against the residency cap (FATE-28), as JSON.
//!
//! ```text
//! cargo run --release -p fate-world --example residency_memory -- [--out mem.json] [seeds...]
//! ```
//!
//! For each seed: the chunks the game's rings (256/512/1,024 m) want around
//! spawn with no cap, how many are uniform (no surface), and the memory per
//! chunk for samples (measured), render meshes (measured by meshing every
//! wanted chunk; GPU bytes for 32-byte vertices and 4-byte indices) and
//! colliders (estimated from triangle counts; see the docs). Then the total
//! memory at caps from 1,000 to 5,000 chunks.

use fate_core::JobPool;
use fate_world::mesher::{MeshInput, MeshOptions, surface_nets};
use fate_world::voxel::SAMPLE_COUNT;
use fate_world::worldgen::Generator;
use fate_world::{Residency, ResidencyConfig, WorldData};

/// Bytes a Rapier trimesh collider takes per triangle: 12 bytes of indices,
/// about 6 bytes of shared vertices, and BVH nodes (about two per triangle,
/// 32 bytes each). An estimate; Rapier does not report its memory.
const COLLIDER_BYTES_PER_TRIANGLE: f64 = 12.0 + 6.0 + 64.0;
/// Colliders only exist within 48 m of dynamic bodies: about 60 chunks for
/// one vehicle, 200 for a busy scene.
const COLLIDER_CHUNKS: f64 = 200.0;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let seeds: Vec<u64> = args.iter().filter_map(|a| a.parse().ok()).collect();
    let seeds = if seeds.is_empty() {
        vec![1, 2, 3]
    } else {
        seeds
    };
    let chunk_bytes = (2 * SAMPLE_COUNT + 2 * 16 + 4) as f64; // two boxed arrays, their pointers, version
    let mut rows = Vec::new();
    for seed in seeds {
        let g = Generator::new(seed);
        let mut w = WorldData::new(seed, Box::new(g.clone()));
        let mut r = Residency::new(ResidencyConfig {
            cap: usize::MAX,
            loads_per_update: usize::MAX,
            ..Default::default()
        });
        r.update(&mut w, g.spawn());
        let wanted = r.wanted().to_vec();
        let uniform = wanted
            .iter()
            .filter(|c| w.chunk(**c).is_some_and(|ch| ch.is_uniform()))
            .count();
        let inputs: Vec<MeshInput> = wanted
            .iter()
            .filter_map(|c| MeshInput::gather(&w, *c))
            .collect();
        let stats: Vec<(usize, usize)> = JobPool::global().map(inputs, |i| {
            let m = surface_nets(&i, MeshOptions::default());
            (m.vertex_count(), m.triangle_count())
        });
        let mesh_bytes: f64 = stats
            .iter()
            .map(|(v, t)| (*v * 32 + *t * 12) as f64)
            .sum::<f64>()
            / wanted.len() as f64;
        let lod0_tris = stats
            .iter()
            .zip(&wanted)
            .filter(|(_, c)| c.lod == 0)
            .map(|((_, t), _)| *t as f64);
        let (n0, sum0): (f64, f64) = lod0_tris.fold((0.0, 0.0), |(n, s), t| (n + 1.0, s + t));
        let collider_bytes = sum0 / n0.max(1.0) * COLLIDER_BYTES_PER_TRIANGLE;
        rows.push(format!(
            "{{\"seed\": {seed}, \"wanted\": {}, \"uniform\": {uniform}, \"chunk_kb\": {:.1}, \"mesh_kb\": {:.1}, \"collider_kb\": {:.1}, \"collider_chunks\": {COLLIDER_CHUNKS}}}",
            wanted.len(),
            chunk_bytes / 1024.0,
            mesh_bytes / 1024.0,
            collider_bytes / 1024.0
        ));
    }
    let json = format!("{{\"rows\": [{}]}}", rows.join(", "));
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
