//! Native run of the FATE-18 benchmarks, for comparison with the browser.
//!
//! ```text
//! cargo run --release -p fate-world --example threads_bench -- [threads]
//! ```
//!
//! Meshes the 64 benchmark chunks on one thread and on a rayon pool of
//! `threads` workers (default 6, the browser cap), then runs the SIMD kernel,
//! and prints one JSON object.

use std::time::Instant;

use fate_core::JobPool;
use fate_world::bench::{mesh_pool, mesh_single, simd_kernel};
use fate_world::sdf::SyntheticTerrain;

fn median_ms(reps: usize, mut f: impl FnMut()) -> f64 {
    let mut v: Vec<f64> = (0..reps)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    v.sort_by(f64::total_cmp);
    v[reps / 2]
}

fn main() {
    let threads: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build_global()
        .expect("global pool");
    let t = SyntheticTerrain::default();
    let pool = JobPool::global();
    let totals = mesh_single(t);
    assert_eq!(totals, mesh_pool(&pool, t));
    let single = median_ms(5, || {
        mesh_single(t);
    });
    let pooled = median_ms(5, || {
        mesh_pool(&pool, t);
    });
    let mut sink = 0.0;
    let simd = median_ms(5, || sink += simd_kernel(400));
    println!(
        "{{\"target\":\"native-{}\",\"threads\":{threads},\"mesh_single_ms\":{single:.2},\"mesh_pool_ms\":{pooled:.2},\"speedup\":{:.2},\"simd_kernel_ms\":{simd:.2},\"triangles\":{},\"checksum\":{sink:.3}}}",
        std::env::consts::ARCH,
        single / pooled,
        totals.triangles
    );
}
