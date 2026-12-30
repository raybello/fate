//! Fate simulation crate.
//!
//! Today this holds the engine-agnostic physics wrapper (spec 06a §3): plain-data
//! descriptions in [`types`], the [`PhysicsWorld`] trait, and the Rapier backend
//! [`RapierWorld`] behind the default `rapier` feature, and [`vehicle`]:
//! vehicles assembled from part data and glTF models (FATE-22). Damage and
//! the ECS glue come in later items.
//!
//! ```
//! use fate_sim::*;
//! use glam::Vec3;
//!
//! let mut world = RapierWorld::new();
//! let ball = world.add_body(&BodyDesc { pos: Vec3::new(0.0, 10.0, 0.0), ..Default::default() });
//! world.add_collider(ball, &ColliderDesc::new(Shape::Ball(0.5)));
//!
//! let cfg = StepConfig::default(); // 60 Hz, 4 substeps
//! let mut events = Vec::new();
//! for _ in 0..60 {
//!     world.step(&cfg, &mut events);
//! }
//! let fell = 10.0 - world.body_state(ball).pos.y;
//! assert!((fell - 4.905).abs() < 0.05);
//! ```

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[fate_core::CRATE_NAME];

pub mod bench;
pub mod cargo;
pub mod drivetrain;
pub mod energy;
pub mod hash;
pub mod prepared;
pub mod tire;
pub mod types;
pub mod vehicle;
pub mod world;

#[cfg(feature = "jolt")]
mod jolt_world;
#[cfg(feature = "rapier")]
mod rapier_world;

#[cfg(feature = "jolt")]
pub use jolt_world::{JoltOptions, JoltWorld};
pub use prepared::PreparedCollider;
#[cfg(feature = "rapier")]
pub use rapier_world::{RapierOptions, RapierRewind, RapierWorld};
pub use types::*;
pub use world::PhysicsWorld;
