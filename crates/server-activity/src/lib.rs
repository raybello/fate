//! Fate activity server: hosts one instanced activity, authoritative at a
//! fixed 60 Hz for up to 30 players (FATE-56).
//!
//! [`ActivityServer`] owns the simulation and ticks it from the players'
//! inputs. It talks to them through a [`Link`]; [`loopback`] is the
//! in-process one, until the protocol and transport crates land (FATE-54,
//! FATE-55). See `docs/architecture/server-activity.md`.

pub mod aim_watch;
pub mod clock;
pub mod door;
pub mod input_queue;
pub mod lagcomp;
pub mod lifecycle;
pub mod link;
pub mod loopback;
pub mod metrics;
pub mod netlink;
pub mod report;
pub mod rules;
pub mod server;
pub mod session;
pub mod summary;
pub mod upload;

pub use link::{InputPacket, Link, LinkEvent, Snapshot};
pub use server::{ActivityServer, MAX_PLAYERS, Standing};

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[
    fate_core::CRATE_NAME,
    fate_world::CRATE_NAME,
    fate_game::CRATE_NAME,
    fate_net::CRATE_NAME,
    fate_replay::CRATE_NAME,
    fate_meta::CRATE_NAME,
    fate_meta_spacetime::CRATE_NAME,
    fate_transport::CRATE_NAME,
];

/// The version line `--version` prints.
pub fn version_line() -> String {
    format!(
        "{} {} (links {})",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION"),
        INTERNAL_DEPS.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_line_names_the_package() {
        assert!(version_line().starts_with("fate-server-activity "));
    }
}
