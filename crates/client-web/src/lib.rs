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
//!   `?hud=activity_quarry|activity_brawl|activity_board|activity_end` adds a
//!   representative activity HUD (FATE-63);
//! - `?menu=<screen>` opens a menu screen (`title`, `pause`, `controls`, ...).
//!
//! Settings save to `localStorage["fate.settings"]` as RON.
//!
//! It builds as a `cdylib` for the browser and as an `rlib` so native tests
//! can link it. `scripts/web-build.sh` produces `dist/web`.

#[cfg(feature = "render")]
pub use fate_client::demo;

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
    /// Weather (`weather=`, FATE-160): `clear`, `dust`, `rain` or `off`;
    /// empty for the world's schedule.
    pub weather: String,
    /// Ground decals off (`decals=off`, FATE-161), for before-and-after
    /// frame times.
    pub no_decals: bool,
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
    /// Presentation-only scatter density multiplier (`scatter=5` for stress scene).
    pub scatter: u32,
    /// Override GPU-driven culling (`gpu_cull=on|off`).
    pub gpu_cull: Option<bool>,
    /// Override previous-frame Hi-Z occlusion culling (`hiz=on|off`).
    pub hiz: Option<bool>,
    /// Disable optional post-processing passes (`post=off`) for A/B timing.
    pub post_off: bool,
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
    /// The fallback's address template (`ws_url=`, ADR 0018), as
    /// `fate_transport::endpoint::Route::ws_template`.
    pub join_ws_url: Option<String>,
    /// Try WebTransport first (`wt=0` turns it off behind a tunnel).
    pub join_wt: bool,
    /// The dev certificate's SHA-256 (`hash=`).
    pub join_hash: Option<String>,
    /// The join token (`token=`).
    pub join_token: String,
    /// A binary join token in hex (`tokenhex=`), as a match's comes from the
    /// queue (FATE-60); wins over `token=`.
    pub join_token_hex: Option<Vec<u8>>,
    /// Online play on the meta store (FATE-60): its SpacetimeDB address
    /// (`meta=`) and database (`db=`).
    pub meta: Option<(String, String)>,
    /// This page plays match `lobby_match=` from the queue, of activity
    /// `activity=`: when it closes, the page goes back to the results.
    pub lobby_match: Option<u64>,
    /// The activity of `lobby_match=` or `results=` (`activity=`).
    pub lobby_activity: Option<String>,
    /// Show the results of match `results=` (back from playing it).
    pub results: Option<u64>,
}

/// `%3A` and the like decoded (a `meta=` address carries `:` and `/`).
pub fn decode_uri(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (
            b[i],
            s.get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok()),
        ) {
            (b'%', Some(x)) => {
                out.push(x);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `"0a1b"` → `[0x0a, 0x1b]`; `None` on anything else.
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Bytes as lowercase hex.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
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
            weather: String::new(),
            no_decals: false,
            gi: None,
            flash: false,
            play: false,
            hud: "game".into(),
            menu: None,
            playtest: false,
            saves_off: false,
            lods_off: false,
            scatter: 1,
            gpu_cull: None,
            hiz: None,
            post_off: false,
            far: None,
            account: None,
            join: None,
            join_ws: None,
            join_ws_url: None,
            join_wt: true,
            join_hash: None,
            join_token: "web".into(),
            join_token_hex: None,
            meta: None,
            lobby_match: None,
            lobby_activity: None,
            results: None,
        };
        let mut meta_url = None;
        let mut meta_db = None;
        for pair in query.trim_start_matches('?').split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            match k {
                "backend" => o.force_webgl2 = v.eq_ignore_ascii_case("webgl2"),
                "scene" if !v.is_empty() => o.scene = v.to_string(),
                "seed" => o.seed = v.parse().unwrap_or(1),
                "preset" if !v.is_empty() => o.preset = v.to_ascii_lowercase(),
                "time" if !v.is_empty() => o.time = v.to_ascii_lowercase(),
                "weather" if !v.is_empty() => o.weather = v.to_ascii_lowercase(),
                "decals" => o.no_decals = v.eq_ignore_ascii_case("off"),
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
                "scatter" => o.scatter = v.parse().unwrap_or(1).max(1),
                "gpu_cull" => o.gpu_cull = Some(!v.eq_ignore_ascii_case("off")),
                "hiz" => o.hiz = Some(!v.eq_ignore_ascii_case("off")),
                "post" => o.post_off = v.eq_ignore_ascii_case("off"),
                "far" => o.far = Some(!v.eq_ignore_ascii_case("off")),
                "account" if !v.is_empty() => o.account = Some(v.to_ascii_lowercase()),
                "join" if !v.is_empty() => {
                    o.join = Some(v.to_string());
                    o.play = true;
                }
                "join_ws" => o.join_ws = v.parse().ok(),
                "ws_url" if !v.is_empty() => o.join_ws_url = Some(decode_uri(v)),
                "wt" => o.join_wt = v != "0",
                "hash" if !v.is_empty() => o.join_hash = Some(v.to_string()),
                "token" if !v.is_empty() => o.join_token = v.to_string(),
                "tokenhex" => o.join_token_hex = unhex(v),
                "meta" if !v.is_empty() => meta_url = Some(decode_uri(v)),
                "db" if !v.is_empty() => meta_db = Some(v.to_string()),
                "lobby_match" => o.lobby_match = v.parse().ok(),
                "activity" if !v.is_empty() => o.lobby_activity = Some(v.to_string()),
                "results" => o.results = v.parse().ok(),
                _ => {}
            }
        }
        if let (Some(u), Some(d)) = (meta_url, meta_db) {
            o.meta = Some((u, d));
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
#[cfg(all(target_arch = "wasm32", feature = "render"))]
mod web_lobby;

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
    #[cfg(feature = "render")]
    fate_client::CRATE_NAME,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_names_the_package() {
        assert!(version().starts_with("fate-client-web "));
    }

    #[test]
    fn online_play_options_parse() {
        let o = UrlOptions::parse(
            "?meta=http%3A%2F%2F127.0.0.1%3A3010&db=fate-meta&join=127.0.0.1:5000\
             &tokenhex=0a1bff&lobby_match=59&activity=activity.net_duel",
        );
        assert_eq!(
            o.meta,
            Some(("http://127.0.0.1:3010".into(), "fate-meta".into()))
        );
        assert_eq!(o.join_token_hex, Some(vec![0x0a, 0x1b, 0xff]));
        assert_eq!(o.lobby_match, Some(59));
        assert_eq!(o.lobby_activity.as_deref(), Some("activity.net_duel"));
        assert!(o.play, "a join plays");
        assert_eq!(UrlOptions::parse("?results=7").results, Some(7));
        assert_eq!(UrlOptions::parse("?meta=x").meta, None, "needs db=");
        // Through the playtest tunnel (ADR 0018): the fallback's template,
        // and no WebTransport.
        let t = UrlOptions::parse(
            "?join=10.0.0.5:49200&ws_url=wss%3A%2F%2Ffate-play.example%2Fm%2F%7Bws_port%7D%2Fplay-ws&wt=0",
        );
        assert_eq!(
            t.join_ws_url.as_deref(),
            Some("wss://fate-play.example/m/{ws_port}/play-ws")
        );
        assert!(!t.join_wt);
        assert!(o.join_wt, "WebTransport first by default");
        assert_eq!(unhex("0g"), None);
        assert_eq!(hex(&[1, 0xab]), "01ab");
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
