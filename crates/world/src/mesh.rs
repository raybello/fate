//! Triangle meshes in the form the renderer uploads ([`MeshData`], spec 06a
//! §8), and builders for the primitive shapes the Phase 0 scenes use.
//!
//! Terrain meshing (FATE-27) will produce the same type, so the renderer has
//! one upload path. Winding is counter-clockwise seen from outside, in a
//! right-handed, Y-up space.

use fate_core::Vec3;
use fate_sim::{Isometry, Shape};

/// An indexed triangle mesh. `positions`, `normals` and `uvs` are parallel
/// arrays, one entry per vertex; `indices` holds three entries per triangle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshData {
    /// Vertex positions in metres, in the mesh's local space.
    pub positions: Vec<[f32; 3]>,
    /// Unit vertex normals.
    pub normals: Vec<[f32; 3]>,
    /// Texture coordinates.
    pub uvs: Vec<[f32; 2]>,
    /// Terrain only: the dominant voxel material id at each vertex
    /// ([`crate::Material`] as `u8`).
    pub material_ids: Option<Vec<u8>>,
    /// Terrain only: per-vertex blend data for the renderer, `[a, b, w, 0]`:
    /// the triangle's two dominant materials `a` and `b` and the weight of `b`
    /// at this vertex (0..=255). All three vertices of a triangle carry the
    /// same `a` and `b`, so the shader can interpolate `w` (FATE-27).
    pub blend: Option<Vec<[u8; 4]>>,
    /// Triangle list, counter-clockwise front faces.
    pub indices: Vec<u32>,
    /// Coarser index lists over the same vertices, finest first, for
    /// drawing far away (FATE-127); empty for a mesh without a LOD chain.
    pub lods: Vec<MeshLod>,
}

/// One coarser level of a [`MeshData`].
#[derive(Clone, Debug, PartialEq)]
pub struct MeshLod {
    /// Its number in the asset class's list (`data/model_lods.ron`), from
    /// 1; a level that saved too little is left out of the chain.
    pub level: u8,
    /// Triangle list into the mesh's vertices.
    pub indices: Vec<u32>,
    /// How far the full mesh's surface is from it at most, m.
    pub deviation_m: f32,
    /// Distance from the camera to the mesh's bounding sphere from which
    /// it may draw, m; infinite until the asset class is known.
    pub distance_m: f32,
    /// Whether this is a structure's far version (FATE-128), which switches
    /// at the preset's `structure_far_m` instead of `distance_m`.
    pub far: bool,
}

