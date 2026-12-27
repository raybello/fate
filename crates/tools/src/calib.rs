//! `fate-tools calibrate`: a fixed compute kernel that measures how fast the
//! machine running the perf job is, so the sim budgets can be checked as if on
//! a reference runner (FATE-37 perf noise). Shared CI runners differ by up to
//! 1.9 times in speed, and that moves every timing together.
//!
//! The kernels are not product code, so they never change with the game:
//! 4,096 particles on springs to scattered neighbours, integrated in `f32`
//! with a square root per spring (a physics step's arithmetic), and integer
//! hashing into a grid with scattered lookups and branches (a broadphase's).
//! Both are deterministic and use only `std`. Each time is the fastest of
//! [`REPEATS`] runs, which drops a run the scheduler interrupted.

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
    (0..BLOCKS).map(|_| block(N, STEPS)).sum()
}

/// A broadphase-like variant: integer hashing into a grid, scattered
/// lookups and branches.
pub fn kernel_grid() -> f32 {
    let cells = 1usize << 16;
    let mut grid = vec![0u32; cells];
    let mut x = 0x9E37_79B9u32;
    let mut hits = 0u64;
    for round in 0..48u32 {
        grid.iter_mut().for_each(|g| *g = 0);
        for i in 0..40_000u32 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let c = (x as usize ^ (i as usize).wrapping_mul(2_654_435_761)) & (cells - 1);
            grid[c] = grid[c].wrapping_add(1);
            for d in [1usize, 255, 256, 257] {
                let n = (c + d) & (cells - 1);
                if grid[n] > round & 3 {
                    hits += u64::from(grid[n]);
                } else {
                    grid[n] ^= i & 7;
                }
            }
        }
    }
    hits as f32
}

/// One block: a fresh system of `n` particles integrated for `steps` steps.
fn block(n: usize, steps: usize) -> f32 {
    let mut pos = vec![[0.0f32; 3]; n];
    let mut vel = vec![[0.0f32; 3]; n];
    // A fixed scatter of neighbours: four springs a particle.
    let mut nb = vec![[0usize; 4]; n];
    for i in 0..n {
        let f = i as f32;
        pos[i] = [f * 0.37 % 13.0, f * 0.61 % 7.0, f * 0.13 % 11.0];
        for (k, n) in nb[i].iter_mut().enumerate() {
            *n = (i * 7919 + k * 104_729 + 1) % pos.len();
        }
    }
    let (k_spring, damping, rest, dt) = (40.0f32, 0.6f32, 1.5f32, 1.0 / 120.0f32);
    for _ in 0..steps {
        for i in 0..n {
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
        for i in 0..n {
            for a in 0..3 {
                pos[i][a] += vel[i][a] * dt;
            }
            // A floor, so the particles stay bounded.
            if pos[i][1] < 0.0 {
                pos[i][1] = 0.0;
                vel[i][1] *= -0.5;
            }
        }
    }
    pos.iter().map(|p| p[0] + p[1] + p[2]).sum()
}

/// The calibration time on this machine, ms: the geometric mean of the two
/// kernels' times, each the fastest of [`REPEATS`] runs. Over 10 CI runners
/// of six CPU models, this tracked the sim step time best (the springs alone
/// or a large-memory variant less well).
pub fn measure_ms() -> Calibration {
    let (springs_ms, springs_sum) = time(kernel);
    let (grid_ms, grid_sum) = time(kernel_grid);
    Calibration {
        ms: (springs_ms * grid_ms).sqrt(),
        springs_ms,
        grid_ms,
        checksum: springs_sum + grid_sum,
    }
}

/// What [`measure_ms`] measured.
#[derive(Clone, Copy, Debug)]
pub struct Calibration {
    /// The calibration time, ms.
    pub ms: f64,
    /// The springs kernel, ms.
    pub springs_ms: f64,
    /// The grid kernel, ms.
    pub grid_ms: f64,
    /// Both kernels' checksums, summed.
    pub checksum: f32,
}

fn time(f: fn() -> f32) -> (f64, f32) {
    let mut best = f64::MAX;
    let mut sum = 0.0;
    for _ in 0..REPEATS {
        let t0 = Instant::now();
        sum = black_box(f());
        best = best.min(t0.elapsed().as_secs_f64() * 1e3);
    }
    (best, sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernels_are_deterministic_and_finite() {
        let k = kernel();
        assert!(k.is_finite(), "{k}");
        assert_eq!(k.to_bits(), kernel().to_bits());
        assert_eq!(kernel_grid().to_bits(), kernel_grid().to_bits());
    }
}
