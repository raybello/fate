//! Distance LOD for vehicle parts (FATE-30): beyond the preset's
//! `part_lod_distance`, a vehicle draws as one merged mesh per texture
//! instead of one draw per part.
//!
//! The merged mesh bakes every part at its rest pose relative to the root,
//! with the part's albedo in the vertex colour, so a 25-part pickup becomes
//! two draws (body texture, hub texture). A vehicle that lost parts keeps
//! drawing per part, since the merged mesh would still show them.
//!
//! Model LOD chains (FATE-127): a mesh from the import flow carries coarser
//! index lists over its own vertices, and each draw picks one by its
//! distance ([`select`]). Parts pick on their own, so moving parts keep
//! their split and pivots at every level; the merged mesh has a chain too,
//! joined from its parts' levels.

use std::collections::BTreeMap;

use fate_core::{Mat4, Vec3};

use crate::{MeshData, MeshLod};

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
    let mut out: Vec<Merged> = by.into_values().collect();
    let top = parts
        .iter()
        .flat_map(|p| &p.mesh.lods)
        .map(|l| l.level)
        .max()
        .unwrap_or(0);
    for m in &mut out {
        merge_lods(m, parts, top);
    }
    out
}

/// The merged mesh's levels 1 to `top`: every part at that level, or the
/// coarsest finer one it has.
fn merge_lods(m: &mut Merged, parts: &[MergeInput<'_>], top: u8) {
    for level in 1..=top {
        let mut lod = MeshLod {
            level,
            indices: Vec::new(),
            deviation_m: 0.0,
            distance_m: 0.0,
        };
        let mut base = 0u32;
        let mut any = false;
        for p in parts.iter().filter(|p| p.texture == m.texture) {
            let l = p.mesh.lods.iter().rev().find(|l| l.level <= level);
            if let Some(l) = l {
                lod.deviation_m = lod.deviation_m.max(l.deviation_m);
                if l.level == level {
                    any = true;
                    lod.distance_m = lod.distance_m.max(l.distance_m);
                }
            }
            let indices = l.map_or(&p.mesh.indices, |l| &l.indices);
            lod.indices.extend(indices.iter().map(|i| base + i));
            base += p.mesh.positions.len() as u32;
        }
        if any {
            m.mesh.lods.push(lod);
        }
    }
}

/// One coarser level as the renderer keeps it: a range of the mesh's index
/// buffer and when it may draw.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LodRange {
    /// First index.
    pub first: u32,
    /// Index count.
    pub count: u32,
    /// Switch distance on the Medium preset, m.
    pub distance_m: f32,
    /// How far the level strays from the full mesh, m.
    pub deviation_m: f32,
}

/// How levels are picked this frame, the same for every draw.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LodView {
    /// The preset's `lod_distance_scale`.
    pub scale: f32,
    /// Distance at which 1 m covers `max_error_px` pixels, m: a level
    /// that strays by `e` metres draws only beyond `e` times this.
    pub clear_m: f32,
    /// `data/model_lods.ron` `hysteresis`.
    pub hysteresis: f32,
}

impl LodView {
    /// For a view `height_px` high with a vertical field of view `fov_y`.
    pub fn new(fov_y: f32, height_px: u32, scale: f32, t: &fate_core::lods::ModelLods) -> Self {
        let px_at_1m = height_px as f32 / (2.0 * (fov_y * 0.5).tan());
        Self {
            scale,
            clear_m: px_at_1m / t.max_error_px,
            hysteresis: t.hysteresis,
        }
    }
}

/// The level to draw at `distance` m from the camera (0 is the full mesh,
/// `n` is `lods[n - 1]`), given the level drawn last frame.
pub fn select(last: u8, lods: &[LodRange], distance: f32, view: &LodView) -> u8 {
    for (i, l) in lods.iter().enumerate().rev() {
        let mut from = (l.distance_m * view.scale).max(l.deviation_m * view.clear_m);
        if i < usize::from(last) {
            from *= 1.0 - view.hysteresis;
        }
        if distance >= from {
            return i as u8 + 1;
        }
    }
    0
}

