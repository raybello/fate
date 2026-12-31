//! Fate networking (spec 07b §1, FATE-54): the wire protocol, without I/O.
//!
//! - [`bits`]: the bit packer every message is written with.
//! - [`ack`]: seq/ack bookkeeping for the 9-byte datagram header.
//! - [`activity`]: the activity-state record a HUD reads (FATE-63).
//! - [`config`]: rates, budgets and quantisation from `data/net.ron`.
//! - [`entity`]: entity records, physical and quantised.
//! - [`interp`]: remote vehicle interpolation and local part wobble
//!   (FATE-58).
//! - `lobby` (feature `lobby`): the client's way from the queue into a
//!   match and on to its result (FATE-60, FATE-61).
//! - [`messages`]: the datagram header, Input, Ping, TimeSync and
//!   OwnVehicleState.
//! - [`predict`]: client prediction and reconciliation of your own
//!   vehicle, the tick clock and visual smoothing (FATE-57).
//! - [`snapshot`]: snapshot parts, delta-encoded against a baseline.
//! - [`session`]: both ends of a connection, bytes in and bytes out, with
//!   the baseline rings and the priority accumulator.
//! - [`events`]: the reliable events and the Join version check.
//! - [`sim_link`]: a simulated link for tests and the headless runner.
//! - [`synth`]: a synthetic match for benchmarks and docs.
//!
//! Sockets are FATE-55 (transport). See `docs/architecture/net-protocol.md`.

pub mod ack;
pub mod activity;
pub mod bits;
pub mod config;
pub mod entity;
pub mod events;
pub mod interp;
#[cfg(feature = "lobby")]
pub mod lobby;
pub mod messages;
#[cfg(feature = "game")]
pub mod netplay;
pub mod predict;
pub mod session;
pub mod sim_link;
pub mod snapshot;
pub mod synth;

pub use config::NetConfig;
pub use entity::{EntityKind, EntityState, NetEntity, NetId};
pub use messages::{NetMessage, PROTOCOL_VERSION};

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[fate_core::CRATE_NAME];

/// Decoding failed. Decoders never panic on bad input: every failure is one
/// of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    /// The datagram ended early.
    #[error("datagram ended early")]
    Eof,
    /// A field held an impossible value.
    #[error("invalid {0}")]
    Invalid(&'static str),
    /// A delta against a snapshot this end no longer holds.
    #[error("baseline tick {0} is not held")]
    MissingBaseline(u32),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "fate-net");
    }
}
