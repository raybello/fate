//! `fate-tools calibrate`: a fixed compute kernel that measures how fast the
//! machine running the perf job is, so the sim budgets can be checked as if on
//! a reference runner (FATE-37 perf noise). Shared CI runners differ by up to
//! 1.9 times in speed, and that moves every timing together.
//!
//! The kernel is not product code, so it never changes with the game: 4,096
//! particles on springs to scattered neighbours, integrated in `f32` with a
//! square root per spring, like a physics step's mix of arithmetic and
//! scattered memory. It is deterministic and uses only `std`. The time is the
//! fastest of [`REPEATS`] runs, which drops a run the scheduler interrupted.

use std::hint::black_box;
use std::time::Instant;

/// Particles in the kernel.
const N: usize = 4096;
/// Integration steps per block; the system restarts each block, so it stays
/// finite (a long run of it diverges, and NaN arithmetic is slow on some CPUs).
const STEPS: usize = 160;
/// Blocks per run.
const BLOCKS: usize = 16;
/// Runs; the fastest counts.
pub const REPEATS: usize = 5;

/// One run of the kernel; returns a checksum so the work cannot be dropped.
pub fn kernel() -> f32 {
    (0..BLOCKS).map(|_| block()).sum()
}

/// One block: a fresh system integrated for [`STEPS`] steps.
fn block() -> f32 {
    let mut pos = vec![[0.0f32; 3]; N];
    let mut vel = vec![[0.0f32; 3]; N];
    // A fixed scatter of neighbours: four springs a particle.
    let mut nb = vec![[0usize; 4]; N];
    for i in 0..N {
        let f = i as f32;
        pos[i] = [f * 0.37 % 13.0, f * 0.61 % 7.0, f * 0.13 % 11.0];
        for (k, n) in nb[i].iter_mut().enumerate() {
            *n = (i * 7919 + k * 104_729 + 1) % N;
        }
    }
    let (k_spring, damping, rest, dt) = (40.0f32, 0.6f32, 1.5f32, 1.0 / 120.0f32);
    for _ in 0..STEPS {
        for i in 0..N {
            let p = pos[i];
            let mut f = [0.0f32, -9.81, 0.0];
            for &j in &nb[i] {
                let q = pos[j];
                let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-3);
                let s = k_spring * (len - rest) / len;
                f[0] += s * d[0];
                f[1] += s * d[1];
                f[2] += s * d[2];
            }
            let v = &mut vel[i];
            for a in 0..3 {
                v[a] = (v[a] + f[a] * dt) * (1.0 - damping * dt);
            }
        }
        for i in 0..N {
            for a in 0..3 {
                pos[i][a] += vel[i][a] * dt;
            }
            // A floor, so the particles stay bounded.
            if pos[i][1] < 0.0 {
                pos[i][1] = 0.0;
                vel[i][1] = -0.5 * vel[i][1];
            }
        }
    }
    pos.iter().map(|p| p[0] + p[1] + p[2]).sum()
}

/// The kernel's time on this machine, ms: the fastest of [`REPEATS`] runs.
pub fn measure_ms() -> (f64, f32) {
    let mut best = f64::MAX;
    let mut sum = 0.0;
    for _ in 0..REPEATS {
        let t0 = Instant::now();
        sum = black_box(kernel());
        best = best.min(t0.elapsed().as_secs_f64() * 1e3);
    }
    (best, sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_is_deterministic_and_finite() {
        let k = kernel();
        assert!(k.is_finite(), "{k}");
        assert_eq!(k.to_bits(), kernel().to_bits());
    }
}
