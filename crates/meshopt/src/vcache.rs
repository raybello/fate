//! Triangle order for the post-transform vertex cache, and its metrics.
//!
//! The GPU keeps the last few transformed vertices; a triangle whose
//! corners are still there costs no vertex shader work. The optimiser is
//! Tom Forsyth's linear-speed greedy method (the one meshoptimizer's
//! `optimizeVertexCache` grew from): each vertex scores by its position in
//! a simulated LRU cache and by how many triangles still need it, and the
//! next triangle is the best-scoring one touching the cache. When none
//! does, it takes the next triangle in input order.
//!
//! The metric is ACMR, the average cache miss ratio: vertex shader runs
//! per triangle with a FIFO cache (0.5 is the best a regular grid can do,
//! 3.0 the worst). ATVR divides the same misses by the vertices used
//! (1.0 is the best: every vertex transformed once).

/// The LRU size the optimiser scores against.
pub const CACHE_SIZE: usize = 16;
/// The FIFO size the analyser simulates (a typical modern GPU's
/// effective reuse window).
pub const ANALYZE_CACHE_SIZE: usize = 16;

const VALENCE_BOOST_SCALE: f32 = 2.0;
const VALENCE_BOOST_POWER: f32 = 0.5;
const CACHE_DECAY_POWER: f32 = 1.5;
const LAST_TRI_SCORE: f32 = 0.75;

/// Forsyth's vertex score: `pos` is the LRU position (`None` outside the
/// cache), `live` the triangles not yet emitted that use the vertex.
fn vertex_score(pos: Option<usize>, live: u32) -> f32 {
    if live == 0 {
        return -1.0;
    }
    let cache = match pos {
        Some(p) if p < 3 => LAST_TRI_SCORE,
        Some(p) => {
            let s = 1.0 - (p - 3) as f32 / (CACHE_SIZE - 3) as f32;
            s.powf(CACHE_DECAY_POWER)
        }
        None => 0.0,
    };
    cache + VALENCE_BOOST_SCALE * (live as f32).powf(-VALENCE_BOOST_POWER)
}

/// `indices` (a triangle list over `vertex_count` vertices) reordered for
/// the vertex cache. The same triangles with the same winding, in a new
/// order.
pub fn optimize_vertex_cache(indices: &[u32], vertex_count: usize) -> Vec<u32> {
    let tris = crate::triangles(indices);
    if tris == 0 {
        return Vec::new();
    }
    // Triangles by vertex (CSR).
    let mut live = vec![0u32; vertex_count];
    for &i in indices {
        live[i as usize] += 1;
    }
    let mut start = vec![0usize; vertex_count + 1];
    for v in 0..vertex_count {
        start[v + 1] = start[v] + live[v] as usize;
    }
    let mut fill = start.clone();
    let mut adj = vec![0u32; indices.len()];
    for (t, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
        for &v in tri {
            adj[fill[v as usize]] = t as u32;
            fill[v as usize] += 1;
        }
    }
    let mut cache_pos: Vec<Option<usize>> = vec![None; vertex_count];
    let mut vscore: Vec<f32> = (0..vertex_count)
        .map(|v| vertex_score(None, live[v]))
        .collect();
    let mut tscore: Vec<f32> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| t.iter().map(|&v| vscore[v as usize]).sum())
        .collect();
    let mut emitted = vec![false; tris];
    // Removed triangles per vertex are moved past `live` in its adjacency
    // slice, so the live ones stay at the front.
    let mut cache: Vec<u32> = Vec::with_capacity(CACHE_SIZE + 3);
    let mut out = Vec::with_capacity(indices.len());
    let mut next_input = 0usize;
    let mut best: Option<usize> = Some(0);
    while out.len() < indices.len() {
        let t = match best {
            Some(t) if !emitted[t] => t,
            _ => {
                while emitted[next_input] {
                    next_input += 1;
                }
                next_input
            }
        };
        emitted[t] = true;
        let tri = [indices[3 * t], indices[3 * t + 1], indices[3 * t + 2]];
        out.extend_from_slice(&tri);
        // Drop the triangle from each corner's live list.
        for &v in &tri {
            let v = v as usize;
            let (s, n) = (start[v], live[v] as usize);
            let slice = &mut adj[s..s + n];
            if let Some(k) = slice.iter().position(|&x| x as usize == t) {
                slice.swap(k, n - 1);
            }
            live[v] -= 1;
        }
        // The corners move to the front of the LRU.
        let mut next: Vec<u32> = tri.to_vec();
        for &v in &cache {
            if !tri.contains(&v) {
                next.push(v);
            }
        }
        let evicted: Vec<u32> = if next.len() > CACHE_SIZE {
            next.split_off(CACHE_SIZE)
        } else {
            Vec::new()
        };
        cache = next;
        for &v in &evicted {
            cache_pos[v as usize] = None;
        }
        for (p, &v) in cache.iter().enumerate() {
            cache_pos[v as usize] = Some(p);
        }
        // Rescore the vertices whose state changed and their live
        // triangles; the best of those is the next candidate.
        best = None;
        let mut best_score = f32::NEG_INFINITY;
        for &v in cache.iter().chain(&evicted) {
            let v = v as usize;
            let s = vertex_score(cache_pos[v], live[v]);
            let d = s - vscore[v];
            vscore[v] = s;
            for &tt in &adj[start[v]..start[v] + live[v] as usize] {
                tscore[tt as usize] += d;
            }
        }
        for &v in &cache {
            let v = v as usize;
            for &tt in &adj[start[v]..start[v] + live[v] as usize] {
                let s = tscore[tt as usize];
                // Ties go to the lower triangle index, so the result is
                // deterministic.
                if s > best_score || (s == best_score && best.is_some_and(|b| (tt as usize) < b)) {
                    best_score = s;
                    best = Some(tt as usize);
                }
            }
        }
    }
    out
}

