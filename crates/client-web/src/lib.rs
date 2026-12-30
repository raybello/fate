//! Fate browser client, compiled to `wasm32-unknown-unknown` and loaded through
//! wasm-bindgen.
//!
//! Phase 0 (FATE-17): `start(canvas_id)` creates a renderer on the canvas
//! (WebGPU when the browser has it, WebGL2 otherwise), builds a scenario from
//! `fate-game` and runs it from a `requestAnimationFrame` loop. URL flags:
//!
//! - `?backend=webgl2` forces the WebGL2 fallback on a WebGPU browser;
//! - `?scene=smoke.drop` picks another scenario, `?seed=N` its seed;
//! - `?preset=low|medium|high` picks the graphics preset (FATE-30);
//! - `?time=cycle|0..24|noon|dusk` runs, freezes, or picks the lighting;
//! - `?flash=1` runs the post-slot flash in `render.showcase`;
//! - `?play=1` drives the scenario's vehicle from the keyboard, mouse or a
//!   gamepad (FATE-38); a click on the canvas locks the pointer;
//! - `?hud=game|demo|off` picks the HUD's values (live, representative, none);
//! - `?menu=<screen>` opens a menu screen (`title`, `pause`, `controls`, ...).
//!
//! Settings save to `localStorage["fate.settings"]` as RON.
//!
//! It builds as a `cdylib` for the browser and as an `rlib` so native tests
//! can link it. `scripts/web-build.sh` produces `dist/web`.

#[cfg(feature = "render")]
pub mod demo;

#[cfg(target_arch = "wasm32")]
mod account;
#[cfg(target_arch = "wasm32")]
mod bench;
#[cfg(all(target_arch = "wasm32", feature = "render"))]
pub mod idb;
#[cfg(all(target_arch = "wasm32", feature = "render"))]
mod sim_models;
#[cfg(all(target_arch = "wasm32", feature = "render"))]
mod web_audio;

#[cfg(all(target_arch = "wasm32", feature = "threads"))]
pub use wasm_bindgen_rayon::init_thread_pool;

/// The client's version string, for the loading screen and bug reports.
pub fn version() -> String {
    format!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
}

#[path = "playtest.rs"]
mod playtest;
pub use playtest::Playtest;

/// Options read from the page URL's query string.
#[derive(Clone, Debug, PartialEq)]
pub struct UrlOptions {
    /// Force WebGL2 (`backend=webgl2`).
    pub force_webgl2: bool,
    /// Scenario id (`scene=`).
    pub scene: String,
    /// World seed (`seed=`).
    pub seed: u64,
    /// Graphics preset (`preset=`).
    pub preset: String,
    /// Time of day (`time=`).
    pub time: String,
    /// Local irradiance quality (`gi=off|low|high`).
    pub gi: Option<String>,
    /// Post-slot flash in the showcase (`flash=1`).
    pub flash: bool,
    /// Drive the vehicle (`play=1`).
    pub play: bool,
    /// HUD values: `game`, `demo` or `off` (`hud=`).
    pub hud: String,
    /// Menu screen to open (`menu=`).
    pub menu: Option<String>,
    /// Playtest build (`playtest=1`): scene, play mode and menu from
    /// `data/playtest.ron` unless given in the URL.
    pub playtest: bool,
    /// Play without saves, as when IndexedDB is unavailable (`saves=off`;
    /// for testing that path).
    pub saves_off: bool,
    /// Draw every model in full at any distance (`lods=off`, FATE-127), to
    /// compare with the LODs.
    pub lods_off: bool,
    /// Draw the ground past LOD 0 or not (`far=on` / `far=off`, FATE-128),
    /// whatever `far_terrain` in `data/graphics.ron` says, to compare.
    pub far: Option<bool>,
    /// A scripted account in a store in memory, instead of the player's
    /// saves (`account=workbench`, FATE-136: the workbench captures).
    pub account: Option<String>,
    /// Join an activity server (FATE-57): `join=host:port` of its
    /// WebTransport endpoint; `scene=` must name the match's scene.
    pub join: Option<String>,
    /// The server's WebSocket port (`join_ws=`; default the WebTransport
    /// port + 1).
    pub join_ws: Option<u16>,
    /// The dev certificate's SHA-256 (`hash=`).
    pub join_hash: Option<String>,
    /// The join token (`token=`).
    pub join_token: String,
}

