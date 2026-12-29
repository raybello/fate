//! FATE-137 water numbers for the CI perf budgets, as JSON.
//!
//! ```text
//! cargo run --release -p fate-world --example water_bench -- [--out water.json]
//! ```
//!
//! Around the ford (seed 1), over every chunk the residency manager wants
//! with the client's rings:
//!
//! - `water_mesh_ms`: median time to build one chunk's water mesh from its
//!   grid, on one thread (the mesh job's extra work), and
//!   `water_mesh_max_ms` the slowest;
//! - `water_draws`: the chunks that hold water, so an upper bound on the
//!   water draw calls in a frame (the client culls to the view as well).

use std::time::Instant;

use fate_core::JobPool;
use fate_world::worldgen::Generator;
use fate_world::{ChunkSource, Residency, ResidencyConfig, WorldData};

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let seed = 1;
    let g = Generator::new(seed);
    let w = WorldData::new(seed, Box::new(g.clone()));
    let r = Residency::new(ResidencyConfig {
        cap: usize::MAX,
        loads_per_update: usize::MAX,
        ..Default::default()
    });
    let wanted = r.wanted_set(&w, g.ford());
    let chunks = JobPool::global().map(wanted.clone(), |c| (c, g.chunk(c)));
    let mut ms = Vec::new();
    let mut triangles = 0usize;
    for (c, chunk) in &chunks {
        let Some(grid) = chunk.water.as_deref() else {
            continue;
        };
        // Best of three, so one preempted run does not count.
        let mut best = f64::MAX;
        let mut mesh = None;
        for _ in 0..3 {
            let s = Instant::now();
            mesh = fate_world::water::mesh(grid, *c);
            best = best.min(s.elapsed().as_secs_f64() * 1e3);
        }
        if let Some(m) = mesh {
            triangles += m.indices.len() / 3;
            ms.push(best);
        }
    }
    assert!(!ms.is_empty(), "no water around the ford");
    ms.sort_by(f64::total_cmp);
    let med = ms[ms.len() / 2];
    let max = ms[ms.len() - 1];
    let json = format!(
        "{{\"water_mesh_ms\": {med:.4}, \"water_mesh_max_ms\": {max:.4}, \"water_draws\": {}, \"water_triangles\": {triangles}, \"chunks\": {}, \"platform\": \"{}-{}\"}}",
        ms.len(),
        chunks.len(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
