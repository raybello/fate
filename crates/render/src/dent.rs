//! Dent meshes (FATE-31 follow-up): the vertex shader can only move
//! vertices, and a glb panel is often a few dozen of them (the art pickup's
//! hood has 36), so a dent 0.35 m across falls between them. Each part of a
//! part group also gets a denser copy, drawn only while the part is dented.
//!
//! [`subdivide`] splits every edge longer than the limit at its midpoint
//! and re-triangulates. Whether an edge splits depends only on its two end
//! positions, so the triangles either side of it agree and the dented
//! surface has no cracks (UV seams included: their duplicate vertices sit at
//! the same positions and move together).

use std::collections::HashMap;

use fate_world::MeshData;

/// Rounds of splitting at most; each halves the longest edges.
const MAX_ROUNDS: u32 = 8;

fn len2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

/// `m` with every edge longer than `max_edge` split until none is, or
/// until another round would pass `max_tris` triangles. Positions, normals
/// and UVs interpolate linearly, so the undented surface draws as before.
/// Terrain blend data is dropped (part meshes have none).
pub fn subdivide(m: &MeshData, max_edge: f32, max_tris: usize) -> MeshData {
    let mut out = MeshData {
        positions: m.positions.clone(),
        normals: m.normals.clone(),
        uvs: m.uvs.clone(),
        material_ids: None,
        blend: None,
        indices: m.indices.clone(),
        lods: Vec::new(),
    };
    if max_edge <= 0.0 || m.normals.len() != m.positions.len() || m.uvs.len() != m.positions.len() {
        return out;
    }
    let lim = max_edge * max_edge;
    for _ in 0..MAX_ROUNDS {
        let long = |out: &MeshData, a: u32, b: u32| {
            len2(out.positions[a as usize], out.positions[b as usize]) > lim
        };
        // Triangles after this round: 1 + the number of split edges each.
        let after: usize = out
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                1 + usize::from(long(&out, t[0], t[1]))
                    + usize::from(long(&out, t[1], t[2]))
                    + usize::from(long(&out, t[2], t[0]))
            })
            .sum();
        if after == out.indices.len() / 3 || after > max_tris {
            break;
        }
        let mut mids: HashMap<(u32, u32), u32> = HashMap::new();
        let mut mid = |out: &mut MeshData, a: u32, b: u32| -> u32 {
            *mids.entry((a.min(b), a.max(b))).or_insert_with(|| {
                let (pa, pb) = (out.positions[a as usize], out.positions[b as usize]);
                let (na, nb) = (out.normals[a as usize], out.normals[b as usize]);
                let (ua, ub) = (out.uvs[a as usize], out.uvs[b as usize]);
                let n = [na[0] + nb[0], na[1] + nb[1], na[2] + nb[2]];
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                out.positions.push([
                    (pa[0] + pb[0]) * 0.5,
                    (pa[1] + pb[1]) * 0.5,
                    (pa[2] + pb[2]) * 0.5,
                ]);
                out.normals.push(if l > 1e-6 {
                    [n[0] / l, n[1] / l, n[2] / l]
                } else {
                    na
                });
                out.uvs.push([(ua[0] + ub[0]) * 0.5, (ua[1] + ub[1]) * 0.5]);
                out.positions.len() as u32 - 1
            })
        };
        let tris: Vec<[u32; 3]> = out.indices.as_chunks::<3>().0.to_vec();
        let mut idx = Vec::with_capacity(after * 3);
        for t in tris {
            let split: [bool; 3] = std::array::from_fn(|k| long(&out, t[k], t[(k + 1) % 3]));
            let ms: [Option<u32>; 3] =
                std::array::from_fn(|k| split[k].then(|| mid(&mut out, t[k], t[(k + 1) % 3])));
            match split.iter().filter(|s| **s).count() {
                0 => idx.extend_from_slice(&t),
                1 => {
                    // Rotate so the split edge is (a, b); c is opposite.
                    let k = split.iter().position(|s| *s).unwrap_or(0);
                    let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                    let m = ms[k].unwrap_or(a);
                    idx.extend_from_slice(&[a, m, c, m, b, c]);
                }
                2 => {
                    // Rotate so the unsplit edge is (c, a).
                    let k = (split.iter().position(|s| !*s).unwrap_or(2) + 1) % 3;
                    let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                    let (m1, m2) = (ms[k].unwrap_or(a), ms[(k + 1) % 3].unwrap_or(b));
                    idx.extend_from_slice(&[m1, b, m2, a, m1, m2, a, m2, c]);
                }
                _ => {
                    let [a, b, c] = t;
                    let (m0, m1, m2) = (ms[0].unwrap_or(a), ms[1].unwrap_or(b), ms[2].unwrap_or(c));
                    idx.extend_from_slice(&[a, m0, m2, m0, b, m1, m2, m1, c, m0, m1, m2]);
                }
            }
        }
        out.indices = idx;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_core::Vec3;

    fn area(m: &MeshData) -> f32 {
        m.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let p = |i: u32| Vec3::from(m.positions[i as usize]);
                (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() * 0.5
            })
            .sum()
    }

    #[test]
    fn every_edge_ends_under_the_limit() {
        let cube = MeshData::cuboid(Vec3::new(1.0, 0.5, 0.25));
        let d = subdivide(&cube, 0.2, 1 << 20);
        for t in d.indices.as_chunks::<3>().0.iter() {
            for k in 0..3 {
                let (a, b) = (t[k] as usize, t[(k + 1) % 3] as usize);
                assert!(len2(d.positions[a], d.positions[b]).sqrt() <= 0.2 + 1e-5);
            }
        }
        // Same surface, same facing.
        assert!(
            (area(&d) - area(&cube)).abs() < 1e-3,
            "{} vs {}",
            area(&d),
            area(&cube)
        );
        let facing = |m: &MeshData| -> Vec3 {
            m.indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| {
                    let p = |i: u32| Vec3::from(m.positions[i as usize]);
                    (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).abs()
                })
                .sum()
        };
        assert!((facing(&d) - facing(&cube)).length() < 1e-2);
    }

    #[test]
    fn shared_edges_split_the_same_way() {
        // Every edge of a closed mesh is used by exactly two triangles, in
        // opposite directions; a T-junction would break that.
        let cube = MeshData::cuboid(Vec3::new(1.0, 0.3, 0.6));
        let d = subdivide(&cube, 0.25, 1 << 20);
        let key = |i: u32| {
            let p = d.positions[i as usize];
            [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()]
        };
        let mut edges: HashMap<([u32; 3], [u32; 3]), i32> = HashMap::new();
        for t in d.indices.as_chunks::<3>().0.iter() {
            for k in 0..3 {
                let (a, b) = (key(t[k]), key(t[(k + 1) % 3]));
                *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
            }
        }
        assert!(edges.values().all(|v| *v == 0), "unpaired edges");
    }

    #[test]
    fn the_triangle_cap_holds() {
        let cube = MeshData::cuboid(Vec3::splat(2.0));
        let d = subdivide(&cube, 0.01, 2_000);
        assert!(d.triangle_count() <= 2_000);
        assert!(d.triangle_count() > cube.triangle_count());
    }
}
