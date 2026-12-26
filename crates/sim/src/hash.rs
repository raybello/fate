//! Stable state hashing shared by every backend.
//!
//! The hash is xxh3-64 over the little-endian bit patterns of each live body's
//! handle, position, rotation, linear and angular velocity, in handle order.
//! Bit patterns, not values, so `-0.0` and `0.0` differ and any drift shows up.
//! FATE-11 adds `fate_core::hash::state_hash` with the same algorithm; this module
//! will forward to it once that lands.

use xxhash_rust::xxh3::Xxh3;

use crate::types::{BodyHandle, BodyState};

/// Incremental hasher over body states.
#[derive(Default)]
pub struct StateHasher(Xxh3);

impl StateHasher {
    /// A fresh hasher.
    pub fn new() -> Self {
        Self(Xxh3::new())
    }

    /// Feeds one body. Call in ascending handle order.
    pub fn body(&mut self, h: BodyHandle, s: &BodyState) {
        self.0.update(&h.0.to_le_bytes());
        let floats = [
            s.pos.x,
            s.pos.y,
            s.pos.z,
            s.rot.x,
            s.rot.y,
            s.rot.z,
            s.rot.w,
            s.lin_vel.x,
            s.lin_vel.y,
            s.lin_vel.z,
            s.ang_vel.x,
            s.ang_vel.y,
            s.ang_vel.z,
        ];
        for f in floats {
            self.0.update(&f.to_bits().to_le_bytes());
        }
    }

    /// The final 64-bit hash.
    pub fn finish(&self) -> u64 {
        self.0.digest()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Quat, Vec3};

    #[test]
    fn hash_is_stable_and_sensitive() {
        let s = BodyState {
            pos: Vec3::new(1.0, 2.0, 3.0),
            rot: Quat::IDENTITY,
            ..Default::default()
        };
        let mut a = StateHasher::new();
        a.body(BodyHandle(0), &s);
        let mut b = StateHasher::new();
        b.body(BodyHandle(0), &s);
        assert_eq!(a.finish(), b.finish());
        let mut c = StateHasher::new();
        c.body(BodyHandle(1), &s);
        assert_ne!(a.finish(), c.finish());
    }
}
