//! Naive surface nets: turns a chunk's SDF samples into a [`MeshData`].
//!
//! Every cell whose eight corners change sign gets one vertex, at the mean of
//! the points where the field crosses zero along the cell's edges. Every
//! sample edge that changes sign becomes a quad joining the four cells
//! around it. The result is smooth, mostly quads, and shares vertices.
//!
//! This is the FATE-18 benchmark kernel and the starting point for FATE-27.
//! Seams between chunks are not stitched yet: border cells on the positive
//! faces have no neighbour data.

use fate_core::Vec3;

use crate::mesh::MeshData;
use crate::sdf::{CHUNK_CELLS, ChunkSamples, VOXEL};

/// The cube corner offsets, bit 0 = x, bit 1 = y, bit 2 = z.
const CORNERS: [[usize; 3]; 8] = [
    [0, 0, 0],
    [1, 0, 0],
    [0, 1, 0],
    [1, 1, 0],
    [0, 0, 1],
    [1, 0, 1],
    [0, 1, 1],
    [1, 1, 1],
];

/// The 12 cube edges as corner index pairs.
const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

const NONE: u32 = u32::MAX;

/// Meshes one chunk. Positions are in world metres.
pub fn surface_nets(s: &ChunkSamples) -> MeshData {
    let n = CHUNK_CELLS;
    let v = &s.values;
    let origin = s.origin();
    let at = |x: usize, y: usize, z: usize| v[ChunkSamples::index(x, y, z)];
    let mut cell_vertex = vec![NONE; n * n * n];
    let mut m = MeshData::default();

    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                let mut d = [0f32; 8];
                let mut mask = 0u8;
                for (i, c) in CORNERS.iter().enumerate() {
                    d[i] = at(x + c[0], y + c[1], z + c[2]);
                    if d[i] < 0.0 {
                        mask |= 1 << i;
                    }
                }
                if mask == 0 || mask == 0xff {
                    continue;
                }
                let (mut sum, mut count) = (Vec3::ZERO, 0.0f32);
                for (a, b) in EDGES {
                    let (da, db) = (d[a], d[b]);
                    if (da < 0.0) == (db < 0.0) {
                        continue;
                    }
                    let t = da / (da - db);
                    let pa = Vec3::from(CORNERS[a].map(|c| c as f32));
                    let pb = Vec3::from(CORNERS[b].map(|c| c as f32));
                    sum += pa + (pb - pa) * t;
                    count += 1.0;
                }
                let local = sum / count;
                // Gradient from the cell corners: outward, since the field
                // grows away from solid ground.
                let g = Vec3::new(
                    (d[1] - d[0]) + (d[3] - d[2]) + (d[5] - d[4]) + (d[7] - d[6]),
                    (d[2] - d[0]) + (d[3] - d[1]) + (d[6] - d[4]) + (d[7] - d[5]),
                    (d[4] - d[0]) + (d[5] - d[1]) + (d[6] - d[2]) + (d[7] - d[3]),
                );
                let p = origin + (Vec3::new(x as f32, y as f32, z as f32) + local) * VOXEL;
                cell_vertex[x + n * (y + n * z)] = m.positions.len() as u32;
                m.positions.push(p.to_array());
                m.normals
                    .push(g.try_normalize().unwrap_or(Vec3::Y).to_array());
                m.uvs.push([p.x * 0.25, p.z * 0.25]);
            }
        }
    }

    let cell = |c: [usize; 3]| cell_vertex[c[0] + n * (c[1] + n * c[2])];
    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                let p = [x, y, z];
                let inside = at(x, y, z) < 0.0;
                for axis in 0..3 {
                    let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
                    if p[b] == 0 || p[c] == 0 {
                        continue;
                    }
                    let mut q = p;
                    q[axis] += 1;
                    if (at(q[0], q[1], q[2]) < 0.0) == inside {
                        continue;
                    }
                    let shift = |db: usize, dc: usize| {
                        let mut r = p;
                        r[b] -= db;
                        r[c] -= dc;
                        cell(r)
                    };
                    let (v0, v1, v2, v3) = (shift(1, 1), shift(0, 1), shift(0, 0), shift(1, 0));
                    if [v0, v1, v2, v3].contains(&NONE) {
                        continue;
                    }
                    // v0..v3 run counter-clockwise seen from +axis. Solid at p
                    // means the surface faces +axis.
                    if inside {
                        m.indices.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
                    } else {
                        m.indices.extend_from_slice(&[v0, v2, v1, v0, v3, v2]);
                    }
                }
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdf::{SyntheticTerrain, benchmark_chunks};
    use fate_core::IVec3;

    fn sphere_chunk() -> MeshData {
        let c = Vec3::splat(8.0);
        surface_nets(&ChunkSamples::sample(IVec3::ZERO, &|p: Vec3| {
            (p - c).length() - 5.0
        }))
    }

    #[test]
    fn a_sphere_meshes_closed_with_outward_faces() {
        let m = sphere_chunk();
        assert!(m.triangle_count() > 500);
        let centre = Vec3::splat(8.0);
        for p in &m.positions {
            let r = (Vec3::from(*p) - centre).length();
            assert!((r - 5.0).abs() < 0.3, "vertex at radius {r}");
        }
        let mut out = 0;
        for t in m.indices.chunks(3) {
            let p = |i: u32| Vec3::from(m.positions[i as usize]);
            let face = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            let mid = (p(t[0]) + p(t[1]) + p(t[2])) / 3.0;
            if face.dot(mid - centre) > 0.0 {
                out += 1;
            }
        }
        assert_eq!(out, m.triangle_count(), "every face points outwards");
    }

    #[test]
    fn normals_point_out_of_the_sphere() {
        let m = sphere_chunk();
        for (p, n) in m.positions.iter().zip(&m.normals) {
            let radial = (Vec3::from(*p) - Vec3::splat(8.0)).normalize();
            assert!(Vec3::from(*n).dot(radial) > 0.9);
        }
    }

    #[test]
    fn the_benchmark_terrain_produces_geometry() {
        let t = SyntheticTerrain::default();
        let tris: usize = benchmark_chunks()
            .into_iter()
            .take(16)
            .map(|c| surface_nets(&ChunkSamples::sample(c, &|p| t.distance(p))).triangle_count())
            .sum();
        assert!(tris > 10_000, "only {tris} triangles");
    }
}
