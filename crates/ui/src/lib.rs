//! Fate in-game UI (FATE-38): device-independent input with rebindable
//! bindings, and the HUD and menus drawn with egui.
//!
//! - [`settings`]: `data/settings.ron` bindings and options, saved by the client.
//! - [`input`]: keyboard, mouse and gamepad events in, action states out.
//! - [`theme`]: palette, type and panel helpers from `data/ui_theme.ron`.
//! - [`hud`]: the driving and combat HUD, from a plain [`hud::HudState`].
//! - [`activity`]: the group-activity HUD over it (FATE-62, FATE-63), from a
//!   plain [`activity::ActivityHud`].
//! - [`cinema`]: cutscene letterbox, subtitles and the skip hint (FATE-37).
//! - [`replay`]: the replay viewer's timeline, players and match state
//!   (FATE-64).
//! - [`menu`]: title, pause, settings, inventory, workbench, garage and
//!   credits, navigable by mouse, keyboard or gamepad; emits [`menu::UiEvent`]s.
//!
//! The crate depends only on `fate-core`: the client fills the HUD state from
//! the game and turns action states into the replayable `InputFrame`.

pub mod activity;
pub mod cinema;
pub mod feedback;
pub mod garage;
pub mod hud;
pub mod input;
pub mod map;
pub mod menu;
pub mod replay;
pub mod reticle;
pub mod roster;
pub mod settings;
pub mod silhouette;
pub mod theme;
pub mod workbench;

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[fate_core::CRATE_NAME];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "fate-ui");
    }
}