impl UrlOptions {
    /// Parses `?a=b&c=d` pairs; unknown keys are ignored.
    pub fn parse(query: &str) -> Self {
        let mut o = Self {
            force_webgl2: false,
            scene: "smoke.pickup1".into(),
            seed: 1,
            preset: "medium".into(),
            time: String::new(),
            gi: None,
            flash: false,
            play: false,
            hud: "game".into(),
            menu: None,
            playtest: false,
            saves_off: false,
            lods_off: false,
            far: None,
            account: None,
            join: None,
            join_ws: None,
            join_hash: None,
            join_token: "web".into(),
        };
        for pair in query.trim_start_matches('?').split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            match k {
                "backend" => o.force_webgl2 = v.eq_ignore_ascii_case("webgl2"),
                "scene" if !v.is_empty() => o.scene = v.to_string(),
                "seed" => o.seed = v.parse().unwrap_or(1),
                "preset" if !v.is_empty() => o.preset = v.to_ascii_lowercase(),
                "time" if !v.is_empty() => o.time = v.to_ascii_lowercase(),
                "gi" if !v.is_empty() => o.gi = Some(v.to_ascii_lowercase()),
                "flash" => o.flash = v != "0",
                "play" => o.play = v != "0",
                "hud" if !v.is_empty() => o.hud = v.to_ascii_lowercase(),
                // `menu=none`: no menu (a playtest build skipping its title).
                "menu" if v.eq_ignore_ascii_case("none") => o.menu = None,
                "menu" if !v.is_empty() => o.menu = Some(v.to_ascii_lowercase()),
                "playtest" => o.playtest = v != "0",
                "saves" => o.saves_off = v.eq_ignore_ascii_case("off"),
                "lods" => o.lods_off = v.eq_ignore_ascii_case("off"),
                "far" => o.far = Some(!v.eq_ignore_ascii_case("off")),
                "account" if !v.is_empty() => o.account = Some(v.to_ascii_lowercase()),
                "join" if !v.is_empty() => {
                    o.join = Some(v.to_string());
                    o.play = true;
                }
                "join_ws" => o.join_ws = v.parse().ok(),
                "hash" if !v.is_empty() => o.join_hash = Some(v.to_string()),
                "token" if !v.is_empty() => o.join_token = v.to_string(),
                _ => {}
            }
        }
        if o.playtest {
            let p = Playtest::builtin();
            let q = query.trim_start_matches('?');
            let has = |k: &str| q.split('&').any(|kv| kv.split('=').next() == Some(k));
            if !has("scene") {
                o.scene = p.scene();
            }
            if !has("play") {
                o.play = p.play;
            }
            if !has("menu") && p.title_menu {
                o.menu = Some("title".into());
            }
        }
        o
    }
}

#[cfg(all(target_arch = "wasm32", feature = "render"))]
mod rehearse;
/// Browser entry points.
#[cfg(all(target_arch = "wasm32", feature = "render"))]
mod web;

/// Returns the client version to JavaScript.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = version)]
pub fn js_version() -> String {
    version()
}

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
    #[cfg(feature = "render")]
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

    #[test]
    fn url_flags_parse() {
        let d = UrlOptions::parse("");
        assert!(!d.force_webgl2);
        assert_eq!(d.scene, "smoke.pickup1");
        assert!(!d.saves_off);
        assert!(UrlOptions::parse("?saves=OFF").saves_off);
        assert_eq!(d.account, None);
        assert_eq!(
            UrlOptions::parse("?account=workbench").account.as_deref(),
            Some("workbench")
        );
        let o = UrlOptions::parse("?backend=webgl2&scene=smoke.drop&seed=9&x");
        assert!(o.force_webgl2);
        assert_eq!((o.scene.as_str(), o.seed), ("smoke.drop", 9));
        let p = UrlOptions::parse("?preset=LOW&time=dusk&flash=1");
        assert_eq!(
            (p.preset.as_str(), p.time.as_str(), p.flash),
            ("low", "dusk", true)
        );
        let u = UrlOptions::parse("?play=1&hud=DEMO&menu=controls");
        assert!(u.play);
        assert_eq!(
            (u.hud.as_str(), u.menu.as_deref()),
            ("demo", Some("controls"))
        );
        assert_eq!((d.play, d.hud.as_str(), d.menu), (false, "game", None));
        // Playtest: the first scene this build has, playing, from the title.
        let t = UrlOptions::parse("?playtest=1");
        assert!(t.playtest && t.play);
        assert_eq!(t.menu.as_deref(), Some("title"));
        assert_eq!(t.scene, Playtest::builtin().scene());
        assert!(
            fate_game::scenarios::registry()
                .iter()
                .any(|(id, _, _)| *id == t.scene)
        );
        // FATE-53: a mission switch reloads into the next scene, past the
        // title.
        let m = UrlOptions::parse("?playtest=1&scene=m2.running_water&menu=none");
        assert_eq!(m.scene, "m2.running_water");
        assert_eq!(m.menu, None);
        assert!(m.play);
        let rows = Playtest::builtin().mission_rows();
        assert_eq!(
            rows.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(),
            ["m1.first_host", "m2.running_water"]
        );
        let s = UrlOptions::parse("?playtest=1&scene=smoke.drop");
        assert_eq!(s.scene, "smoke.drop");
    }
}
