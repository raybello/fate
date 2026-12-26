//! Terrain edits (FATE-26, spec 06b §5): a brush shape, a size, a position,
//! a material and an operation. A world is its seed plus the ordered list of
//! edits, so edits are plain data that saves and replays can carry.

use fate_core::{Quat, Vec3, WorldPos};
use serde::{Deserialize, Serialize};

use crate::voxel::Material;

/// The shape of an edit.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Brush {
    /// A ball of radius `size.x`.
    Sphere,
    /// A box with half-extents `size`.
    Box,
    /// A vertical capsule (before rotation): radius `size.x`, half-height of
    /// the straight part `size.y`.
    Capsule,
    /// A bulldozer blade cut: a box `w` wide, `h` high and `d` deep, its
    /// back face at the edit position (Phase 5 uses it; the API exists now).
    Blade {
        /// Width along local x, metres.
        w: f32,
        /// Height along local y, metres.
        h: f32,
        /// Depth along local −z (forward), metres.
        d: f32,
    },
}

/// What an edit does to the field.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditOp {
    /// Union: adds solid `material` inside the brush.
    Add,
    /// Subtraction: carves the brush out.
    Remove,
    /// Relaxes the surface toward the local average inside the brush.
    Smooth,
    /// Changes the material of solid samples inside the brush.
    Paint,
}

/// One terrain edit.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Shape.
    pub brush: Brush,
    /// Shape parameters, see [`Brush`].
    pub size: Vec3,
    /// Centre (Sphere, Box, Capsule) or blade back-centre, absolute.
    pub pos: WorldPos,
    /// Orientation of the brush.
    pub rot: Quat,
    /// Material for Add and Paint; ignored by Remove and Smooth.
    pub material: Material,
    /// Operation.
    pub op: EditOp,
    /// Order in the world's edit list; [`crate::WorldData::apply`] assigns it.
    pub seq: u64,
}

impl Edit {
    /// A sphere edit of radius `r` at `pos`.
    pub fn sphere(pos: WorldPos, r: f32, op: EditOp, material: Material) -> Self {
        Self {
            brush: Brush::Sphere,
            size: Vec3::splat(r),
            pos,
            rot: Quat::IDENTITY,
            material,
            op,
            seq: 0,
        }
    }

    /// The debug shovel (06b §8): a sphere Remove of the radius in
    /// `data/terrain_edits.ron` (1 m).
    pub fn shovel(pos: WorldPos) -> Self {
        let r = crate::tuning::EditTuning::builtin().brushes.shovel_radius_m;
        Self::sphere(pos, r, EditOp::Remove, Material::Air)
    }

    /// An explosion (06b §8): a sphere Remove of the radius in
    /// `data/terrain_edits.ron` (2 m).
    pub fn explosion(pos: WorldPos) -> Self {
        let r = crate::tuning::EditTuning::builtin()
            .brushes
            .explosion_radius_m;
        Self::sphere(pos, r, EditOp::Remove, Material::Air)
    }

    /// A bulldozer blade cut or fill: `w` wide, `h` high, `d` deep, its back
    /// face centred at `pos` and facing `rot · −Z`. The API exists for the
    /// Phase 5 bulldozer; nothing in Phase 1 calls it in play.
    pub fn blade(
        pos: WorldPos,
        rot: Quat,
        w: f32,
        h: f32,
        d: f32,
        op: EditOp,
        material: Material,
    ) -> Self {
        Self {
            brush: Brush::Blade { w, h, d },
            size: Vec3::new(w, h, d),
            pos,
            rot,
            material,
            op,
            seq: 0,
        }
    }

    /// Signed distance from the brush surface at `p`, which is relative to
    /// the edit position (metres; negative inside the brush).
    pub fn brush_distance(&self, p: Vec3) -> f32 {
        let q = self.rot.inverse() * p;
        match self.brush {
            Brush::Sphere => q.length() - self.size.x,
            Brush::Box => box_sdf(q, self.size),
            Brush::Capsule => {
                let y = q.y.clamp(-self.size.y, self.size.y);
                (q - Vec3::new(0.0, y, 0.0)).length() - self.size.x
            }
            Brush::Blade { w, h, d } => {
                let half = Vec3::new(w, h, d) * 0.5;
                box_sdf(q - Vec3::new(0.0, half.y, -half.z), half)
            }
        }
    }

    /// Half-size of an axis-aligned box around the brush, centred on
    /// [`Edit::pos`]. Conservative under rotation.
    pub fn half_extent(&self) -> Vec3 {
        let r = match self.brush {
            Brush::Sphere => return Vec3::splat(self.size.x),
            Brush::Box => self.size.length(),
            Brush::Capsule => self.size.x + self.size.y,
            Brush::Blade { w, h, d } => Vec3::new(w * 0.5, h, d).length(),
        };
        Vec3::splat(r)
    }

    /// Brush volume in m³, for checks and the soil-clump rule.
    pub fn volume(&self) -> f32 {
        use std::f32::consts::PI;
        match self.brush {
            Brush::Sphere => 4.0 / 3.0 * PI * self.size.x.powi(3),
            Brush::Box => 8.0 * self.size.x * self.size.y * self.size.z,
            Brush::Capsule => {
                let r = self.size.x;
                PI * r * r * (4.0 / 3.0 * r + 2.0 * self.size.y)
            }
            Brush::Blade { w, h, d } => w * h * d,
        }
    }
}

fn box_sdf(q: Vec3, half: Vec3) -> f32 {
    let d = q.abs() - half;
    d.max(Vec3::ZERO).length() + d.max_element().min(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_origin(brush: Brush, size: Vec3) -> Edit {
        Edit {
            brush,
            size,
            pos: WorldPos::default(),
            rot: Quat::IDENTITY,
            material: Material::Dirt,
            op: EditOp::Add,
            seq: 0,
        }
    }

    #[test]
    fn brush_distances_are_signed() {
        let s = at_origin(Brush::Sphere, Vec3::splat(1.0));
        assert!(s.brush_distance(Vec3::ZERO) < 0.0);
        assert!((s.brush_distance(Vec3::new(2.0, 0.0, 0.0)) - 1.0).abs() < 1e-6);
        let b = at_origin(Brush::Box, Vec3::new(1.0, 2.0, 3.0));
        assert!((b.brush_distance(Vec3::new(0.0, 3.0, 0.0)) - 1.0).abs() < 1e-6);
        assert!((b.brush_distance(Vec3::ZERO) + 1.0).abs() < 1e-6);
        let c = at_origin(Brush::Capsule, Vec3::new(0.5, 1.0, 0.0));
        assert!((c.brush_distance(Vec3::new(0.0, 2.0, 0.0)) - 0.5).abs() < 1e-6);
        let blade = at_origin(
            Brush::Blade {
                w: 3.0,
                h: 1.0,
                d: 0.5,
            },
            Vec3::ZERO,
        );
        assert!(blade.brush_distance(Vec3::new(0.0, 0.5, -0.25)) < 0.0);
        assert!(blade.brush_distance(Vec3::new(0.0, 0.5, 0.25)) > 0.0);
    }
}
