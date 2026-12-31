//! The game client both clients share (FATE-157): the demo scene ([`demo::Demo`]),
//! its cameras, HUD, drawing, screens and persistence. `fate-client-web` wraps
//! it for the browser and `fate-client-native` for the desktop; both used to
//! compile `demo.rs` by path.
//!
//! Client-only: it links render, audio and ui, so no server or tool may depend
//! on it (`crates/tools/tests/dependency_rules.rs`).

pub mod demo;
