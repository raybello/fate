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
    /// A cone with its apex at the edit position, opening along local +y to
    /// a base of radius `size.x` at height `size.y` (FATE-133): a crater
    /// funnel, or, turned over, a drill bit.
    Cone,
    /// A swept capsule (FATE-133): radius `size.x` around the segment from
    /// the edit position `size.y` metres along local −z (forward). One stroke
    /// of a bucket or drill; a tool path is a run of strokes.
    Stroke,
    /// A detached island's removal (FATE-133): clears the solid LOD 0 samples
    /// connected to the sample at the edit position, within a box of
    /// half-extents `size` around it, in each chunk that holds that sample.
    /// Only the simulation makes these ([`crate::WorldData::detached_islands`]):
    /// no tool or client may, and a server must refuse one from a client.
    Island,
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
    /// Tool strength for a Remove (FATE-133): samples of a material harder
    /// than this stay (`data/terrain_edits.ron` `hardness`). [`FULL_STRENGTH`]
    /// removes everything, as every edit before FATE-133 did.
    ///
    /// Not serialised with the edit, so replays recorded before FATE-133 keep
    /// their byte layout: a replay carries a strength in
    /// `TerrainEvent::ToolEdit`, a save in byte 15 of its record.
    #[serde(skip, default = "full_strength")]
    pub strength: u8,
}

/// An explosion crater (FATE-133): the edits a blast of `energy_kj` makes at
/// `pos`, `depth_m` below the nearest surface (0 or less on or above it).
///
/// The radius is `r = k·E^(1/3)` (`data/terrain_edits.ron` `craters`). On
/// the surface the bowl is a spherical cap of chord radius `r` and depth
/// `h = depth_ratio·r`: a sphere of radius `R = (r² + h²) / 2h` centred
/// `R − h` above `pos`, removed, then a ring of rim mounds added. Deeper than
/// `cavity_depth_ratio·r` it is a closed sphere cavity of radius `r`.
pub fn crater(pos: WorldPos, energy_kj: f32, depth_m: f32) -> Crater {
    let c = crate::tuning::EditTuning::builtin().craters;
    let r = (c.radius_per_cbrt_kj * libm::cbrtf(energy_kj.max(0.0)))
        .clamp(c.min_radius_m, c.max_radius_m);
    let mut edits = Vec::new();
    if depth_m > c.cavity_depth_ratio * r {
        edits.push(Edit::sphere(pos, r, EditOp::Remove, Material::Air));
        return Crater {
            radius: r,
            cavity: true,
            edits,
        };
    }
    let h = c.depth_ratio * r;
    let big = (r * r + h * h) / (2.0 * h);
    let centre = WorldPos::new(pos.chunk, pos.local + Vec3::new(0.0, big - h, 0.0));
    edits.push(Edit::sphere(centre, big, EditOp::Remove, Material::Air));
    let rim = c.rim_ratio * r;
    for i in 0..c.rim_count {
        // Evenly spaced, with libm's sin and cos (the FATE-50 rule).
        let a = std::f32::consts::TAU * i as f32 / c.rim_count as f32;
        let at = WorldPos::new(
            pos.chunk,
            pos.local + Vec3::new(libm::cosf(a) * r, 0.0, libm::sinf(a) * r),
        );
        edits.push(Edit::sphere(at, rim, EditOp::Add, Material::Dirt));
    }
    Crater {
        radius: r,
        cavity: false,
        edits,
    }
}

/// What [`crater`] makes.
#[derive(Clone, Debug, PartialEq)]
pub struct Crater {
    /// Crater radius, m.
    pub radius: f32,
    /// A closed cavity (an underground blast) rather than a bowl.
    pub cavity: bool,
    /// The edits, in order: the bowl or cavity, then the rim.
    pub edits: Vec<Edit>,
}

/// The strength that ignores hardness: every material gives way.
pub const FULL_STRENGTH: u8 = 255;

