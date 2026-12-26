//! Fate game rules: vehicles, parts, damage, perks, loot and missions.
//!
//! This crate is a skeleton from FATE-8. See `docs/architecture/overview.md`
//! for where it sits in the dependency graph.

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[
    fate_core::CRATE_NAME,
    fate_sim::CRATE_NAME,
    fate_world::CRATE_NAME,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "fate-game");
    }
}
