//! Fate core: the fixed 60 Hz time step, the ECS app shell, math re-exports,
//! seeded RNG streams and stable state hashing. Every other crate builds on it.
//!
//! The loop: [`App::run_frame`] feeds real frame time to a [`FixedStep`]
//! accumulator, runs the returned number of fixed ticks (each one copies
//! [`Transform`] into [`PrevTransform`], then runs `FixedPreUpdate`,
//! `FixedUpdate` and `FixedPostUpdate`), and finally runs the frame schedule,
//! where rendering reads [`FrameTime::alpha`] and calls [`interp`].
//!
//! See `docs/architecture/core.md` for diagrams and the determinism rules.

pub mod app;
pub mod audio;
pub mod credits;
pub mod credits_files;
pub mod grain;
pub mod hash;
pub mod input;
pub mod jobs;
pub mod lods;
pub mod orbit_rig;
pub mod origin;
pub mod presentation;
pub mod prof;
pub mod rng;
pub mod settings;
pub mod slice;
pub mod time;
pub mod transform;
pub mod vfx;
pub mod visual;

pub use app::{
    App, FixedMain, FixedPostUpdate, FixedPreUpdate, FixedUpdate, Frame, FrameTime, TickStart,
};
pub use input::{CurrentInputs, InputFrame, InputLog};
pub use jobs::{JobHandle, JobPool};
pub use origin::{CHUNK_SIZE, FloatingOrigin, WorldOrigin, WorldPos, chunk_offset};
pub use slice::Slice;
pub use time::{DT, DT_F64, FixedStep, MAX_STEPS_PER_FRAME, TICK_HZ, Tick};
pub use transform::{PrevTransform, Transform, interp};

/// Math types. Everything in Fate uses glam: SI units, right-handed, Y-up,
/// vehicle forward −Z.
pub mod math {
    pub use glam::*;
}
pub use glam::{Affine3A, DVec3, IVec3, Mat3, Mat4, Quat, Vec2, Vec3, Vec4};

/// Re-export of the ECS crate, so dependants use the same version.
pub use bevy_ecs;

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "fate-core");
    }
}
