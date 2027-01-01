//! Fate developer tools: the `fate-sim-run` headless runner (FATE-16), the
//! `fate-tools docs-gen` reference-page generator and the `asset-check`
//! validator for game-ready glbs (FATE-95).
//!

/// The tools version string.
pub fn version() -> String {
    format!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
}

pub mod asset_check;
pub mod balance;
pub mod calib;
pub mod credits_check;
pub mod dev_match;
pub mod docs_gen;
pub mod icons;
pub mod material_bake;
pub mod mesh_opt;
pub mod orchestrator;
pub mod perf;
pub mod replay_check;
pub mod runner;
pub mod visual;

// The docs-gen generators: every `src/*_gen.rs` (FATE-134; see build.rs).
include!(concat!(env!("OUT_DIR"), "/generators.rs"));

/// The physics glue and scenarios live in `fate-game` so the clients can
/// draw the same scenes; they are re-exported here for the runner.
pub use fate_game::{physics, scenarios};
/// The replay codec, in its own crate so the servers can write replays too.
pub use fate_replay as replay;

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_names_the_package() {
        assert!(version().starts_with("fate-tools "));
    }
}
