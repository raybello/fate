//! Fate native client for Windows, macOS and Linux.
//!
//! This binary is a skeleton from FATE-8; for now it only prints its version.

// Package names of the internal crates this crate depends on, in
// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
const INTERNAL_DEPS: &[&str] = &[
    fate_core::CRATE_NAME,
    fate_world::CRATE_NAME,
    fate_game::CRATE_NAME,
    fate_net::CRATE_NAME,
    fate_render::CRATE_NAME,
    fate_audio::CRATE_NAME,
    fate_ui::CRATE_NAME,
];

fn version_line() -> String {
    format!(
        "{} {} (links {})",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION"),
        INTERNAL_DEPS.join(", ")
    )
}

fn main() {
    println!("{}", version_line());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_line_names_the_package() {
        assert!(version_line().starts_with("fate-client-native "));
    }
}
