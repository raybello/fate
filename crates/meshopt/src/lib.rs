//! Mesh optimisation for Fate's asset import flow (FATE-127): the concepts of
//! [meshoptimizer](https://github.com/zeux/meshoptimizer), reimplemented in
//! Rust with no library dependency (owner decision, 2026-12-27).
//!
//! Every function works on one indexed triangle list (`u32` indices into a
//! vertex array) and never merges meshes, so the import flow runs it per
//! glTF node and the moving-parts split survives. The usual order is:
//!
//! 1. [`remap::generate_vertex_remap`] then [`remap::remap_index_buffer`] /
//!    [`remap::remap_vertex_buffer`]: drop duplicate vertices;
//! 2. [`simplify::simplify`]: cut triangles to a budget, keeping borders,
//!    UV seams and the attribute look;
//! 3. [`vcache::optimize_vertex_cache`]: order triangles for the
//!    post-transform vertex cache;
//! 4. [`overdraw::optimize_overdraw`]: reorder clusters of that order so
//!    outer surfaces draw first, within a cache-cost threshold;
//! 5. [`vfetch::optimize_vertex_fetch_remap`]: order vertices by first use;
//! 6. [`quantize`]: compact normals and UVs for `KHR_mesh_quantization`;
//! 7. [`lod::simplify_chain`]: coarser index lists for far away.
//!
//! The analysers ([`vcache::analyze_vertex_cache`],
//! [`overdraw::analyze_overdraw`], [`vfetch::analyze_vertex_fetch`]) give the
//! numbers the asset review reports before and after.
//!
//! Everything is deterministic: the same input gives the same output on
//! every platform (no hashing with random state, no parallelism).

pub mod lod;
pub mod overdraw;
pub mod quantize;
pub mod remap;
pub mod simplify;
pub mod vcache;
pub mod vfetch;

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on (none).
/// Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[];

/// Index count of a triangle list, checked: a multiple of three.
pub(crate) fn triangles(indices: &[u32]) -> usize {
    assert!(
        indices.len().is_multiple_of(3),
        "index count {} is not a multiple of 3",
        indices.len()
    );
    indices.len() / 3
}

#[cfg(test)]
pub(crate) mod testmesh {
    //! Meshes for the tests.

    /// A `n` × `n` grid of quads on the XZ plane, `(n + 1)²` vertices,
    /// rows in order (a poor order for the vertex cache).
    pub fn grid(n: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
        let mut pos = Vec::new();
        for z in 0..=n {
            for x in 0..=n {
                pos.push([x as f32, 0.0, z as f32]);
            }
        }
        let mut idx = Vec::new();
        let w = n + 1;
        for z in 0..n {
            for x in 0..n {
                let a = z * w + x;
                let (b, c, d) = (a + 1, a + w, a + w + 1);
                idx.extend([a, c, b, b, c, d]);
            }
        }
        (pos, idx)
    }

    /// A UV sphere of radius 1 with `rings` × `segs` quads, sharing
    /// vertices (poles repeated per segment).
    pub fn sphere(rings: u32, segs: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
        let mut pos = Vec::new();
        for r in 0..=rings {
            let t = std::f32::consts::PI * r as f32 / rings as f32;
            for s in 0..segs {
                let p = std::f32::consts::TAU * s as f32 / segs as f32;
                pos.push([t.sin() * p.cos(), t.cos(), t.sin() * p.sin()]);
            }
        }
        let mut idx = Vec::new();
        for r in 0..rings {
            for s in 0..segs {
                let a = r * segs + s;
                let b = r * segs + (s + 1) % segs;
                let c = a + segs;
                let d = b + segs;
                if r > 0 {
                    idx.extend([a, b, c]);
                }
                if r + 1 < rings {
                    idx.extend([b, d, c]);
                }
            }
        }
        (pos, idx)
    }

    /// The triangles of `idx` as sorted, rotation-independent keys.
    pub fn tri_set(idx: &[u32]) -> Vec<[u32; 3]> {
        let mut v: Vec<[u32; 3]> = idx
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                // Keep the winding: rotate so the smallest index is first.
                let m = (0..3).min_by_key(|&i| t[i]).expect("three");
                [t[m], t[(m + 1) % 3], t[(m + 2) % 3]]
            })
            .collect();
        v.sort_unstable();
        v
    }
}
