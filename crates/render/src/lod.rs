//! Distance LOD for vehicle parts (FATE-30): beyond the preset's
//! `part_lod_distance`, a vehicle draws as one merged mesh per texture
//! instead of one draw per part.
//!
//! The merged mesh bakes every part at its rest pose relative to the root,
//! with the part's albedo in the vertex colour, so a 25-part pickup becomes
//! two draws (body texture, hub texture). A vehicle that lost parts keeps
//! drawing per part, since the merged mesh would still show them.

use std::collections::BTreeMap;

use fate_core::{Mat4, Vec3};

use crate::MeshData;

/// One part going into a merged mesh.
pub struct MergeInput<'a> {
    /// The part's mesh, in part space.
    pub mesh: &'a MeshData,
    /// Part space to root space at rest.
    pub local: Mat4,
    /// Linear RGBA albedo.
    pub albedo: [f32; 4],
    /// Texture slot (0 = untextured).
    pub texture: u32,
}

/// A merged mesh for one texture slot.
#[derive(Clone, Debug, PartialEq)]
pub struct Merged {
    /// Texture slot.
    pub texture: u32,
    /// Geometry in root space.
    pub mesh: MeshData,
    /// Per-vertex albedo, linear, as unorm bytes.
    pub colors: Vec<[u8; 4]>,
}

/// Merges `parts` into one mesh per texture slot.
pub fn merge(parts: &[MergeInput<'_>]) -> Vec<Merged> {
    let mut by: BTreeMap<u32, Merged> = BTreeMap::new();
    for p in parts {
        let out = by.entry(p.texture).or_insert_with(|| Merged {
            texture: p.texture,
            mesh: MeshData::default(),
            colors: Vec::new(),
        });
        let base = out.mesh.positions.len() as u32;
        let c = p.albedo.map(|x| (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        for (i, pos) in p.mesh.positions.iter().enumerate() {
            out.mesh
                .positions
                .push(p.local.transform_point3(Vec3::from(*pos)).to_array());
            let n = p.mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
            out.mesh.normals.push(
                p.local
                    .transform_vector3(Vec3::from(n))
                    .normalize_or(Vec3::Y)
                    .to_array(),
            );
            out.mesh
                .uvs
                .push(p.mesh.uvs.get(i).copied().unwrap_or([0.0; 2]));
            out.colors.push(c);
        }
        out.mesh
            .indices
            .extend(p.mesh.indices.iter().map(|i| base + i));
    }
    by.into_values().collect()
}

/// Whether a group at `root` should draw merged: it is beyond `distance`
/// from `eye` and still has all `registered` parts.
pub fn use_merged(eye: Vec3, root: Vec3, distance: f32, given: usize, registered: usize) -> bool {
    given == registered && eye.distance_squared(root) > distance * distance
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merging_groups_by_texture_and_moves_parts_to_root_space() {
        let cube = MeshData::cuboid(Vec3::ONE);
        let parts = [
            MergeInput {
                mesh: &cube,
                local: Mat4::from_translation(Vec3::X * 2.0),
                albedo: [1.0, 0.0, 0.0, 1.0],
                texture: 1,
            },
            MergeInput {
                mesh: &cube,
                local: Mat4::IDENTITY,
                albedo: [0.0, 1.0, 0.0, 1.0],
                texture: 1,
            },
            MergeInput {
                mesh: &cube,
                local: Mat4::IDENTITY,
                albedo: [1.0; 4],
                texture: 0,
            },
        ];
        let m = merge(&parts);
        assert_eq!(m.len(), 2);
        let tex1 = m.iter().find(|x| x.texture == 1).unwrap();
        assert_eq!(tex1.mesh.vertex_count(), 2 * cube.vertex_count());
        assert_eq!(tex1.mesh.triangle_count(), 2 * cube.triangle_count());
        assert_eq!(tex1.colors[0], [255, 0, 0, 255]);
        let max_x = tex1
            .mesh
            .positions
            .iter()
            .map(|p| p[0])
            .fold(f32::MIN, f32::max);
        assert!((max_x - 3.0).abs() < 1e-5);
        // Second part's indices point past the first part's vertices.
        let n = cube.vertex_count() as u32;
        assert!(
            tex1.mesh.indices[cube.indices.len()..]
                .iter()
                .all(|i| *i >= n)
        );
    }

    #[test]
    fn merged_only_far_away_and_when_whole() {
        let eye = Vec3::ZERO;
        assert!(!use_merged(eye, Vec3::new(0.0, 0.0, -30.0), 60.0, 25, 25));
        assert!(use_merged(eye, Vec3::new(0.0, 0.0, -61.0), 60.0, 25, 25));
        assert!(!use_merged(eye, Vec3::new(0.0, 0.0, -61.0), 60.0, 24, 25));
    }
}
