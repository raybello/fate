//! Seeded random number streams. All randomness in Fate comes from here.
//!
//! A stream is a `Pcg64Mcg` whose state is derived from `(world seed, stream
//! id)` with xxh3-128, so every subsystem gets an independent, reproducible
//! sequence on every platform.

use rand_pcg::Pcg64Mcg;
use xxhash_rust::xxh3::xxh3_128;

pub use rand_core::{Rng, SeedableRng};

/// Small per-body physics noise (for example contact jitter).
pub const PHYSICS_NOISE: u64 = 1;
/// Procedural world generation.
pub const WORLDGEN: u64 = 2;
/// Loot rolled locally in sandbox and solo modes. Never used for loot that
/// carries over; the server rolls that.
pub const LOOT_LOCAL: u64 = 3;
/// AI decisions (drones, enemies).
pub const AI: u64 = 4;
/// Scripted scenario inputs for the headless runner and benchmarks.
pub const SCENARIO: u64 = 5;
/// Terrain effects in the sim: where soil clumps from digging spawn (FATE-29).
pub const TERRAIN_FX: u64 = 6;

/// The generator for `(seed, stream_id)`. Identical on native and wasm.
pub fn stream(seed: u64, stream_id: u64) -> Pcg64Mcg {
    let mut key = [0u8; 16];
    key[..8].copy_from_slice(&seed.to_le_bytes());
    key[8..].copy_from_slice(&stream_id.to_le_bytes());
    Pcg64Mcg::new(xxh3_128(&key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_are_reproducible_and_independent() {
        let mut a = stream(42, WORLDGEN);
        let mut b = stream(42, WORLDGEN);
        let mut c = stream(42, AI);
        let mut d = stream(43, WORLDGEN);
        let xa: Vec<u64> = (0..8).map(|_| a.next_u64()).collect();
        let xb: Vec<u64> = (0..8).map(|_| b.next_u64()).collect();
        let xc: Vec<u64> = (0..8).map(|_| c.next_u64()).collect();
        let xd: Vec<u64> = (0..8).map(|_| d.next_u64()).collect();
        assert_eq!(xa, xb);
        assert_ne!(xa, xc);
        assert_ne!(xa, xd);
    }
}
