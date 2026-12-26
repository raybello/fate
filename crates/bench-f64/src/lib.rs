//! `RapierF64World`: the [`fate_sim::PhysicsWorld`] trait over `rapier3d-f64`, for
//! the FATE-19 large-world precision study.
//!
//! The source is `crates/sim/src/rapier_world.rs` with f32↔f64 conversion at the
//! trait boundary. The trait itself stays f32: positions cross the seam as f32, so
//! this measures what double-precision *internals* cost and buy. It is not a
//! drop-in for a full f64 pipeline, which would also need f64 types in the trait,
//! the ECS and the network format.

#![allow(missing_docs, clippy::all)]

mod rapier_f64;

pub use rapier_f64::{RapierOptions, RapierWorld as RapierF64World};
