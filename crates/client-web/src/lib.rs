//! Fate browser client, compiled to `wasm32-unknown-unknown` and loaded through
//! wasm-bindgen.
//!
//! This crate is a skeleton from FATE-8. It builds as a `cdylib` for the browser
//! and as an `rlib` so native tests can link it.

/// The client's version string, for the loading screen and bug reports.
pub fn version() -> String {
    format!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
}

/// Browser entry points.
#[cfg(target_arch = "wasm32")]
mod web {
    use wasm_bindgen::prelude::*;

    /// Returns the client version to JavaScript.
    #[wasm_bindgen(js_name = version)]
    pub fn js_version() -> String {
        super::version()
    }
}

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[
    fate_core::CRATE_NAME,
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
    fn version_names_the_package() {
        assert!(version().starts_with("fate-client-web "));
    }
}
