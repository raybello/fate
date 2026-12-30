//! `fate-meta`: the meta-game persistence interface (FATE-42, spec 07a §1).
//!
//! The game, the tools and the servers reach accounts, inventory, items,
//! perk rolls, crafting, garages, settlements, world edit logs and
//! matchmaking only through [`MetaStore`]. Each backend is one adapter crate:
//! `fate-meta-memory` (tests, sandbox, balance simulation),
//! `fate-meta-spacetime` (FATE-43) and, if ever needed, Postgres (ADR 0010).
//! Every adapter must pass [`conformance::run`] (feature `conformance`).
//!
//! See `docs/architecture/meta.md`.

pub mod audit;
pub mod chips;
pub mod content;
pub mod craft;
pub mod engine;
pub mod error;
pub mod ids;
pub mod lobby;
pub mod loot;
pub mod matchmaking;
pub mod mmr;
pub mod rules;
pub mod signing;
pub mod store;
pub mod types;
pub mod wire;

#[cfg(feature = "conformance")]
pub mod conformance;

pub use error::MetaError;
pub use ids::*;
pub use matchmaking::*;
pub use rules::{
    ArchetypeDef, Catalog, Clock, Drop, EconomyFile, ItemKind, LootRoller, MetaRules, ProjectDef,
    RollRequest, ServerVerifier, VehicleClassDef,
};
pub use store::{BoxStream, MetaAdmin, MetaStore};
pub use types::*;

/// This crate's package name.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Internal crates this one depends on (docs/architecture/overview.md).
pub const INTERNAL_DEPS: &[&str] = &[];
