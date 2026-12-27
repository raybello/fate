//! Fate audio engine (FATE-39, spec 06b §19): a small mixer with 32 voices,
//! priorities, 3D panning, distance attenuation and four buses, and every
//! sound synthesised in code ([`synth`]). The clients feed it a [`Scene`]
//! each frame and the game's `AudioEvent`s, and an audio callback (cpal on
//! macOS and Windows, Web Audio on the web) pulls samples with
//! [`Mixer::render`]. See `docs/architecture/audio.md`.

pub mod config;
pub mod dsp;
pub mod mixer;
pub mod synth;

pub use config::AudioConfig;
pub use mixer::{Bus, Listener, Mixer, Scene, VehicleSound};
pub use synth::Ground;

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[fate_core::CRATE_NAME];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "fate-audio");
    }
}
