//! Duplicate vertex removal: vertices whose bytes are identical become one.
//!
//! Exporters (and TRELLIS.2) often write a vertex per triangle corner. A
//! remap table maps each old vertex to its new index, first use first, so
//! the vertex buffer shrinks and the post-transform cache can hit.

use std::collections::BTreeMap;

/// Marks a vertex no triangle uses.
pub const UNUSED: u32 = u32::MAX;

/// The remap table for `vertex_count` vertices whose `key(v)` bytes decide
/// equality, and the number of unique vertices. With `indices`, vertices
/// are numbered in first-use order and vertices no triangle uses get
/// [`UNUSED`]; with `None`, every vertex is kept, in its order.
pub fn generate_vertex_remap<K: Ord>(
    indices: Option<&[u32]>,
    vertex_count: usize,
    key: impl Fn(usize) -> K,
) -> (Vec<u32>, usize) {
    let mut remap = vec![UNUSED; vertex_count];
    let mut seen: BTreeMap<K, u32> = BTreeMap::new();
    let mut next = 0u32;
    let mut visit = |v: usize, remap: &mut Vec<u32>| {
        if remap[v] != UNUSED {
            return;
        }
        let k = key(v);
        let id = *seen.entry(k).or_insert_with(|| {
            let id = next;
            next += 1;
            id
        });
        remap[v] = id;
    };
    match indices {
        Some(idx) => {
            for &i in idx {
                visit(i as usize, &mut remap);
            }
        }
        None => {
            for v in 0..vertex_count {
                visit(v, &mut remap);
            }
        }
    }
    (remap, next as usize)
}

/// A key from `f32` attributes: their bits, with −0 folded into +0 so the
/// two compare equal.
pub fn float_key(values: &[f32]) -> Vec<u32> {
    values
        .iter()
        .map(|v| if *v == 0.0 { 0 } else { v.to_bits() })
        .collect()
}

/// `indices` through `remap`.
pub fn remap_index_buffer(indices: &[u32], remap: &[u32]) -> Vec<u32> {
    indices
        .iter()
        .map(|&i| {
            let r = remap[i as usize];
            debug_assert_ne!(r, UNUSED, "an index points at an unused vertex");
            r
        })
        .collect()
}

/// `vertices` through `remap`, `unique` long: each kept vertex lands at its
/// new index.
pub fn remap_vertex_buffer<T: Copy>(vertices: &[T], unique: usize, remap: &[u32]) -> Vec<T> {
    let mut out: Vec<Option<T>> = vec![None; unique];
    for (v, &r) in vertices.iter().zip(remap) {
        if r != UNUSED && out[r as usize].is_none() {
            out[r as usize] = Some(*v);
        }
    }
    out.into_iter()
        .map(|v| v.expect("every new index has a vertex"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicates_merge_and_unused_vertices_go() {
        // Two triangles of a quad written with a vertex per corner, plus an
        // unused vertex.
        let pos = [
            [0.0f32, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, -0.0],
            [9.0, 9.0, 9.0],
        ];
        let idx = [0, 1, 2, 3, 4, 5];
        let (remap, n) = generate_vertex_remap(Some(&idx), pos.len(), |v| float_key(&pos[v]));
        assert_eq!(n, 4);
        assert_eq!(remap, vec![0, 1, 2, 1, 3, 2, UNUSED]);
        let i2 = remap_index_buffer(&idx, &remap);
        let v2 = remap_vertex_buffer(&pos, n, &remap);
        assert_eq!(i2, vec![0, 1, 2, 1, 3, 2]);
        for (a, b) in idx.iter().zip(&i2) {
            let (p, q) = (pos[*a as usize], v2[*b as usize]);
            assert!(
                p.iter()
                    .zip(q)
                    .all(|(x, y)| x == &y || (*x == 0.0 && y == 0.0))
            );
        }
    }

    #[test]
    fn without_indices_every_vertex_is_kept() {
        let pos = [[0.0f32; 3], [1.0, 0.0, 0.0], [0.0; 3]];
        let (remap, n) = generate_vertex_remap(None, 3, |v| float_key(&pos[v]));
        assert_eq!((remap, n), (vec![0, 1, 0], 2));
    }
}