fn full_strength() -> u8 {
    FULL_STRENGTH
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
            strength: FULL_STRENGTH,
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
            strength: FULL_STRENGTH,
        }
    }

    /// A cone of base radius `r` and height `h`, apex at `pos`, opening along
    /// `rot · +Y` (FATE-133).
    pub fn cone(pos: WorldPos, rot: Quat, r: f32, h: f32, op: EditOp, material: Material) -> Self {
        Self {
            brush: Brush::Cone,
            size: Vec3::new(r, h, 0.0),
            pos,
            rot,
            material,
            op,
            seq: 0,
            strength: FULL_STRENGTH,
        }
    }

    /// One tool stroke (FATE-133): radius `r` around the segment from `from`
    /// to `to`. A stroke of zero length is a sphere.
    pub fn stroke(from: WorldPos, to: WorldPos, r: f32, op: EditOp, material: Material) -> Self {
        let d = (to.chunk - from.chunk).as_vec3() * fate_core::CHUNK_SIZE + (to.local - from.local);
        let len = d.length();
        let rot = if len > 1e-6 {
            Quat::from_rotation_arc(Vec3::NEG_Z, d / len)
        } else {
            Quat::IDENTITY
        };
        Self {
            brush: Brush::Stroke,
            size: Vec3::new(r, len, 0.0),
            pos: from,
            rot,
            material,
            op,
            seq: 0,
            strength: FULL_STRENGTH,
        }
    }

    /// The removal of the island piece holding the sample at `seed`, within
    /// half-extents `half` of it ([`Brush::Island`]). The simulation's only.
    pub(crate) fn island(seed: WorldPos, half: Vec3) -> Self {
        Self {
            brush: Brush::Island,
            size: half,
            pos: seed,
            rot: Quat::IDENTITY,
            material: Material::Air,
            op: EditOp::Remove,
            seq: 0,
            strength: FULL_STRENGTH,
        }
    }

    /// This edit with tool `strength` (see [`Edit::strength`]).
    pub fn with_strength(mut self, strength: u8) -> Self {
        self.strength = strength;
        self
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
            Brush::Cone => {
                let hh = self.size.y * 0.5;
                capped_cone_sdf(q - Vec3::new(0.0, hh, 0.0), hh, 0.0, self.size.x)
            }
            Brush::Stroke => {
                let z = q.z.clamp(-self.size.y, 0.0);
                (q - Vec3::new(0.0, 0.0, z)).length() - self.size.x
            }
            // Its box: the region the flood fill may reach.
            Brush::Island => box_sdf(q, self.size),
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
            Brush::Cone => (self.size.x * self.size.x + self.size.y * self.size.y).sqrt(),
            Brush::Stroke => self.size.x + self.size.y,
            Brush::Island => return self.size,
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
            Brush::Cone => PI * self.size.x * self.size.x * self.size.y / 3.0,
            Brush::Stroke => {
                let r = self.size.x;
                PI * r * r * (4.0 / 3.0 * r + self.size.y)
            }
            // An upper bound: the box the island piece lies in.
            Brush::Island => 8.0 * self.size.x * self.size.y * self.size.z,
        }
    }
}

/// The exact signed distance to a capped cone centred on the origin along
/// y, radius `r1` at `y = −h` and `r2` at `y = +h` (Quilez's exact form).
fn capped_cone_sdf(p: Vec3, h: f32, r1: f32, r2: f32) -> f32 {
    use fate_core::Vec2;
    let q = Vec2::new(Vec2::new(p.x, p.z).length(), p.y);
    let k1 = Vec2::new(r2, h);
    let k2 = Vec2::new(r2 - r1, 2.0 * h);
    let ca = Vec2::new(
        q.x - q.x.min(if q.y < 0.0 { r1 } else { r2 }),
        q.y.abs() - h,
    );
    let cb = q - k1 + k2 * ((k1 - q).dot(k2) / k2.dot(k2)).clamp(0.0, 1.0);
    let s = if cb.x < 0.0 && ca.y < 0.0 { -1.0 } else { 1.0 };
    s * ca.dot(ca).min(cb.dot(cb)).sqrt()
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
            strength: FULL_STRENGTH,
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