impl MeshData {
    /// Number of vertices.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Number of triangles.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    fn push(&mut self, p: Vec3, n: Vec3, uv: [f32; 2]) -> u32 {
        let i = self.positions.len() as u32;
        self.positions.push(p.to_array());
        self.normals.push(n.to_array());
        self.uvs.push(uv);
        i
    }

    /// Appends `other`, transformed by `iso`.
    pub fn append(&mut self, other: &MeshData, iso: Isometry) {
        let base = self.positions.len() as u32;
        for ((p, n), uv) in other.positions.iter().zip(&other.normals).zip(&other.uvs) {
            self.push(
                iso.pos + iso.rot * Vec3::from(*p),
                iso.rot * Vec3::from(*n),
                *uv,
            );
        }
        self.indices.extend(other.indices.iter().map(|i| i + base));
    }

    /// A box with the given half-extents, centred on the origin, with flat
    /// normals (24 vertices, 12 triangles).
    pub fn cuboid(half: Vec3) -> Self {
        let mut m = Self::default();
        // Each face: its normal and two in-plane axes (u × v = n).
        let faces = [
            (Vec3::X, Vec3::NEG_Z, Vec3::Y),
            (Vec3::NEG_X, Vec3::Z, Vec3::Y),
            (Vec3::Y, Vec3::X, Vec3::NEG_Z),
            (Vec3::NEG_Y, Vec3::X, Vec3::Z),
            (Vec3::Z, Vec3::X, Vec3::Y),
            (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
        ];
        for (n, u, v) in faces {
            let c = n * half;
            let (du, dv) = (u * half, v * half);
            let a = m.push(c - du - dv, n, [0.0, 1.0]);
            m.push(c + du - dv, n, [1.0, 1.0]);
            m.push(c + du + dv, n, [1.0, 0.0]);
            m.push(c - du + dv, n, [0.0, 0.0]);
            m.indices
                .extend_from_slice(&[a, a + 1, a + 2, a, a + 2, a + 3]);
        }
        m
    }

    /// A UV sphere of radius `r` with `segments` around and `segments / 2`
    /// rings.
    pub fn sphere(r: f32, segments: u32) -> Self {
        let seg = segments.max(3);
        let rings = (seg / 2).max(2);
        let mut m = Self::default();
        for j in 0..=rings {
            let v = j as f32 / rings as f32;
            let theta = v * std::f32::consts::PI;
            // Exact poles, so the pole triangles are exactly degenerate.
            let (st, ct) = match j {
                0 => (0.0, 1.0),
                _ if j == rings => (0.0, -1.0),
                _ => (libm::sinf(theta), libm::cosf(theta)),
            };
            for i in 0..=seg {
                let u = i as f32 / seg as f32;
                let phi = u * std::f32::consts::TAU;
                let n = Vec3::new(st * libm::cosf(phi), ct, -st * libm::sinf(phi));
                m.push(n * r, n, [u, v]);
            }
        }
        let row = seg + 1;
        for j in 0..rings {
            for i in 0..seg {
                let a = j * row + i;
                let b = a + row;
                m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        m
    }

    /// A Y-aligned cylinder of radius `r` from `-half_h` to `+half_h`, with
    /// flat caps and `segments` sides.
    pub fn cylinder(half_h: f32, r: f32, segments: u32) -> Self {
        let seg = segments.max(3);
        let mut m = Self::default();
        let dir = |i: u32| {
            let a = i as f32 / seg as f32 * std::f32::consts::TAU;
            Vec3::new(libm::cosf(a), 0.0, -libm::sinf(a))
        };
        // Side.
        for i in 0..=seg {
            let d = dir(i);
            let u = i as f32 / seg as f32;
            m.push(d * r + Vec3::Y * half_h, d, [u, 0.0]);
            m.push(d * r - Vec3::Y * half_h, d, [u, 1.0]);
        }
        for i in 0..seg {
            let a = 2 * i;
            m.indices
                .extend_from_slice(&[a, a + 1, a + 2, a + 2, a + 1, a + 3]);
        }
        // Caps. A stripe on the top cap makes spin visible.
        for (y, n) in [(half_h, Vec3::Y), (-half_h, Vec3::NEG_Y)] {
            let centre = m.push(Vec3::Y * y, n, [0.5, 0.5]);
            for i in 0..=seg {
                let d = dir(i);
                m.push(d * r + Vec3::Y * y, n, [0.5 + 0.5 * d.x, 0.5 + 0.5 * d.z]);
            }
            for i in 0..seg {
                let (a, b) = (centre + 1 + i, centre + 2 + i);
                if n.y > 0.0 {
                    m.indices.extend_from_slice(&[centre, a, b]);
                } else {
                    m.indices.extend_from_slice(&[centre, b, a]);
                }
            }
        }
        m
    }

    /// A Y-aligned capsule: a cylinder of `half_h` with hemispherical ends of
    /// radius `r`.
    pub fn capsule(half_h: f32, r: f32, segments: u32) -> Self {
        let mut m = Self::cylinder(half_h, r, segments);
        let ball = Self::sphere(r, segments);
        for y in [half_h, -half_h] {
            m.append(&ball, Isometry::from_pos(Vec3::Y * y));
        }
        m
    }

    /// A flat-shaded, double-sided mesh from a triangle soup (glb part meshes
    /// exported double-sided). Degenerate triangles are skipped.
    pub fn flat_double_sided(verts: &[Vec3], idx: &[[u32; 3]]) -> Self {
        let mut m = Self::default();
        for t in idx {
            let (Some(&a), Some(&b), Some(&c)) = (
                verts.get(t[0] as usize),
                verts.get(t[1] as usize),
                verts.get(t[2] as usize),
            ) else {
                continue;
            };
            let n = (b - a).cross(c - a);
            if n.length_squared() < 1e-12 {
                continue;
            }
            let n = n.normalize();
            let front = [
                m.push(a, n, [0.0, 0.0]),
                m.push(b, n, [1.0, 0.0]),
                m.push(c, n, [0.0, 1.0]),
            ];
            m.indices.extend_from_slice(&front);
            let back = [
                m.push(a, -n, [0.0, 0.0]),
                m.push(c, -n, [0.0, 1.0]),
                m.push(b, -n, [1.0, 0.0]),
            ];
            m.indices.extend_from_slice(&back);
        }
        m
    }

    /// A render mesh for a physics shape, or `None` for shapes without a
    /// builder yet (hulls and heightfields). Triangle meshes are drawn flat
    /// and double-sided (vehicle part meshes, FATE-23).
    pub fn from_shape(shape: &Shape) -> Option<Self> {
        Some(match shape {
            Shape::Ball(r) => Self::sphere(*r, 24),
            Shape::Cuboid(half) => Self::cuboid(*half),
            Shape::Capsule { half_h, r } => Self::capsule(*half_h, *r, 24),
            Shape::Cylinder { half_h, r } => Self::cylinder(*half_h, *r, 24),
            Shape::TriMesh { verts, idx } => Self::flat_double_sided(verts, idx),
            _ => return None,
        })
    }

    /// The bounding box `(min, max)`, or `None` when empty.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let mut it = self.positions.iter().map(|p| Vec3::from(*p));
        let first = it.next()?;
        Some(it.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_winding(m: &MeshData) {
        // Every triangle's geometric normal agrees with its vertex normals.
        for t in m.indices.chunks(3) {
            let p = |i: u32| Vec3::from(m.positions[i as usize]);
            let face = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            if face.length() < 1e-9 {
                continue;
            }
            let n = Vec3::from(m.normals[t[0] as usize]);
            assert!(face.dot(n) > 0.0, "triangle {t:?} winds against its normal");
        }
    }

    #[test]
    fn cuboid_has_24_vertices_and_the_right_bounds() {
        let m = MeshData::cuboid(Vec3::new(1.0, 2.0, 3.0));
        assert_eq!((m.vertex_count(), m.triangle_count()), (24, 12));
        let (lo, hi) = m.bounds().unwrap();
        assert_eq!(lo, Vec3::new(-1.0, -2.0, -3.0));
        assert_eq!(hi, Vec3::new(1.0, 2.0, 3.0));
        check_winding(&m);
    }

    #[test]
    fn cylinder_and_sphere_wind_outwards() {
        check_winding(&MeshData::cylinder(0.5, 1.0, 16));
        check_winding(&MeshData::sphere(1.0, 16));
    }

    #[test]
    fn every_primitive_shape_has_a_mesh() {
        for s in [
            Shape::Ball(0.5),
            Shape::Cuboid(Vec3::ONE),
            Shape::Capsule {
                half_h: 1.0,
                r: 0.3,
            },
            Shape::Cylinder {
                half_h: 0.2,
                r: 0.4,
            },
        ] {
            let m = MeshData::from_shape(&s).unwrap();
            assert!(m.triangle_count() > 0);
            assert!(m.indices.iter().all(|&i| (i as usize) < m.vertex_count()));
        }
    }
}