/// The level each draw had last frame. A draw is known by its mesh and its
/// turn among that mesh's draws this frame. When draws come and go, a turn
/// may take over another's level; that only matters within the hysteresis
/// band, where both levels look the same.
#[derive(Debug, Default)]
pub struct LodMemory {
    last: std::collections::HashMap<crate::MeshId, (usize, Vec<u8>)>,
}

impl LodMemory {
    /// Starts a frame.
    pub fn begin(&mut self) {
        self.last.retain(|_, (turn, seen)| {
            seen.truncate(*turn);
            *turn = 0;
            !seen.is_empty()
        });
    }

    /// The level of the next draw of `mesh`: `pick` maps last frame's to
    /// this frame's.
    pub fn next(&mut self, mesh: crate::MeshId, pick: impl FnOnce(u8) -> u8) -> u8 {
        let (turn, seen) = self.last.entry(mesh).or_default();
        if *turn == seen.len() {
            seen.push(0);
        }
        let l = pick(seen[*turn]);
        seen[*turn] = l;
        *turn += 1;
        l
    }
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

    fn ranges() -> Vec<LodRange> {
        [(20.0, 0.01), (50.0, 0.1)]
            .map(|(distance_m, deviation_m)| LodRange {
                first: 0,
                count: 3,
                distance_m,
                deviation_m,
            })
            .to_vec()
    }

    #[test]
    fn levels_switch_at_their_distance_and_back_inside_the_band() {
        let v = LodView {
            scale: 1.0,
            clear_m: 100.0,
            hysteresis: 0.1,
        };
        let l = ranges();
        assert_eq!(select(0, &l, 19.0, &v), 0);
        assert_eq!(select(0, &l, 21.0, &v), 1);
        assert_eq!(select(1, &l, 19.0, &v), 1, "inside the band it stays");
        assert_eq!(select(1, &l, 17.0, &v), 0);
        assert_eq!(select(0, &l, 500.0, &v), 2, "straight to the coarsest");
        assert_eq!(select(2, &l, 0.0, &v), 0);
        // A sharper view holds a level back until its deviation is small.
        let sharp = LodView {
            clear_m: 1000.0,
            ..v
        };
        assert_eq!(select(0, &l, 60.0, &sharp), 1);
        assert_eq!(select(0, &l, 101.0, &sharp), 2);
        let low = LodView { scale: 0.5, ..v };
        assert_eq!(select(0, &l, 12.0, &low), 1);
    }

    #[test]
    fn each_draw_of_a_mesh_remembers_its_own_level() {
        let mut m = LodMemory::default();
        let (a, b) = (crate::MeshId(1), crate::MeshId(2));
        m.begin();
        assert_eq!(m.next(a, |l| l + 1), 1);
        assert_eq!(m.next(a, |l| l + 2), 2);
        assert_eq!(m.next(b, |l| l), 0);
        m.begin();
        assert_eq!(m.next(a, |l| l), 1);
        assert_eq!(m.next(a, |l| l), 2);
        // Not drawn for a frame: forgotten.
        m.begin();
        m.begin();
        assert_eq!(m.next(a, |l| l), 0);
    }

    #[test]
    fn a_merged_mesh_joins_its_parts_levels() {
        let mut coarse = MeshData::cuboid(Vec3::ONE);
        let full = coarse.indices.len();
        coarse.lods = vec![MeshLod {
            level: 2,
            indices: coarse.indices[..6].to_vec(),
            deviation_m: 0.2,
            distance_m: 60.0,
        }];
        let plain = MeshData::cuboid(Vec3::ONE);
        let part = |mesh| MergeInput {
            mesh,
            local: Mat4::IDENTITY,
            albedo: [1.0; 4],
            texture: 1,
        };
        let m = merge(&[part(&plain), part(&coarse)]);
        // Level 1 would equal the full mesh, so only level 2 is there.
        assert_eq!(m[0].mesh.lods.len(), 1);
        let l = &m[0].mesh.lods[0];
        assert_eq!((l.level, l.deviation_m, l.distance_m), (2, 0.2, 60.0));
        assert_eq!(l.indices.len(), full + 6);
        assert!(
            l.indices[full..]
                .iter()
                .all(|i| *i >= plain.vertex_count() as u32)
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
