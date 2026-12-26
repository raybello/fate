//! The FATE-18 benchmarks, shared by the browser spike page and the native
//! example (`cargo run --release -p fate-world --example threads_bench`).
//!
//! - **Meshing**: generate and mesh the 64 [`benchmark_chunks`] of the
//!   synthetic terrain, either on the calling thread or on the [`JobPool`].
//! - **SIMD**: an affine transform and a reduction over `f32` arrays, which
//!   LLVM auto-vectorises into SIMD128 instructions when the build enables
//!   them.

use fate_core::JobPool;

use crate::sdf::{ChunkCoord, ChunkSamples, SyntheticTerrain, benchmark_chunks};
use crate::surface_nets::surface_nets;

/// What one meshing run produced, to check that both modes agree.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct MeshTotals {
    /// Chunks meshed.
    pub chunks: u32,
    /// Vertices over all chunks.
    pub vertices: u64,
    /// Triangles over all chunks.
    pub triangles: u64,
}

fn mesh_one(t: SyntheticTerrain, c: ChunkCoord) -> (u64, u64) {
    let m = surface_nets(&ChunkSamples::sample(c, &|p| t.distance(p)));
    (m.vertex_count() as u64, m.triangle_count() as u64)
}

fn totals(per_chunk: impl Iterator<Item = (u64, u64)>) -> MeshTotals {
    per_chunk.fold(MeshTotals::default(), |acc, (v, t)| MeshTotals {
        chunks: acc.chunks + 1,
        vertices: acc.vertices + v,
        triangles: acc.triangles + t,
    })
}

/// Generates and meshes the 64 benchmark chunks on the calling thread.
pub fn mesh_single(t: SyntheticTerrain) -> MeshTotals {
    totals(benchmark_chunks().into_iter().map(|c| mesh_one(t, c)))
}

/// Generates and meshes the 64 benchmark chunks on `pool`, one job per chunk.
pub fn mesh_pool(pool: &JobPool, t: SyntheticTerrain) -> MeshTotals {
    totals(
        pool.map(benchmark_chunks(), move |c| mesh_one(t, c))
            .into_iter(),
    )
}

/// The SIMD micro-benchmark: `rounds` passes of an affine transform plus a
/// dot-product reduction over 16,384 points stored as separate x, y and z
/// arrays. Plain `f32` loops over slices, which LLVM auto-vectorises into
/// SIMD128 when the build enables it. (glam's own SIMD is off workspace-wide,
/// because rapier's `enhanced-determinism` turns on glam's `scalar-math`; see
/// ADR 0003.) Returns a checksum so the work is not optimised away.
pub fn simd_kernel(rounds: u32) -> f32 {
    const N: usize = 16_384;
    let mut x: Vec<f32> = (0..N).map(|i| (i % 97) as f32 * 0.01).collect();
    let mut y: Vec<f32> = (0..N).map(|i| (i % 89) as f32 * 0.02).collect();
    let mut z: Vec<f32> = (0..N).map(|i| (i % 83) as f32 * -0.015).collect();
    let m = [
        0.36f32, 0.48, -0.8, 0.1, -0.8, 0.6, 0.0, -0.2, 0.48, 0.64, 0.6, 0.05,
    ];
    let mut checksum = 0.0f32;
    for _ in 0..rounds {
        for ((x, y), z) in x.iter_mut().zip(y.iter_mut()).zip(z.iter_mut()) {
            let (px, py, pz) = (*x, *y, *z);
            *x = m[0] * px + m[1] * py + m[2] * pz + m[3];
            *y = m[4] * px + m[5] * py + m[6] * pz + m[7];
            *z = m[8] * px + m[9] * py + m[10] * pz + m[11];
        }
        let mut dot = [0.0f32; 8];
        for (i, ((x, y), z)) in x.iter().zip(&y).zip(&z).enumerate() {
            dot[i % 8] += x * x + y * y + z * z;
        }
        checksum += dot.iter().sum::<f32>();
    }
    checksum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_and_single_thread_mesh_the_same() {
        let t = SyntheticTerrain::default();
        let a = mesh_single(t);
        let b = mesh_pool(&JobPool::global(), t);
        assert_eq!(a, b);
        assert_eq!(a.chunks, 64);
        assert!(a.triangles > 50_000, "{a:?}");
    }

    #[test]
    fn simd_kernel_is_finite() {
        assert!(simd_kernel(10).is_finite());
    }
}
