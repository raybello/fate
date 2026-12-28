//! Fate developer tools: the `fate-sim-run` headless runner (FATE-16), the
//! `fate-tools docs-gen` reference-page generator and the `asset-check`
//! validator for game-ready glbs (FATE-95).
//!

/// The tools version string.
pub fn version() -> String {
    format!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
}

pub mod abilities_gen;
pub mod asset_check;
pub mod balance;
pub mod calib;
pub mod craft_gen;
pub mod credits_check;
pub mod damage_gen;
pub mod docs_gen;
pub mod excavator_gen;
pub mod garage_gen;
pub mod hollow_gen;
pub mod icons;
pub mod items_gen;
pub mod lod_gen;
pub mod loot_gen;
pub mod meta_gen;
pub mod mission_gen;
pub mod parts_gen;
pub mod perf;
pub mod render_gen;
pub mod replay;
pub mod runner;
pub mod settlement_gen;
pub mod stats_gen;
pub mod ui_gen;
pub mod vfx_gen;
pub mod weapons_gen;
pub mod world_saves_gen;

/// The physics glue and scenarios live in `fate-game` so the clients can
/// draw the same scenes; they are re-exported here for the runner.
pub use fate_game::{physics, scenarios};

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[
    fate_core::CRATE_NAME,
    fate_world::CRATE_NAME,
    fate_game::CRATE_NAME,
    fate_net::CRATE_NAME,
    fate_meta::CRATE_NAME,
    fate_meta_spacetime::CRATE_NAME,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_names_the_package() {
        assert!(version().starts_with("fate-tools "));
    }
}
