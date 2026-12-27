//! FATE-28 generation numbers against the 06b §7 budgets, as JSON.
//!
//! ```text
//! cargo run --release -p fate-world --example worldgen_bench -- [--out gen.json]
//! ```
//!
//! - `gen_chunk_ms`: median time to generate one LOD 0 surface chunk on one
//!   thread (budget 2 ms), over the surface chunks of a 256 m square at spawn.
//! - `spawn_region_s`: time to generate every chunk the residency manager
//!   wants within 512 m of spawn, on the job pool (budget 3 s).

use std::time::Instant;

use fate_core::JobPool;
use fate_world::worldgen::Generator;
use fate_world::{ChunkCoord, ChunkSource, Residency, ResidencyConfig, WorldData};

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let seed = 1;
    let g = Generator::new(seed);
    let mut single = Vec::new();
    for z in -8..8 {
        for x in -8..8 {
            let (lo, hi) = g.surface_layers(x, z, 0);
            for y in lo..=hi {
                let s = Instant::now();
                let c = g.chunk(ChunkCoord::new(x, y, z));
                single.push(s.elapsed().as_secs_f64() * 1e3);
                std::hint::black_box(c);
            }
        }
    }
    single.sort_by(f64::total_cmp);
    let med = single[single.len() / 2];
    let p95 = single[single.len() * 95 / 100];

    // The spawn region: LOD 0 to 256 m, LOD 1 to 512 m.
    let w = WorldData::new(seed, Box::new(g.clone()));
    let r = Residency::new(ResidencyConfig {
        rings: [256.0, 512.0, 512.0],
        cap: usize::MAX,
        loads_per_update: usize::MAX,
        ..Default::default()
    });
    let wanted = r.wanted_set(&w, g.spawn());
    let pool = JobPool::global();
    let s = Instant::now();
    let chunks = pool.map(wanted.clone(), |c| g.chunk(c));
    let region_s = s.elapsed().as_secs_f64();
    let json = format!(
        "{{\"gen_chunk_ms\": {med:.4}, \"gen_chunk_p95_ms\": {p95:.4}, \"surface_chunks\": {}, \"spawn_region_chunks\": {}, \"spawn_region_s\": {region_s:.3}, \"threads\": {}, \"platform\": \"{}-{}\"}}",
        single.len(),
        chunks.len(),
        pool.threads(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
