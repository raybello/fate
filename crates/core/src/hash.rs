//! Stable state hashing for determinism checks and golden replays.
//!
//! The hash is xxh3-64 over canonical little-endian bytes. Floats are hashed
//! by bit pattern, so `-0.0` and `0.0` differ and any drift shows up.

use xxhash_rust::xxh3::{Xxh3, xxh3_64};

/// xxh3-64 of `bytes`. Stable across platforms and releases of this crate.
pub fn state_hash(bytes: &[u8]) -> u64 {
    xxh3_64(bytes)
}

/// Incremental hasher that writes values in canonical little-endian form.
/// `StateHasher` fed the same bytes gives the same result as [`state_hash`].
#[derive(Default, Clone)]
pub struct StateHasher(Xxh3);

impl StateHasher {
    /// A fresh hasher.
    pub fn new() -> Self {
        Self(Xxh3::new())
    }
    /// Feeds raw bytes.
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.0.update(b);
        self
    }
    /// Feeds a `u32`, little-endian.
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.bytes(&v.to_le_bytes())
    }
    /// Feeds a `u64`, little-endian.
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.bytes(&v.to_le_bytes())
    }
    /// Feeds an `f32` by bit pattern, little-endian.
    pub fn f32(&mut self, v: f32) -> &mut Self {
        self.u32(v.to_bits())
    }
    /// Feeds a vector as x, y, z.
    pub fn vec3(&mut self, v: glam::Vec3) -> &mut Self {
        self.f32(v.x).f32(v.y).f32(v.z)
    }
    /// Feeds a quaternion as x, y, z, w.
    pub fn quat(&mut self, q: glam::Quat) -> &mut Self {
        self.f32(q.x).f32(q.y).f32(q.z).f32(q.w)
    }
    /// The 64-bit hash of everything fed so far.
    pub fn finish(&self) -> u64 {
        self.0.digest()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_matches_one_shot() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&7u32.to_le_bytes());
        bytes.extend_from_slice(&1.5f32.to_bits().to_le_bytes());
        let mut h = StateHasher::new();
        h.u32(7).f32(1.5);
        assert_eq!(h.finish(), state_hash(&bytes));
    }

    #[test]
    fn negative_zero_differs() {
        let mut a = StateHasher::new();
        let mut b = StateHasher::new();
        a.f32(0.0);
        b.f32(-0.0);
        assert_ne!(a.finish(), b.finish());
    }
}
