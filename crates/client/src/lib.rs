//! The game client both clients share (FATE-157): the demo scene ([`demo::Demo`]),
//! its cameras, HUD, drawing, screens and persistence. `fate-client-web` wraps
//! it for the browser and `fate-client-native` for the desktop; both used to
//! compile `demo.rs` by path.
//!
//! Client-only: it links render, audio and ui, so no server or tool may depend
//! on it (`crates/tools/tests/dependency_rules.rs`).

pub mod demo;

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[
    fate_core::CRATE_NAME,
    fate_sim::CRATE_NAME,
    fate_world::CRATE_NAME,
    fate_game::CRATE_NAME,
    fate_net::CRATE_NAME,
    fate_render::CRATE_NAME,
    fate_audio::CRATE_NAME,
    fate_ui::CRATE_NAME,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_the_package() {
        assert_eq!(CRATE_NAME, "fate-client");
    }
}
