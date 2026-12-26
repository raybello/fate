//! Large-world coordinates: the floating origin (spec 06a §10, FATE-19).
//!
//! The simulation runs in f32 metres around a movable origin. [`WorldOrigin`]
//! says where that origin is, in whole chunks. When the focus (the player's
//! vehicle) drifts more than [`FloatingOrigin::threshold`] metres from it, every
//! body, the camera and chunk transforms move back by a whole number of chunks,
//! and the origin moves forward by the same amount. [`WorldPos`] is the absolute
//! form used in saves and on the network: i64 chunk coordinates plus an f32
//! offset inside the chunk (conventions page 05).

use bevy_ecs::resource::Resource;
use glam::{I64Vec3, IVec3, Vec3};
use serde::{Deserialize, Serialize};

/// Chunk edge in metres: 32 voxels of 0.5 m (design plan, world section).
pub const CHUNK_SIZE: f32 = 16.0;

/// Where the simulation origin sits in the world, in chunk units.
#[derive(Resource, Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorldOrigin(pub IVec3);

impl WorldOrigin {
    /// The absolute position of a sim-space point.
    pub fn to_world(self, local: Vec3) -> WorldPos {
        WorldPos::new(self.0.as_i64vec3(), local)
    }

    /// The sim-space position of an absolute point. Exact while the point is
    /// within a few kilometres of this origin.
    pub fn to_local(self, p: WorldPos) -> Vec3 {
        let d = p.chunk - self.0.as_i64vec3();
        d.as_vec3() * CHUNK_SIZE + p.local
    }
}

/// The floating-origin rule: when to shift and by how much.
#[derive(Resource, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloatingOrigin {
    /// Shift when the focus is farther than this from the origin, in metres
    /// (06a §10: 1,024 m).
    pub threshold: f32,
}

impl Default for FloatingOrigin {
    fn default() -> Self {
        Self { threshold: 1024.0 }
    }
}

impl FloatingOrigin {
    /// The shift, in whole chunks, that brings `focus` (sim space) back near the
    /// origin, or `None` while it is within the threshold. Each axis is rounded
    /// to the nearest chunk, so the focus lands within half a chunk of the origin.
    /// Deterministic: it only uses comparisons and rounding.
    pub fn shift_for(&self, focus: Vec3) -> Option<IVec3> {
        if focus.length_squared() <= self.threshold * self.threshold {
            return None;
        }
        let chunks = (focus / CHUNK_SIZE).round();
        Some(chunks.as_ivec3())
    }
}

/// The sim-space offset, in metres, of a shift of `chunks`. Exact: whole chunks
/// of 16 m are representable in f32 up to 2²⁴ m.
pub fn chunk_offset(chunks: IVec3) -> Vec3 {
    chunks.as_vec3() * CHUNK_SIZE
}

/// An absolute world position: a chunk and an offset inside it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorldPos {
    /// Chunk coordinates.
    pub chunk: I64Vec3,
    /// Offset from the chunk's corner, normalised to `[0, CHUNK_SIZE)` on each axis.
    pub local: Vec3,
}

impl WorldPos {
    /// Builds a normalised position from a chunk and any offset.
    pub fn new(chunk: I64Vec3, offset: Vec3) -> Self {
        let whole = (offset / CHUNK_SIZE).floor();
        Self {
            chunk: chunk + whole.as_i64vec3(),
            local: offset - whole * CHUNK_SIZE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_shift_inside_the_threshold() {
        let f = FloatingOrigin::default();
        assert_eq!(f.shift_for(Vec3::new(0.0, 0.0, -1023.0)), None);
        assert_eq!(f.shift_for(Vec3::new(700.0, 0.0, -700.0)), None);
    }

    #[test]
    fn shift_snaps_to_whole_chunks() {
        let f = FloatingOrigin::default();
        let s = f.shift_for(Vec3::new(3.0, 0.4, -1030.0)).expect("shift");
        assert_eq!(s, IVec3::new(0, 0, -64));
        let left = Vec3::new(3.0, 0.4, -1030.0) - chunk_offset(s);
        assert!(left.abs().max_element() <= CHUNK_SIZE * 0.5);
    }

    #[test]
    fn world_positions_round_trip() {
        let o = WorldOrigin(IVec3::new(0, 0, -1250));
        let local = Vec3::new(1.5, 0.4, -7.25);
        let w = o.to_world(local);
        assert!(w.local.min_element() >= 0.0 && w.local.max_element() < CHUNK_SIZE);
        assert_eq!(o.to_local(w), local);
        // 20 km out, the absolute form keeps millimetres.
        assert_eq!(w.chunk.z, -1250 - 1);
    }
}
