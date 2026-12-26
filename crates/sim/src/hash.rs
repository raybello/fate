//! Stable state hashing shared by every backend.
//!
//! The hash is xxh3-64 over the little-endian bit patterns of each live body's
//! handle, position, rotation, linear and angular velocity, in handle order.
//! Bit patterns, not values, so `-0.0` and `0.0` differ and any drift shows up.
//! The bytes go through `fate_core::hash::StateHasher`, the project-wide hasher.

use fate_core::hash::StateHasher as CoreHasher;

use crate::types::{BodyHandle, BodyState};

/// Incremental hasher over body states.
#[derive(Default)]
pub struct StateHasher(CoreHasher);

impl StateHasher {
    /// A fresh hasher.
    pub fn new() -> Self {
        Self(CoreHasher::new())
    }

    /// Feeds one body. Call in ascending handle order.
    pub fn body(&mut self, h: BodyHandle, s: &BodyState) {
        self.0
            .u32(h.0)
            .vec3(s.pos)
            .quat(s.rot)
            .vec3(s.lin_vel)
            .vec3(s.ang_vel);
    }

    /// The final 64-bit hash.
    pub fn finish(&self) -> u64 {
        self.0.finish()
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
