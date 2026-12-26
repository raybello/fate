//! Fate core: the fixed 60 Hz time step, the ECS app shell, math re-exports, seeded RNG streams and stable state hashing. Every other crate builds on it.
//!
//! This crate is a skeleton from FATE-8. See `docs/architecture/overview.md`
//! for where it sits in the dependency graph.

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
