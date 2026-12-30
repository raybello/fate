//! Vertex order for the pre-transform fetch: vertices in the order the
//! triangles first use them, so the GPU reads the vertex buffer mostly
//! front to back and each memory line it loads serves several vertices.
//! Run it after the triangle order is final.

use crate::remap::UNUSED;

/// The remap table that puts vertices in first-use order (vertices no
/// triangle uses get [`UNUSED`]), and the number kept. Apply it with
/// [`crate::remap::remap_index_buffer`] and
/// [`crate::remap::remap_vertex_buffer`].
pub fn optimize_vertex_fetch_remap(indices: &[u32], vertex_count: usize) -> (Vec<u32>, usize) {
    let mut remap = vec![UNUSED; vertex_count];
    let mut next = 0u32;
    for &i in indices {
        let r = &mut remap[i as usize];
        if *r == UNUSED {
            *r = next;
            next += 1;
        }
    }
    (remap, next as usize)
}

/// Memory traffic of the vertex fetch.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FetchStats {
    /// Bytes read, in whole memory lines.
    pub bytes_fetched: u64,
    /// Bytes read over the bytes of the vertices used (1.0 is the best).
    pub overfetch: f32,
}

/// The fetch traffic of `indices` over vertices `stride` bytes apart, with
/// 64-byte lines in a small fully associative LRU (16 lines), as a GPU's
/// vertex fetch cache roughly behaves.
pub fn analyze_vertex_fetch(indices: &[u32], vertex_count: usize, stride: usize) -> FetchStats {
    const LINE: usize = 64;
    const LINES: usize = 16;
    let mut lru: Vec<usize> = Vec::with_capacity(LINES);
    let mut fetched = 0u64;
    let mut used = vec![false; vertex_count];
    for &i in indices {
        let v = i as usize;
        used[v] = true;
        let (a, b) = (v * stride / LINE, (v * stride + stride - 1) / LINE);
        for line in a..=b {
            if let Some(k) = lru.iter().position(|&l| l == line) {
                lru.remove(k);
            } else {
                fetched += LINE as u64;
                if lru.len() == LINES {
                    lru.pop();
                }
            }
            lru.insert(0, line);
        }
    }
    let need = (used.iter().filter(|u| **u).count() * stride).max(1) as u64;
    FetchStats {
        bytes_fetched: fetched,
        overfetch: fetched as f32 / need as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remap::{remap_index_buffer, remap_vertex_buffer};
    use crate::testmesh::sphere;

    #[test]
    fn first_use_order_and_unused_vertices_dropped() {
        let idx = [3, 1, 0, 0, 1, 4];
        let (remap, n) = optimize_vertex_fetch_remap(&idx, 6);
        assert_eq!(n, 4);
        assert_eq!(remap, vec![2, 1, UNUSED, 0, 3, UNUSED]);
        assert_eq!(remap_index_buffer(&idx, &remap), vec![0, 1, 2, 2, 1, 3]);
    }

    #[test]
    fn reordering_cuts_the_overfetch_of_a_scattered_buffer() {
        let (p, i) = sphere(24, 32);
        // Scatter the vertices: reverse-interleave them.
        let n = p.len() as u32;
        let scatter: Vec<u32> = (0..n).map(|v| (v * 97) % n).collect();
        assert_eq!(
            {
                let mut s = scatter.clone();
                s.sort_unstable();
                s
            },
            (0..n).collect::<Vec<_>>(),
            "97 is coprime with the vertex count"
        );
        // The flow orders triangles for the vertex cache first.
        let scattered =
            crate::vcache::optimize_vertex_cache(&remap_index_buffer(&i, &scatter), p.len());
        let stride = 12;
        let before = analyze_vertex_fetch(&scattered, p.len(), stride);
        let (remap, k) = optimize_vertex_fetch_remap(&scattered, p.len());
        let after_idx = remap_index_buffer(&scattered, &remap);
        let after = analyze_vertex_fetch(&after_idx, k, stride);
        assert!(
            after.overfetch < before.overfetch,
            "{after:?} vs {before:?}"
        );
        // Scattered, nearly every vertex costs its own line; in order, the
        // lines are shared.
        assert!(
            after.overfetch < before.overfetch * 0.75,
            "{after:?} vs {before:?}"
        );
        // The vertices follow the indices.
        let pv: Vec<[f32; 3]> =
            scatter
                .iter()
                .enumerate()
                .fold(vec![[0.0; 3]; p.len()], |mut acc, (old, &new)| {
                    acc[new as usize] = p[old];
                    acc
                });
        let moved = remap_vertex_buffer(&pv, k, &remap);
        for (a, b) in scattered.iter().zip(&after_idx) {
            assert_eq!(pv[*a as usize], moved[*b as usize]);
        }
    }
}
