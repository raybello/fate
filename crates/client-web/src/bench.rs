//! FATE-18 benchmark entry points for `threads.html` (see
//! `docs/architecture/threading.md`). Every build exports them: the
//! single-threaded builds run the pool benchmark inline, the threaded build
//! on the wasm-bindgen-rayon worker pool. Results are JSON strings.

use fate_core::JobPool;
use fate_core::jobs::THREADED;
use fate_world::bench::{mesh_pool, mesh_single, simd_kernel};
use fate_world::sdf::SyntheticTerrain;
use wasm_bindgen::prelude::*;

/// `performance.now()` in a window or a worker.
fn now_ms() -> f64 {
    let perf = js_sys::Reflect::get(&js_sys::global(), &"performance".into())
        .expect("performance exists in windows and workers");
    let now: js_sys::Function = js_sys::Reflect::get(&perf, &"now".into())
        .expect("performance.now")
        .unchecked_into();
    now.call0(&perf)
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
}

fn timed(reps: u32, mut f: impl FnMut()) -> (f64, Vec<f64>) {
    let mut all: Vec<f64> = (0..reps.max(1))
        .map(|_| {
            let t = now_ms();
            f();
            now_ms() - t
        })
        .collect();
    let mut sorted = all.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[sorted.len() / 2];
    all.iter_mut()
        .for_each(|v| *v = (*v * 100.0).round() / 100.0);
    (median, all)
}

/// Compile-time facts only: whether this module is threaded and has atomics
/// and SIMD128. Safe to call before `initThreadPool`.
#[wasm_bindgen]
pub fn bench_build() -> String {
    format!(
        "{{\"threaded\":{THREADED},\"atomics\":{},\"simd128\":{}}}",
        cfg!(target_feature = "atomics"),
        cfg!(target_feature = "simd128"),
    )
}

/// [`bench_build`] plus the job pool's thread count. Asking rayon for its
/// thread count creates its global pool, so in the threaded build call this
/// only after `initThreadPool`.
#[wasm_bindgen]
pub fn bench_info() -> String {
    format!(
        "{{\"threaded\":{THREADED},\"atomics\":{},\"simd128\":{},\"threads\":{}}}",
        cfg!(target_feature = "atomics"),
        cfg!(target_feature = "simd128"),
        JobPool::global().threads()
    )
}

/// Generates and meshes the 64 benchmark chunks `reps` times, on the calling
/// thread or on the job pool, and reports the median.
#[wasm_bindgen]
pub fn bench_mesh(pool: bool, reps: u32) -> String {
    let t = SyntheticTerrain::default();
    let jobs = JobPool::global();
    let mut tris = 0;
    let (median, all) = timed(reps, || {
        tris = if pool {
            mesh_pool(&jobs, t).triangles
        } else {
            mesh_single(t).triangles
        };
    });
    format!("{{\"median_ms\":{median:.2},\"runs_ms\":{all:?},\"triangles\":{tris}}}")
}

/// Runs the SIMD kernel for `n` rounds, `reps` times, and reports the median.
#[wasm_bindgen]
pub fn bench_simd(n: u32, reps: u32) -> String {
    let mut sum = 0.0;
    let (median, all) = timed(reps, || sum += simd_kernel(n));
    format!("{{\"median_ms\":{median:.2},\"runs_ms\":{all:?},\"checksum\":{sum:.3}}}")
}
