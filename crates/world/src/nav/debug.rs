//! Debug drawing: a tile as meshes the renderer can upload.

use fate_core::Vec3;

use super::{NO_LINK, NavTile};
use crate::mesh::MeshData;

/// A tile's debug meshes, relative to [`NavTile::origin`].
#[derive(Clone, Debug, Default)]
pub struct Overlay {
    /// The detail mesh, raised a little off the ground.
    pub floor: MeshData,
    /// Thin ribbons along edges between polygons and tiles.
    pub inner: MeshData,
    /// Ribbons along walls and drops.
    pub walls: MeshData,
}

fn quad(m: &mut MeshData, p: [Vec3; 4]) {
    let i = m.positions.len() as u32;
    for q in p {
        m.positions.push(q.to_array());
        m.normals.push([0.0, 1.0, 0.0]);
        m.uvs.push([0.0, 0.0]);
    }
    m.indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
}

/// Builds the overlay, `lift` metres off the ground.
pub fn overlay(t: &NavTile, lift: f32) -> Overlay {
    let mut o = Overlay::default();
    for d in &t.detail {
        let base = o.floor.positions.len() as u32;
        let tris = &t.detail_tris[d.tri as usize..(d.tri + d.tris) as usize];
        let n = tris.iter().flatten().max().map_or(0, |m| *m as usize + 1);
        for v in &t.detail_verts[d.vert as usize..d.vert as usize + n] {
            o.floor.positions.push([v[0], v[1] + lift, v[2]]);
            o.floor.normals.push([0.0, 1.0, 0.0]);
            o.floor.uvs.push([0.0, 0.0]);
        }
        o.floor
            .indices
            .extend(tris.iter().flatten().map(|i| base + *i as u32));
        // The triangles' outline is the polygon's: edges used once.
        for (k, tri) in tris.iter().enumerate() {
            for e in 0..3 {
                let (a, b) = (tri[e], tri[(e + 1) % 3]);
                let shared = tris
                    .iter()
                    .enumerate()
                    .any(|(j, u)| j != k && (0..3).any(|f| u[f] == b && u[(f + 1) % 3] == a));
                if shared {
                    continue;
                }
                let at = |i: u16| Vec3::from(t.detail_verts[d.vert as usize + i as usize]);
                let (p, q) = (at(a), at(b));
                let wall = edge_link(t, d, p, q) == NO_LINK;
                let up = Vec3::Y * (lift * 1.5);
                let along = (q - p).normalize_or_zero();
                // Towards the polygon's inside.
                let side = Vec3::new(along.z, 0.0, -along.x) * if wall { 0.14 } else { 0.05 };
                quad(
                    if wall { &mut o.walls } else { &mut o.inner },
                    [p + up, q + up, q + side + up, p + side + up],
                );
            }
        }
    }
    o
}

/// The link of the polygon edge that detail edge `p q` lies on.
fn edge_link(t: &NavTile, d: &super::DetailRange, p: Vec3, q: Vec3) -> u16 {
    let i = t.detail.iter().position(|e| e == d).unwrap_or(0);
    let poly = &t.polys[i];
    let v = poly.verts();
    let mid = (p + q) * 0.5;
    let off = |k: usize| {
        let (a, b) = (t.vert(v[k]), t.vert(v[(k + 1) % v.len()]));
        let (dx, dz) = (b.x - a.x, b.z - a.z);
        ((mid.x - a.x) * dz - (mid.z - a.z) * dx).abs() / (dx * dx + dz * dz).sqrt()
    };
    let k = (0..v.len())
        .min_by(|&a, &b| off(a).total_cmp(&off(b)))
        .unwrap_or(0);
    poly.links[k]
}