/// The vertex cache metrics of a triangle order.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CacheStats {
    /// Vertex shader runs.
    pub vertices_transformed: u32,
    /// Average cache miss ratio: runs per triangle.
    pub acmr: f32,
    /// Average transform to vertex ratio: runs per vertex used.
    pub atvr: f32,
}

/// The metrics of `indices` with a FIFO cache of `cache_size` entries.
pub fn analyze_vertex_cache(indices: &[u32], vertex_count: usize, cache_size: usize) -> CacheStats {
    let tris = crate::triangles(indices);
    let mut stamp = vec![0u64; vertex_count];
    let mut used = vec![false; vertex_count];
    let mut clock = 0u64;
    let mut misses = 0u32;
    for &i in indices {
        let v = i as usize;
        used[v] = true;
        // In the FIFO when it entered within the last `cache_size` misses.
        if stamp[v] == 0 || clock - stamp[v] >= cache_size as u64 {
            clock += 1;
            stamp[v] = clock;
            misses += 1;
        }
    }
    let unique = used.iter().filter(|u| **u).count().max(1);
    CacheStats {
        vertices_transformed: misses,
        acmr: if tris == 0 {
            0.0
        } else {
            misses as f32 / tris as f32
        },
        atvr: misses as f32 / unique as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testmesh::{grid, sphere, tri_set};

    #[test]
    fn the_same_triangles_come_back() {
        let (p, i) = sphere(12, 16);
        let o = optimize_vertex_cache(&i, p.len());
        assert_eq!(tri_set(&o), tri_set(&i));
    }

    #[test]
    fn a_grid_gets_close_to_the_best_ratio() {
        let (p, i) = grid(40);
        let before = analyze_vertex_cache(&i, p.len(), ANALYZE_CACHE_SIZE);
        let o = optimize_vertex_cache(&i, p.len());
        let after = analyze_vertex_cache(&o, p.len(), ANALYZE_CACHE_SIZE);
        assert!(after.acmr < before.acmr, "{after:?} vs {before:?}");
        // The ideal on an endless grid is 0.5; a 16-entry cache gets near.
        assert!(after.acmr < 0.75, "{after:?}");
        assert!(after.atvr < 1.5, "{after:?}");
    }

    #[test]
    fn a_shuffled_mesh_recovers() {
        let (p, i) = sphere(24, 32);
        // Shuffle the triangles deterministically.
        let mut t: Vec<[u32; 3]> = i
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| [c[0], c[1], c[2]])
            .collect();
        let n = t.len();
        let mut x = 12345u64;
        for k in (1..n).rev() {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            t.swap(k, (x >> 33) as usize % (k + 1));
        }
        let shuffled: Vec<u32> = t.into_iter().flatten().collect();
        let before = analyze_vertex_cache(&shuffled, p.len(), ANALYZE_CACHE_SIZE);
        let o = optimize_vertex_cache(&shuffled, p.len());
        let after = analyze_vertex_cache(&o, p.len(), ANALYZE_CACHE_SIZE);
        assert!(before.acmr > 2.0, "{before:?}");
        assert!(after.acmr < 0.8, "{after:?}");
        assert_eq!(
            o,
            optimize_vertex_cache(&shuffled, p.len()),
            "deterministic"
        );
    }

    #[test]
    fn the_analyser_counts_a_fifo() {
        // One triangle: three misses.
        let s = analyze_vertex_cache(&[0, 1, 2], 3, 16);
        assert_eq!((s.vertices_transformed, s.acmr, s.atvr), (3, 3.0, 1.0));
        // A quad sharing an edge: four misses over two triangles.
        let s = analyze_vertex_cache(&[0, 1, 2, 2, 1, 3], 4, 16);
        assert_eq!(s.acmr, 2.0);
        // A cache of 3: the second triangle's reuse of 0 has been pushed out.
        let s = analyze_vertex_cache(&[0, 1, 2, 3, 4, 5, 0, 1, 2], 6, 3);
        assert_eq!(s.vertices_transformed, 9);
    }
}
