//! Fate native client for Windows, macOS and Linux.
//!
//! Phase 0 (FATE-17): opens a winit window, steps a scenario from
//! `fate-game` through `App::run_frame` and draws it with `fate-render`.
//!
//! ```text
//! fate-client-native --scene smoke.pickup1
//! fate-client-native --backend gl                       # force the GL fallback
//! fate-client-native --screenshot out.png --frames 240  # render, save, exit
//! fate-client-native --scene render.showcase --preset low --time dusk
//! fate-client-native --scene render.showcase --frames 600 --stats  # frame-time capture
//! ```
//!
//! fate-client-native --scene smoke.pickup_art --play --menu   # drive it, from the title screen
//! fate-client-native --scene m1.first_host --play            # Mission 1 (FATE-37)
//! fate-client-native --scene m1.first_host --cutscene m1_seed --cutscene-at 2  # scrub a cutscene
//! fate-client-native --mission-capture docs/assets/missions  # Mission 1 GIFs, headless
//! fate-client-native --play --record-inputs drive.fateinputs.ron  # then: fate-sim-run --inputs drive.fateinputs.ron
//!
//! Input (FATE-38) goes through `fate-ui`: keyboard, mouse and gamepad
//! (gilrs), with the bindings in `save/settings.ron` (defaults:
//! `data/settings.ron`). `Esc` or the gamepad Menu button pauses; quit from
//! the pause or title menu. Outside play mode, drag orbits and scroll zooms;
//! `P` toggles the post-slot flash in the showcase.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use fate_render::day_night::TimeOption;
use fate_render::{BackendPreference, PresetId, RenderConfig, Renderer};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::Key;
use winit::window::{Window, WindowId};

#[path = "../../client-web/src/playtest.rs"]
mod playtest;

use demo::game_ui::GameUi;
use demo::{CameraMode, Demo, NetSession};
use fate_client::demo;

mod account;
mod aim_capture;
mod audio_out;
mod brawl_capture;
mod camp_capture;
mod cue_capture;
mod cull_capture;
mod decals_capture;
mod dent_capture;
mod dressing_capture;
mod excavator_capture;
mod far_capture;
mod garage_capture;
mod hollow_capture;
mod lod_capture;
mod m2_capture;
mod map_capture;
mod mission_capture;
mod nav_capture;
mod orbit_capture;
mod perf_capture;
mod pipes_capture;
mod postfx_capture;
mod pumps_capture;
mod quarry_capture;
mod replay_viewer;
mod sky_capture;
mod structures_capture;
mod terrain_capture;
mod tread_capture;
mod vfx_capture;
mod visual_smoke;
mod water_capture;
mod weather_capture;
mod wind_capture;
mod workbench_capture;
mod world_capture;

// Package names of the internal crates this crate depends on, in
// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
const INTERNAL_DEPS: &[&str] = &[
    fate_core::CRATE_NAME,
    fate_sim::CRATE_NAME,
    fate_world::CRATE_NAME,
    fate_game::CRATE_NAME,
    fate_net::CRATE_NAME,
    fate_render::CRATE_NAME,
    fate_audio::CRATE_NAME,
    fate_ui::CRATE_NAME,
    fate_replay::CRATE_NAME,
    fate_client::CRATE_NAME,
];

/// With `--replay`: where the viewer is and its hash check, at exit.
fn print_replay(r: &Running) {
    if let Some(v) = &r.viewer {
        let view = v.view(&r.demo);
        println!(
            "replay: {} at tick {} of {}: {}",
            view.title, view.tick, view.ticks, view.check
        );
    }
}

/// Prints edit-to-screen latency for `terrain.dig` (FATE-27 budget: 50 ms).
fn print_terrain_latency(demo: &Demo) {
    let Some(t) = &demo.terrain else { return };
    let mut v = t.latencies.clone();
    if v.is_empty() {
        return;
    }
    v.sort_by(f64::total_cmp);
    println!(
        "terrain edits: {} visible; edit-to-screen median {:.2} ms, p95 {:.2} ms, max {:.2} ms; latencies_ms {:?}",
        v.len(),
        v[v.len() / 2],
        v[(v.len() - 1) * 95 / 100],
        v[v.len() - 1],
        v.iter()
            .map(|x| (x * 100.0).round() / 100.0)
            .collect::<Vec<_>>()
    );
}

fn version_line() -> String {
    format!(
        "{} {} (links {})",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION"),
        INTERNAL_DEPS.join(", ")
    )
}

/// Command line.
#[derive(Parser, Debug, Clone)]
#[command(version, about = "Fate native client")]
struct Args {
    /// Open a match replay in the replay viewer (FATE-64): a `.fatereplay`
    /// file, or `s3://bucket/key` with the store in `FATE_S3_ENDPOINT`,
    /// `FATE_S3_ACCESS_KEY` and `FATE_S3_SECRET_KEY`. Its scene and seed come
    /// from the replay.
    #[arg(long, value_name = "FILE|S3_URL")]
    replay: Option<String>,
    /// With `--replay`: start at this tick.
    #[arg(long, value_name = "TICK")]
    replay_at: Option<u32>,
    /// With `--replay`: follow this player slot (default 0).
    #[arg(long, value_name = "SLOT")]
    follow: Option<usize>,
    /// Scenario to show (see `fate-sim-run --list`).
    #[arg(long, default_value = "smoke.pickup1")]
    scene: String,
    /// World seed.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// `auto` (Metal, Vulkan or DX12) or `gl` (force OpenGL; Linux and
    /// Windows only, wgpu has no native GL on macOS).
    #[arg(long, default_value = "auto")]
    backend: String,
    /// Render to this PNG after `--frames` frames, then exit. Frames advance
    /// by exactly 1/60 s, so the image is reproducible.
    #[arg(long)]
    screenshot: Option<PathBuf>,
    /// Record `--frames` frames to `<stem>.mp4` with sound (FATE-39): frames
    /// advance by exactly 1/60 s, audio is rendered offline in step, and
    /// ffmpeg muxes them. Needs ffmpeg on PATH.
    #[arg(long)]
    record: Option<PathBuf>,
    /// With `--record`: keep real time and capture one frame in N, so a
    /// networked match (which runs on the wall clock) can be recorded.
    #[arg(long, value_name = "N")]
    record_every: Option<u32>,
    /// Capture the river at the ford as a GIF and a still headless into
    /// this folder, then exit (FATE-137).
    #[arg(long, value_name = "DIR")]
    water_capture: Option<PathBuf>,
    /// Time the water at the ford with and without it, and write the
    /// numbers to this JSON file, then exit (FATE-137).
    #[arg(long, value_name = "JSON")]
    water_gpu: Option<PathBuf>,
    /// Time GPU-driven culling on `world.sandbox` (5x scatter density, noon and
    /// night) and write the numbers to this JSON file, then exit.
    #[arg(long, value_name = "JSON")]
    cull_gpu: Option<PathBuf>,
    /// Capture before/after GPU-culling stills (5x scatter density, noon and
    /// night) headless into this folder, then exit.
    #[arg(long, value_name = "DIR")]
    cull_capture: Option<PathBuf>,
    /// Time the post-processing stack across the busiest scenes and write the
    /// numbers to this JSON file, then exit.
    #[arg(long, value_name = "JSON")]
    postfx_gpu: Option<PathBuf>,
    /// Capture before/after post-processing stills headless into this folder,
    /// then exit.
    #[arg(long, value_name = "DIR")]
    postfx_capture: Option<PathBuf>,
    /// Draw no water (FATE-137), for before-and-after captures and
    /// frame-time comparisons.
    #[arg(long)]
    no_water: bool,
    /// Capture missions with and without the ground past 256 m, and what it
    /// costs, into this folder, then exit (FATE-128).
    #[arg(long, value_name = "DIR")]
    far_capture: Option<PathBuf>,
    /// Capture the open world's roadside props by day and night, a drive
    /// along the power line and the ambient effects' catalogue GIFs headless
    /// into this folder, then exit (FATE-128).
    #[arg(long, value_name = "DIR")]
    world_capture: Option<PathBuf>,
    /// Capture the open world's weather (dust storm, rain and wet roads) by
    /// day and night, with its frame-time cost, headless into this folder,
    /// then exit (FATE-160). `--frames`: the timed frames each way (60).
    #[arg(long, value_name = "DIR")]
    weather_capture: Option<PathBuf>,
    /// Capture the open world's ground decals (road paint, cracks,
    /// potholes, oil, skid marks, scorch) without and with them, by day and
    /// night, with their frame-time cost, headless into this folder, then
    /// exit (FATE-161). `--frames`: the timed frames each way (60).
    #[arg(long, value_name = "DIR")]
    decals_capture: Option<PathBuf>,
    /// Capture the open world's dressing and look (stray items, camps,
    /// grade, sky and fog) at dawn, noon, dusk and night, before and after,
    /// with frame times, into this folder, then exit (FATE-128).
    #[arg(long, value_name = "DIR")]
    dressing_capture: Option<PathBuf>,
    /// With `--dressing-capture`: the stray items before and after instead
    /// of the look.
    #[arg(long)]
    dressing_strays: bool,
    /// With `--dressing-capture`: the ground cover (cliffs, scree, stumps,
    /// fallen trees, rock clusters) before and after instead of the look.
    #[arg(long)]
    dressing_cover: bool,
    /// Capture the sky at dawn, noon, dusk and night, the clouds drifting
    /// (GIF) and their cost headless into this folder, then exit (FATE-128).
    #[arg(long, value_name = "DIR")]
    sky_capture: Option<PathBuf>,
    /// Capture the open world's trees and grass in no wind, a breeze and a
    /// gale (GIFs and stills) headless into this folder, then exit
    /// (FATE-128 motion).
    #[arg(long, value_name = "DIR")]
    wind_capture: Option<PathBuf>,
    /// With `--dressing-capture`: the import flow's material step, the same
    /// in-world models at noon and dusk, labelled (`before`, `after`).
    #[arg(long, value_name = "LABEL")]
    dressing_materials: Option<String>,
    /// Capture each of the open world's landmarks by day and night and an
    /// orbit of each headless into this folder, then exit (FATE-128).
    #[arg(long, value_name = "DIR")]
    landmark_capture: Option<PathBuf>,
    /// Capture placed structures at range from a height in the world
    /// sandbox and Mission 1, near and far versions, with their cost, into
    /// this folder, then exit (FATE-128).
    #[arg(long, value_name = "DIR")]
    structures_capture: Option<PathBuf>,
    /// Draw the navmesh over the terrain (FATE-126): polygon edges in cyan,
    /// walls and drops in orange.
    #[arg(long)]
    nav: bool,
    /// Capture the navmesh overlay (GIF and stills) headless into this
    /// folder, then exit (FATE-126).
    #[arg(long, value_name = "DIR")]
    nav_capture: Option<PathBuf>,
    /// Frames to run before the screenshot (default 240), or before exiting
    /// with a frame-time summary when no screenshot is asked for. With
    /// `--water-gpu`, the timed frames each way (default 60).
    #[arg(long)]
    frames: Option<u32>,
    /// Window size in logical pixels, `WIDTHxHEIGHT`.
    #[arg(long, default_value = "1280x720")]
    size: String,
    /// Disable vsync.
    #[arg(long)]
    no_vsync: bool,
    /// Graphics preset: low, medium or high (data/graphics.ron).
    #[arg(long, default_value = "medium")]
    preset: String,
    /// Run the cycle, freeze at a decimal hour, or select a static preset.
    #[arg(long)]
    time: Option<String>,
    /// Local cycle playback multiplier for captures.
    #[arg(long)]
    time_speed: Option<f64>,
    /// Weather in the open world (FATE-160): clear, dust, rain or off; the
    /// world's schedule when not given.
    #[arg(long, default_value = "")]
    weather: String,
    /// Draw no ground decals (FATE-161), for before-and-after captures and
    /// frame-time comparisons.
    #[arg(long)]
    no_decals: bool,
    /// Local irradiance quality override (off, low or high).
    #[arg(long)]
    gi: Option<String>,
    /// With `--frames`: print per-frame CPU and GPU times and render stats as
    /// JSON lines, then a summary (the frame-time capture).
    #[arg(long)]
    stats: bool,
    /// Showcase only: run the post-slot flash.
    #[arg(long)]
    flash: bool,
    /// Capture a ported effect's GIF, still and GPU cost headless, then exit
    /// (see `fate-tools vfx-capture`).
    #[arg(long, value_name = "ID")]
    vfx_capture: Option<String>,
    /// Capture the garage screen's GIF and stills headless into this folder,
    /// then exit (FATE-111).
    #[arg(long, value_name = "DIR")]
    garage_capture: Option<PathBuf>,
    /// Capture the garage roster's GIF and stills headless into this
    /// folder, then exit (FATE-98).
    #[arg(long, value_name = "DIR")]
    roster_capture: Option<PathBuf>,
    /// Capture the roster's Repair (worn tyres, the bill, repaired) as
    /// stills headless into this folder, then exit (FATE-98).
    #[arg(long, value_name = "DIR")]
    repair_capture: Option<PathBuf>,
    /// Capture the garage pad's GIF (the bay door opening as the pickup
    /// drives up) and stills headless into this folder, then exit (FATE-98).
    #[arg(long, value_name = "DIR")]
    pad_capture: Option<PathBuf>,
    /// Capture a full craft at the workbench screen (GIF and stills)
    /// headless into this folder, then exit (FATE-136).
    #[arg(long, value_name = "DIR")]
    workbench_capture: Option<PathBuf>,
    /// Render one frame of each key scene headless into this folder for the
    /// CI visual check, then exit (FATE-37 follow-up).
    #[arg(long, value_name = "DIR")]
    visual_smoke: Option<PathBuf>,
    /// Capture the settlement camp's GIF and stills headless into this
    /// folder, then exit (FATE-52).
    #[arg(long, value_name = "DIR")]
    camp_capture: Option<PathBuf>,
    /// Capture the map screen (GIF and stills) headless into this folder,
    /// then exit (FATE-146).
    #[arg(long, value_name = "DIR")]
    map_capture: Option<PathBuf>,
    /// Capture the excavator digging (GIF and stills) headless into this
    /// folder, then exit (FATE-52).
    #[arg(long, value_name = "DIR")]
    excavator_capture: Option<PathBuf>,
    /// Capture a tunnel dug through a hill, the pickup driving through it
    /// and a crater (GIFs and stills) headless into this folder, then exit
    /// (FATE-133).
    #[arg(long, value_name = "DIR")]
    terrain_capture: Option<PathBuf>,
    /// Capture the excavator's treads running as it drives and turns on the
    /// spot (GIFs and a still) headless into this folder, then exit
    /// (FATE-135).
    #[arg(long, value_name = "DIR")]
    tread_capture: Option<PathBuf>,
    /// Play Mission 2 headless and capture its docs media (GIF and stills)
    /// into this folder, then exit (FATE-52).
    #[arg(long, value_name = "DIR")]
    m2_capture: Option<PathBuf>,
    /// Profile the reference scenes headless and write each frame's cost by
    /// phase and by system as JSON into this folder, then exit (FATE-131;
    /// `scripts/perf-report.py` turns it into the report). `--perf-scenes`
    /// picks scenes by name (`m1,camp`).
    #[arg(long, value_name = "DIR")]
    perf_capture: Option<PathBuf>,
    /// With `--perf-capture`: the scenes to profile, comma-separated.
    #[arg(long)]
    perf_scenes: Option<String>,
    /// With `--perf-capture --join`: frames to record in the networked capture.
    #[arg(long, default_value_t = 600)]
    perf_frames: u32,
    /// Draw every model in full at any distance (`--perf-capture`, FATE-127),
    /// to compare with the LODs.
    #[arg(long)]
    no_model_lods: bool,
    /// Measure and capture what the model LODs change on screen headless
    /// into this folder, then exit (FATE-127).
    #[arg(long, value_name = "DIR")]
    lod_capture: Option<PathBuf>,
    /// Capture the pipe sections being hauled and thrown out (GIF and
    /// stills) headless into this folder, then exit (FATE-52).
    #[arg(long, value_name = "DIR")]
    pipes_capture: Option<PathBuf>,
    /// Capture the pump stations being switched on and held (GIF and a
    /// still) headless into this folder, then exit (FATE-52).
    #[arg(long, value_name = "DIR")]
    pumps_capture: Option<PathBuf>,
    /// Capture the machine gun firing (tracers, muzzle flash, sparks, the
    /// HUD weapon block) headless into this folder, then exit (FATE-49).
    #[arg(long, value_name = "DIR")]
    weapons_capture: Option<PathBuf>,
    /// Capture FATE-143 aiming stills and GIFs headless into this folder, then exit.
    #[arg(long, value_name = "DIR")]
    aim_capture: Option<PathBuf>,
    /// Capture FATE-158's per-camera-mode aiming stills and lock GIFs
    /// headless into this folder, then exit.
    #[arg(long, value_name = "DIR")]
    camera_aim_capture: Option<PathBuf>,
    /// Capture the orbit aim rig's pitch sweeps, close-range lock GIF and
    /// stills (FATE-158 orbit pitch) headless into this folder, then exit.
    #[arg(long, value_name = "DIR")]
    orbit_pitch_capture: Option<PathBuf>,
    /// Capture FATE-158's objective cue stills, GIFs and cost headless into
    /// this folder, then exit.
    #[arg(long, value_name = "DIR")]
    cue_capture: Option<PathBuf>,
    /// Capture Quarry Rush with its bots (FATE-63): the objective cue
    /// stills and GIFs, headless into this folder, then exit.
    #[arg(long, value_name = "DIR")]
    quarry_capture: Option<PathBuf>,
    /// Capture Scrapyard Brawl's yard from above and from a truck, headless
    /// into this folder, then exit (FATE-62).
    #[arg(long, value_name = "DIR")]
    brawl_capture: Option<PathBuf>,
    /// Capture the Hollow drones' orbit GIF and stills headless into this
    /// folder, then exit (FATE-50 part 2).
    #[arg(long, value_name = "DIR")]
    hollow_capture: Option<PathBuf>,
    /// Capture the panel-dent GIF, stills and cost headless into this
    /// folder, then exit (FATE-31 follow-up).
    #[arg(long, value_name = "DIR")]
    dent_capture: Option<PathBuf>,
    /// Run `test.pickup.crash` to the end and write stills of the dented,
    /// broken front into this folder, then exit (FATE-122).
    #[arg(long, value_name = "DIR")]
    crash_capture: Option<PathBuf>,
    /// Park Mission 1's pickup with its back to the nearest wall and write
    /// chase-camera stills with and without collision into this folder,
    /// then exit (playtest finding 12).
    #[arg(long, value_name = "DIR")]
    camera_capture: Option<PathBuf>,
    /// Run Mission 1 headless for 3,000 fixed-step frames and write each
    /// frame's main-thread time into this folder, then exit (FATE-37).
    #[arg(long, value_name = "DIR")]
    frame_capture: Option<PathBuf>,
    /// Output folder for `--vfx-capture`.
    #[arg(long, default_value = "docs/assets/vfx")]
    out: PathBuf,
    /// Drive the scenario with your input instead of its script (FATE-38).
    #[arg(long)]
    play: bool,
    /// Join an activity server (FATE-57): `host:port` of its WebTransport
    /// endpoint. The scene comes from the server; the WebSocket fallback is
    /// on `--join-ws`.
    #[arg(long, value_name = "HOST:PORT")]
    join: Option<String>,
    /// The server's WebSocket port for the fallback (default: the
    /// WebTransport port + 1).
    #[arg(long)]
    join_ws: Option<u16>,
    /// The fallback's address from the join flow, with `{host}`, `{port}`
    /// and `{ws_port}` placeholders: `wss://fate-play.DOMAIN/m/{ws_port}/play-ws`
    /// through the playtest tunnel (ADR 0018). The certificate is checked
    /// against the platform roots (`SSL_CERT_FILE` for a dev CA).
    #[arg(long, value_name = "URL")]
    join_ws_url: Option<String>,
    /// Try WebTransport first (`off` behind a tunnel, which carries no UDP).
    #[arg(long, value_name = "on|off", default_value = "on", value_parser = ["on", "off"])]
    join_wt: String,
    /// The dev certificate's SHA-256, as the server prints it.
    #[arg(long, value_name = "HEX")]
    join_hash: Option<String>,
    /// The join token (who you are; any text in dev).
    #[arg(long, default_value = "native")]
    join_token: String,
    /// Online play (FATE-60, FATE-61) through this lobby (`host:port`,
    /// `fate-tools dev-match --lobby`): the title gets Play online. Signs in
    /// as `--join-token`, and pins the servers' certificate with
    /// `--join-hash`.
    #[arg(long, value_name = "HOST:PORT")]
    lobby: Option<String>,
    /// Online play (FATE-60, FATE-99) on the meta store itself: the
    /// SpacetimeDB address (`http://127.0.0.1:3010`). The player signs in
    /// with the token saved in the save folder (`meta-token`), or as a new
    /// anonymous player named `--join-token`; their ticket, items and garage
    /// are pushed. The database is `--meta-db`.
    #[arg(long, value_name = "URL")]
    meta_url: Option<String>,
    /// Script the online loop from the title for the evidence capture
    /// (FATE-60): Play online, the first activity and the first vehicle,
    /// then drive in circles while the match runs and press Continue on the
    /// results.
    #[arg(long)]
    lobby_autoplay: bool,
    /// Offer this activity server (`host:port`) as the title's Join server
    /// row, instead of joining at start (with `--menu`).
    #[arg(long, value_name = "HOST:PORT")]
    server: Option<String>,
    /// Start at the title menu.
    #[arg(long)]
    menu: bool,
    /// Open this menu screen (title, pause, graphics, audio, controls,
    /// inventory, workbench, garage, credits); for screenshots.
    #[arg(long, value_name = "SCREEN")]
    menu_screen: Option<String>,
    /// HUD: `game` (from the scenario), `demo` (representative values),
    /// `activity_quarry`, `activity_brawl`, `activity_board` or `activity_end` (a
    /// representative activity HUD over the game's, FATE-63),
    /// `activity_held` (the match's, scoreboard held, for recordings) or
    /// `off`.
    #[arg(long, default_value = "game")]
    hud: String,
    /// Play mode: write the recorded inputs here on exit, for
    /// `fate-sim-run --inputs`.
    #[arg(long, value_name = "FILE")]
    record_inputs: Option<PathBuf>,
    /// Put items in the inventory: `<part>:<rarity>:<count>`, repeatable
    /// (`--give tire.mud:Rare:4`), or a material in grams
    /// (`--give mat.glass::3000`); for the garage screen's captures.
    #[arg(long, value_name = "ITEM")]
    give: Vec<String>,
    /// Allow part swaps away from a workbench (the field toolkit).
    #[arg(long)]
    field_toolkit: bool,
    /// Garage screen focus for captures: `<slot>[:<option>][:detail]`
    /// (`tire:1:detail`).
    #[arg(long, value_name = "FOCUS")]
    garage_focus: Option<String>,
    /// Show the garage screen's representative values (`fate_ui::garage::demo_view`).
    #[arg(long)]
    garage_demo: bool,
    /// Settings file (created when you change a setting); default
    /// `<save dir>/settings.ron`.
    #[arg(long)]
    settings: Option<PathBuf>,
    /// Folder for settings, the inventory save and feedback notes; default
    /// `save/`, or the per-user data folder with `--playtest`.
    #[arg(long, value_name = "DIR")]
    save_dir: Option<PathBuf>,
    /// Playtest build (FATE-116): scene, play mode and title menu from
    /// `data/playtest.ron`, saves in the per-user data folder. The desktop
    /// downloads start with this.
    #[arg(long)]
    playtest: bool,
    /// Test input: hold throttle and steer right from this frame (exercises
    /// the whole input path without a person; with --play).
    #[arg(long, value_name = "FRAME")]
    autodrive: Option<u32>,
    /// Test input: at this frame press F8, type a note and press Enter (the
    /// feedback path without a person).
    #[arg(long, value_name = "FRAME", hide = true)]
    feedback_test: Option<u32>,
    /// Scrub this cutscene timeline (`data/cutscenes/<id>.ron`) over the
    /// frozen scene: Left / Right step half a second, Space plays and
    /// pauses, Home restarts (FATE-37; `fate-tools cutscene-preview`).
    #[arg(long, value_name = "ID")]
    cutscene: Option<String>,
    /// With `--cutscene`: start at this time, s.
    #[arg(long, default_value_t = 0.0)]
    cutscene_at: f32,
    /// Capture the Mission 1 cutscene and playthrough GIFs into this folder
    /// headless, then exit (FATE-37).
    #[arg(long, value_name = "DIR")]
    mission_capture: Option<PathBuf>,
    /// Print the version line and exit.
    #[arg(long)]
    print_version: bool,
    /// Sign in to the meta store at this SpacetimeDB URL (FATE-99): the
    /// token is kept in the OS keychain. Without it the game plays solo.
    #[arg(long, value_name = "URL")]
    meta: Option<String>,
    /// The meta store's database.
    #[arg(long, value_name = "DB", default_value = "fate-meta")]
    meta_db: String,
    /// The identity provider for --link-account and --recover-account
    /// (an OIDC issuer URL; `fate-auth --dev` in development).
    /// A release build has the one it was built with (FATE_OIDC_ISSUER).
    #[arg(long, value_name = "URL")]
    issuer: Option<String>,
    /// The provider's client id for this app (default: the build's
    /// FATE_OIDC_DESKTOP_CLIENT, else fate-desktop).
    #[arg(long, value_name = "ID")]
    client_id: Option<String>,
    /// The loopback port the provider redirects to (default: the build's
    /// FATE_OIDC_LOOPBACK_PORT, else any free one).
    #[arg(long, value_name = "PORT")]
    redirect_port: Option<u16>,
    /// Link this machine's account to the provider, in the browser, and exit.
    #[arg(long, requires = "meta")]
    link_account: bool,
    /// Sign in to the provider's account on this machine, in the browser,
    /// and exit: the account recovered from another device.
    #[arg(long, requires = "meta")]
    recover_account: bool,
    /// Forget the kept sign-in token and exit.
    #[arg(long)]
    sign_out: bool,
}

struct Running {
    window: Arc<Window>,
    renderer: Renderer,
    demo: Demo,
    last: Instant,
    frames: u32,
    started: Instant,
    drag: Option<PhysicalPosition<f64>>,
    dragging: bool,
    title_at: f64,
    /// Per-frame (cpu ms, gpu ms) for `--stats`.
    samples: Vec<(f64, f32)>,
    /// CPU ms of the UI (input, HUD, menus, tessellation) per frame.
    ui_ms: Vec<f64>,
    ui: GameUi,
    gilrs: Option<gilrs::Gilrs>,
    grabbed: bool,
    /// The live audio stream (kept alive while running).
    _live_audio: Option<audio_out::Live>,
    /// The mixer the scene plays into, for the next scene (FATE-53).
    mixer: Option<std::sync::Arc<std::sync::Mutex<fate_audio::Mixer>>>,
    /// `--record`: audio and video being captured.
    recorder: Option<audio_out::Recorder>,
    /// `--replay`: the replay viewer (FATE-64).
    viewer: Option<replay_viewer::Viewer>,
    /// `--lobby-autoplay`: the step it is on and the frame it began.
    auto: (u8, u32),
    /// Keys to let go of next frame.
    release: Vec<&'static str>,
}

/// `--lobby-autoplay` (FATE-60): taps the keys a player would through the
/// online loop, so the capture shows the real screens. Returns true when it
/// is done and the client may close.
fn lobby_autoplay(r: &mut Running) -> bool {
    for k in r.release.drain(..) {
        r.ui.key(k, false);
    }
    let (step, since) = r.auto;
    let waited = r.frames.saturating_sub(since);
    let stage = r.ui.online.as_ref().map(|o| o.flow.stage().clone());
    let tap = |r: &mut Running, k: &'static str| {
        r.ui.key(k, true);
        r.release.push(k);
    };
    use fate_net::lobby::Stage;
    let next = match step {
        // The title: down to Play online, and in.
        0 if waited >= 90 => {
            tap(r, "ArrowDown");
            true
        }
        1 if waited >= 40 => {
            tap(r, "Enter");
            true
        }
        // The activity list: the first one (the duel).
        2 if waited >= 60 => {
            tap(r, "Enter");
            true
        }
        // The vehicle picker: the first card.
        3 if waited >= 75 => {
            tap(r, "Enter");
            true
        }
        // Queued until the match: then circle (W and D held).
        4 if matches!(stage, Some(Stage::Playing { .. })) => {
            r.ui.key("W", true);
            r.ui.key("D", true);
            true
        }
        5 if !matches!(stage, Some(Stage::Playing { .. })) => {
            r.ui.key("W", false);
            r.ui.key("D", false);
            true
        }
        // The results, once every drop has arrived.
        6 if matches!(&stage, Some(Stage::Results(res)) if res.all_arrived()) => true,
        7 if waited >= 240 => {
            tap(r, "Escape");
            true
        }
        8 => return waited >= 90,
        _ => false,
    };
    if next {
        r.auto = (step + 1, r.frames);
    }
    false
}

struct Client {
    args: Args,
    run: Option<Running>,
    error: Option<anyhow::Error>,
}

impl Client {
    fn start(&mut self, el: &ActiveEventLoop) -> Result<()> {
        let (w, h) = self
            .args
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .context("--size must be WIDTHxHEIGHT")?;
        let attrs = Window::default_attributes()
            .with_title("Fate")
            .with_inner_size(LogicalSize::new(w, h));
        let window = Arc::new(el.create_window(attrs)?);
        let size = window.inner_size();
        let mut cfg = RenderConfig::new(size.width, size.height);
        cfg.vsync = !self.args.no_vsync;
        cfg.backend = match self.args.backend.as_str() {
            "gl" => BackendPreference::Gl,
            _ => BackendPreference::Auto,
        };
        cfg.preset =
            PresetId::parse(&self.args.preset).context("--preset must be low, medium or high")?;
        let cfg_preset = cfg.preset;
        let mut renderer = pollster::block_on(Renderer::new(window.clone(), cfg))?;
        let time = self.args.time_option()?;
        if let Some(TimeOption::Preset(lighting)) = &time {
            renderer.lighting = *lighting;
        }
        let viewer = match &self.args.replay {
            Some(src) => Some(replay_viewer::Viewer::open(src)?),
            None => None,
        };
        let mut demo = match (&viewer, &self.args.join) {
            (Some(v), _) => v.build(&mut renderer)?,
            (None, Some(addr)) => join_server(
                &mut renderer,
                &self.args,
                addr,
                self.args.join_token.as_bytes(),
            )?,
            (None, None) => Demo::with_mode(
                &mut renderer,
                &self.args.scene,
                self.args.seed,
                self.args.play,
            )
            .map_err(anyhow::Error::msg)?,
        };
        if let Some(time) = time {
            demo.set_time(time);
        }
        demo.weather.set_option(&self.args.weather);
        demo.decals.hidden = self.args.no_decals;
        if let Some(tier) = self.args.irradiance()? {
            demo.set_irradiance(tier);
        }
        let path = self.settings_path();
        let saved = std::fs::read_to_string(&path).ok();
        let mut ui = GameUi::new(
            &mut renderer,
            saved.as_deref(),
            Box::new(move |text| {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Err(e) = std::fs::write(&path, text) {
                    eprintln!("cannot save {}: {e}", path.display());
                }
            }),
            self.args.menu,
        );
        ui.pixels_per_point = window.scale_factor() as f32;
        // `--preset` given on the command line wins over the saved setting,
        // as `?preset=` does on the web (screenshots and captures per tier).
        if std::env::args().any(|a| a == "--preset" || a.starts_with("--preset=")) {
            renderer.set_preset(cfg_preset);
        }
        if self.args.playtest {
            ui.set_missions(playtest::Playtest::builtin().mission_rows());
        }
        ui.data.join_server = self.args.server.clone();
        if let Some(url) = &self.args.meta_url {
            let db = &self.args.meta_db;
            // The token from the last session, if any (FATE-99); a new one
            // is kept for next time.
            let file = self.save_dir().join("meta-token");
            let token = std::fs::read_to_string(&file)
                .ok()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
            let lobby = fate_meta_spacetime::lobby::SpacetimeLobby::connect(
                url,
                db,
                token,
                &self.args.join_token,
                move |t| {
                    if let Some(dir) = file.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    if let Err(e) = std::fs::write(&file, t) {
                        eprintln!("cannot keep the sign-in token: {e}");
                    }
                },
            )
            .map_err(|e| anyhow::anyhow!("meta store {url}: {e}"))?;
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos();
            ui.online = Some(demo::online::Online::new(Box::new(lobby), nonce));
            eprintln!("connecting to the meta store at {url}/{db}");
        } else if let Some(lobby) = &self.args.lobby {
            let link = demo::online::WireLobby::connect(lobby, &self.args.join_token)
                .map_err(|e| anyhow::anyhow!("lobby {lobby}: {e}"))?;
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos();
            ui.online = Some(demo::online::Online::new(Box::new(link), nonce));
            eprintln!(
                "signed in to the lobby at {lobby} as {}",
                self.args.join_token
            );
        }
        ui.show_hud = self.args.hud != "off";
        // The HUD replaces the debug overlay unless asked for (--hud off).
        demo.show_overlay = !ui.show_hud;
        ui.demo_hud = self.args.hud == "demo";
        ui.activity_preview = self.args.hud.strip_prefix("activity_").map(str::to_string);
        let mut viewer = viewer;
        if let Some(v) = viewer.as_mut() {
            // The HUD shows the scene's own vehicle, not the one followed.
            ui.show_hud = false;
            demo.show_overlay = false;
            use fate_ui::replay::ReplayEvent;
            if let Some(t) = self.args.replay_at {
                v.apply(&[ReplayEvent::Seek(t)], &mut demo);
            }
            if let Some(s) = self.args.follow {
                v.apply(&[ReplayEvent::Follow(Some(s))], &mut demo);
            }
        }
        if let Some(activity) = demo.pick_at_start() {
            ui.open_roster(fate_ui::roster::RosterMode::Pick { activity });
        }
        if let Some(name) = &self.args.menu_screen {
            ui.open_screen(name).map_err(anyhow::Error::msg)?;
        }
        for g in &self.args.give {
            let mut it = g.split(':');
            let (Some(part), rarity, count) = (it.next(), it.next(), it.next()) else {
                anyhow::bail!("--give wants <part>:<rarity>:<count>, got {g:?}");
            };
            use fate_game::items::Rarity;
            let rarity = match rarity.unwrap_or("Common") {
                "Uncommon" => Rarity::Uncommon,
                "Rare" => Rarity::Rare,
                "Legendary" => Rarity::Legendary,
                "Exotic" => Rarity::Exotic,
                _ => Rarity::Common,
            };
            demo.give(
                part,
                rarity,
                count.and_then(|c| c.parse().ok()).unwrap_or(1),
            );
        }
        if self.args.field_toolkit {
            demo.set_field_toolkit(true);
        }
        ui.garage_demo = self.args.garage_demo;
        if let Some(f) = &self.args.garage_focus {
            let mut it = f.split(':');
            let slot = it.next().unwrap_or("").to_string();
            let option = it.next().and_then(|o| o.parse().ok());
            ui.garage_focus = Some((slot, option, it.next() == Some("detail")));
        }
        let gilrs = gilrs::Gilrs::new().ok();
        if let Some(s) = demo.showcase.as_mut() {
            s.flash_on = self.args.flash;
        }
        if let Some(id) = &self.args.cutscene {
            demo.preview_cutscene(id, self.args.cutscene_at)
                .map_err(anyhow::Error::msg)?;
            if self.args.screenshot.is_some() {
                // A still of one moment.
                if let Some(p) = demo.preview.as_mut() {
                    p.playing = false;
                }
            }
        }
        // Scenes with an inventory load and save their slot (missions
        // save/slot0.ron, others save/scene.<id>.ron); captures never touch it.
        if self.args.screenshot.is_none()
            && !self.args.stats
            && self.args.record.is_none()
            && self.args.cutscene.is_none()
            && viewer.is_none()
        {
            let loaded = attach_stores(&self.save_dir(), &mut demo);
            ui.set_can_continue(loaded);
        }
        // Sound (FATE-39): recorded offline with --record, live otherwise
        // (captures and benchmarks stay silent).
        let (mut live_audio, mut recorder, mut mixer_kept) = (None, None, None);
        if let Some(stem) = &self.args.record {
            let rec = audio_out::Recorder::new(stem);
            demo.attach_audio(rec.mixer.clone());
            mixer_kept = Some(rec.mixer.clone());
            recorder = Some(rec);
        } else if self.args.screenshot.is_none()
            && !self.args.stats
            && let Some((live, mixer)) = audio_out::live()
        {
            demo.attach_audio(mixer.clone());
            mixer_kept = Some(mixer);
            live_audio = Some(live);
        }
        println!(
            "fate-client-native: {} on {} ({}x MSAA, {} preset, {} cascades, GPU timing {})",
            renderer.backend(),
            renderer.adapter_name(),
            renderer.msaa_samples(),
            renderer.preset().name(),
            renderer.cascades(),
            if renderer.gpu_timing() { "on" } else { "off" }
        );
        self.run = Some(Running {
            window,
            renderer,
            demo,
            last: Instant::now(),
            frames: 0,
            started: Instant::now(),
            drag: None,
            dragging: false,
            title_at: 0.0,
            samples: Vec::new(),
            ui_ms: Vec::new(),
            ui,
            gilrs,
            grabbed: false,
            _live_audio: live_audio,
            mixer: mixer_kept,
            recorder,
            viewer,
            auto: (0, 0),
            release: Vec::new(),
        });
        Ok(())
    }

    fn redraw(&mut self, el: &ActiveEventLoop) -> Result<()> {
        let save_dir = self.save_dir();
        let Some(r) = self.run.as_mut() else {
            return Ok(());
        };
        let now = Instant::now();
        let real_dt = now.duration_since(r.last).as_secs_f64();
        r.last = now;
        r.frames += 1;
        let shot = self.args.screenshot.clone();
        let shot = shot.as_ref();
        let dt = if shot.is_some() || (r.recorder.is_some() && self.args.record_every.is_none()) {
            fate_core::DT_F64
        } else {
            real_dt
        };
        poll_gamepads(r);
        if self.args.lobby_autoplay && lobby_autoplay(r) {
            if let Some(rec) = r.recorder.take() {
                println!("recorded {}", rec.finish()?.display());
            }
            el.exit();
            return Ok(());
        }
        if let Some(n) = self.args.autodrive
            && r.frames == n
        {
            r.ui.input.key("W", true);
            r.ui.input.key("D", true);
        }
        if let Some(n) = self.args.feedback_test {
            match r.frames.checked_sub(n) {
                Some(0) => r.ui.key("F8", true),
                Some(1) => r.ui.key("F8", false),
                Some(3) => r.ui.text("Test note: the pickup drifted left at 40 km/h."),
                Some(5) => r.ui.key("Enter", true),
                _ => {}
            }
        }
        let ui_start = Instant::now();
        let live = r.ui.begin(dt as f32, r.demo.forward_speed());
        let mut ui_ms = ui_start.elapsed().as_secs_f64() * 1e3;
        if let (Some(f), true) = (live, r.demo.playing()) {
            r.demo.set_live_input(f);
        }
        if r.ui.playing() && r.demo.mode == CameraMode::Orbit {
            let (yaw, pitch) = r.ui.input.actions().look;
            r.demo.orbit.rotate(yaw, pitch);
        }
        if r.ui
            .input
            .actions()
            .pressed
            .contains(&fate_ui::settings::Action::Camera)
        {
            r.demo.toggle_camera();
        }
        let s = &r.ui.settings;
        r.demo
            .set_volumes(s.master_volume, s.effects_volume, s.music_volume);
        r.demo.paused = r.demo.playing() && r.ui.menu.is_open();
        if let Some(v) = r.viewer.as_mut() {
            if let Some(d) = v.before_frame(&mut r.demo, &mut r.renderer, dt)? {
                // A seek back rebuilt the scene; it keeps `--time`'s clock.
                let clock = r.demo.lighting_clock;
                r.demo = d;
                r.demo.lighting_clock = clock;
                r.demo.show_overlay = false;
                if let Some(m) = &r.mixer {
                    r.demo.attach_audio(m.clone());
                }
            }
            r.ui.replay = Some(v.view(&r.demo));
        }
        let mut frame = r.demo.frame(&mut r.renderer, dt, "NATIVE");
        let ui_start = Instant::now();
        let req = r.ui.end(&mut r.renderer, &mut frame, &mut r.demo);
        if let Some(v) = r.viewer.as_mut() {
            let events = std::mem::take(&mut r.ui.replay_events);
            v.apply(&events, &mut r.demo);
        }
        ui_ms += ui_start.elapsed().as_secs_f64() * 1e3;
        if r.frames > 30 {
            r.ui_ms.push(ui_ms);
        }
        if req.capture_cursor != r.grabbed {
            r.grabbed = req.capture_cursor;
            let mode = if r.grabbed {
                winit::window::CursorGrabMode::Locked
            } else {
                winit::window::CursorGrabMode::None
            };
            let _ = r.window.set_cursor_grab(mode).or_else(|_| {
                r.window
                    .set_cursor_grab(winit::window::CursorGrabMode::Confined)
            });
            r.window.set_cursor_visible(!r.grabbed);
        }
        if req.quit {
            el.exit();
        }
        if let Some(scene) = &req.scene {
            // FATE-53: the next mission, or a title mission row.
            r.renderer.end_frame(frame);
            return self.switch_scene(scene);
        }
        if let Some(addr) = &req.join {
            // The title's Join server row (FATE-57).
            r.renderer.end_frame(frame);
            let addr = addr.clone();
            let token = self.args.join_token.clone().into_bytes();
            return self.join_now(&addr, &token);
        }
        if let Some((addr, token)) = &req.connect {
            // The queue found a match (FATE-60).
            r.renderer.end_frame(frame);
            let (addr, token) = (addr.clone(), token.clone());
            return self.connect_to_match(&addr, &token);
        }
        // The match is over: back to the title, where the results show.
        let playing_online =
            r.ui.online
                .as_ref()
                .is_some_and(|o| matches!(o.flow.stage(), fate_net::lobby::Stage::Playing { .. }));
        if playing_online && r.demo.net.as_ref().is_some_and(|n| n.is_closed()) {
            r.renderer.end_frame(frame);
            if let Some(o) = r.ui.online.as_mut() {
                o.flow.match_over(demo::clock_ms() as u64);
            }
            let scene = self.args.scene.clone();
            self.switch_scene(&scene)?;
            if let Some(r) = self.run.as_mut() {
                r.ui.menu = fate_ui::menu::MenuState::title();
            }
            return Ok(());
        }
        let limit = self.args.frames.unwrap_or(240);
        if let Some(rec) = r.recorder.as_mut() {
            rec.audio_frame();
            if r.frames % self.args.record_every.unwrap_or(2).max(1) == 0 {
                let img = r.renderer.capture(frame);
                rec.video_frame(&img)?;
            } else {
                r.renderer.end_frame(frame);
            }
            if r.frames >= limit
                && let Some(rec) = r.recorder.take()
            {
                let out = rec.finish()?;
                println!("recorded {}", out.display());
                el.exit();
            }
            return Ok(());
        }
        if let Some(note) = req.feedback {
            // F8 (FATE-116): this frame, without the note box, goes in the
            // feedback folder with the note and the session's inputs.
            let img = r.renderer.capture(frame);
            let place = match save_feedback(&save_dir, &note, &img, &r.demo, &r.renderer) {
                Ok(dir) => dir.display().to_string(),
                Err(e) => {
                    eprintln!("feedback not saved: {e:#}");
                    format!("not saved ({e})")
                }
            };
            println!("feedback: {place}");
            r.ui.feedback_saved(&place);
        } else {
            match shot {
                Some(path) if r.frames >= limit => {
                    let img = r.renderer.capture(frame);
                    save_png(path, &img)?;
                    println!("saved {} ({}x{})", path.display(), img.width, img.height);
                    print_replay(r);
                    print_terrain_latency(&r.demo);
                    el.exit();
                }
                _ => r.renderer.end_frame(frame),
            }
        }
        if self.args.stats {
            let st = r.renderer.stats();
            let gpu = st.gpu_total_ms().unwrap_or(0.0);
            // Skip the first frames: shader compilation and uploads.
            if r.frames > 30 {
                r.samples.push((real_dt * 1e3, gpu));
            }
            let passes: Vec<String> = st
                .gpu_ms
                .iter()
                .map(|(l, ms)| format!("\"{l}\":{ms:.3}"))
                .collect();
            println!(
                "{{\"frame\":{},\"cpu_ms\":{:.3},\"gpu_ms\":{gpu:.3},\"draws\":{},\"shadow_draws\":{},\"triangles\":{},\"instances\":{},\"culled\":{},\"merged\":{},\"particles\":{},\"decals\":{},\"passes\":{{{}}}}}",
                r.frames,
                real_dt * 1e3,
                st.draw_calls,
                st.shadow_draw_calls,
                st.triangles,
                st.instances,
                st.culled,
                st.merged_groups,
                st.particles,
                st.decals,
                passes.join(",")
            );
        }
        if shot.is_none() && self.args.frames.is_some_and(|n| r.frames >= n) {
            let wall = r.started.elapsed().as_secs_f64();
            println!(
                "{} frames in {:.2} s: {:.1} fps, {:.2} ms per frame",
                r.frames,
                wall,
                f64::from(r.frames) / wall,
                wall * 1e3 / f64::from(r.frames)
            );
            print_terrain_latency(&r.demo);
            print_replay(r);
            if self.args.stats && !r.samples.is_empty() {
                let mut cpu: Vec<f64> = r.samples.iter().map(|s| s.0).collect();
                let mut gpu: Vec<f32> = r.samples.iter().map(|s| s.1).collect();
                cpu.sort_by(f64::total_cmp);
                gpu.sort_by(f32::total_cmp);
                let p = |n: usize, q: usize| (n - 1) * q / 100;
                println!(
                    "summary: preset {} frames {} cpu median {:.2} ms p95 {:.2} ms; gpu median {:.3} ms p95 {:.3} ms",
                    r.renderer.preset().name(),
                    cpu.len(),
                    cpu[p(cpu.len(), 50)],
                    cpu[p(cpu.len(), 95)],
                    gpu[p(gpu.len(), 50)],
                    gpu[p(gpu.len(), 95)]
                );
                let mut ui = r.ui_ms.clone();
                ui.sort_by(f64::total_cmp);
                if !ui.is_empty() {
                    println!(
                        "ui: cpu median {:.3} ms p95 {:.3} ms (budget 1 ms)",
                        ui[p(ui.len(), 50)],
                        ui[p(ui.len(), 95)]
                    );
                }
            }
            el.exit();
        }
        r.title_at += real_dt;
        if r.title_at > 0.25 {
            r.title_at = 0.0;
            r.window.set_title(&format!(
                "Fate · {} · {:.1} ms",
                r.renderer.backend(),
                r.demo.frame_ms()
            ));
        }
        Ok(())
    }
}

/// Writes the play-mode input log, if asked.
fn write_inputs(args: &Args, demo: &Demo) {
    if let (Some(path), Some(log)) = (&args.record_inputs, demo.input_log()) {
        match std::fs::write(path, log.to_ron()) {
            Ok(()) => println!(
                "recorded {} ({} ticks, {} hashes)",
                path.display(),
                log.ticks,
                log.hashes.len()
            ),
            Err(e) => eprintln!("cannot write {}: {e}", path.display()),
        }
    }
}

/// Feeds gilrs gamepad events into the input state.
fn poll_gamepads(r: &mut Running) {
    use fate_ui::settings::{PadAxis, PadButton};
    use gilrs::{Axis, Button, EventType};
    let Some(g) = r.gilrs.as_mut() else { return };
    let button = |b: Button| {
        Some(match b {
            Button::South => PadButton::South,
            Button::East => PadButton::East,
            Button::West => PadButton::West,
            Button::North => PadButton::North,
            Button::LeftTrigger => PadButton::LeftBumper,
            Button::RightTrigger => PadButton::RightBumper,
            Button::Select => PadButton::View,
            Button::Start => PadButton::Menu,
            Button::LeftThumb => PadButton::LeftStick,
            Button::RightThumb => PadButton::RightStick,
            Button::DPadUp => PadButton::DPadUp,
            Button::DPadDown => PadButton::DPadDown,
            Button::DPadLeft => PadButton::DPadLeft,
            Button::DPadRight => PadButton::DPadRight,
            _ => return None,
        })
    };
    while let Some(ev) = g.next_event() {
        match ev.event {
            EventType::ButtonPressed(b, _) => {
                if let Some(p) = button(b) {
                    r.ui.input.pad_button(p, true);
                }
            }
            EventType::ButtonReleased(b, _) => {
                if let Some(p) = button(b) {
                    r.ui.input.pad_button(p, false);
                }
            }
            // Triggers arrive as analogue buttons.
            EventType::ButtonChanged(Button::LeftTrigger2, v, _) => {
                r.ui.input.pad_axis(PadAxis::LeftTrigger, v)
            }
            EventType::ButtonChanged(Button::RightTrigger2, v, _) => {
                r.ui.input.pad_axis(PadAxis::RightTrigger, v)
            }
            // gilrs has up positive on sticks; Fate uses down positive.
            EventType::AxisChanged(Axis::LeftStickX, v, _) => {
                r.ui.input.pad_axis(PadAxis::LeftX, v)
            }
            EventType::AxisChanged(Axis::LeftStickY, v, _) => {
                r.ui.input.pad_axis(PadAxis::LeftY, -v)
            }
            EventType::AxisChanged(Axis::RightStickX, v, _) => {
                r.ui.input.pad_axis(PadAxis::RightX, v)
            }
            EventType::AxisChanged(Axis::RightStickY, v, _) => {
                r.ui.input.pad_axis(PadAxis::RightY, -v)
            }
            EventType::Disconnected => r.ui.input.release_all(),
            _ => {}
        }
    }
}

fn save_png(path: &std::path::Path, img: &fate_render::Image) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&img.rgba)?;
    Ok(())
}

impl ApplicationHandler for Client {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.run.is_none()
            && let Err(e) = self.start(el)
        {
            self.error = Some(e);
            el.exit();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                // Fold the solo store's journal into its snapshot (FATE-136).
                if let Some(r) = self.run.as_mut() {
                    r.demo.compact_meta();
                }
                el.exit()
            }
            WindowEvent::Resized(s) => {
                if let Some(r) = self.run.as_mut() {
                    r.renderer.resize(s.width, s.height);
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.redraw(el) {
                    self.error = Some(e);
                    el.exit();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let Some(r) = self.run.as_mut() else { return };
                let down = event.state == ElementState::Pressed;
                if event.repeat {
                    return;
                }
                let name = match &event.logical_key {
                    Key::Named(n) => format!("{n:?}"),
                    Key::Character(c) => c.to_string(),
                    _ => return,
                };
                let typing = r.ui.typing();
                r.ui.key(&name, down);
                if down && let Some(t) = &event.text {
                    r.ui.text(t);
                }
                if typing {
                    return;
                }
                // Debug (FATE-32): load a cargo item into the bed, L loose, K
                // strapped. Neither key is bound to an action.
                if down && (name.eq_ignore_ascii_case("l") || name.eq_ignore_ascii_case("k")) {
                    r.demo.load_cargo(name.eq_ignore_ascii_case("k"));
                }
                if down && name == "F8" {
                    r.demo.toggle_photo_mode();
                }
                if down && r.demo.photo.active && name.eq_ignore_ascii_case("h") {
                    r.demo.photo.hide_hud = !r.demo.photo.hide_hud;
                }
                if r.demo.photo.active && down {
                    let step = 0.08;
                    match name.to_ascii_lowercase().as_str() {
                        "w" => r.demo.photo.move_local(1.0, 0.0, 0.0, step),
                        "s" => r.demo.photo.move_local(-1.0, 0.0, 0.0, step),
                        "d" => r.demo.photo.move_local(0.0, 1.0, 0.0, step),
                        "a" => r.demo.photo.move_local(0.0, -1.0, 0.0, step),
                        "e" => r.demo.photo.move_local(0.0, 0.0, 1.0, step),
                        "q" => r.demo.photo.move_local(0.0, 0.0, -1.0, step),
                        _ => {}
                    }
                }
                if down
                    && name.eq_ignore_ascii_case("p")
                    && let Some(s) = r.demo.showcase.as_mut()
                {
                    s.flash_on = !s.flash_on;
                }
                // Cutscene preview (FATE-37): scrub the timeline.
                if down && let Some(p) = r.demo.preview.as_mut() {
                    match name.as_str() {
                        "ArrowLeft" => p.t = (p.t - 0.5).max(0.0),
                        "ArrowRight" => p.t = (p.t + 0.5).min(p.timeline.duration_s),
                        "Space" => p.playing = !p.playing,
                        "Home" => p.t = 0.0,
                        _ => {}
                    }
                }
            }
            WindowEvent::Focused(false) => {
                if let Some(r) = self.run.as_mut() {
                    r.ui.input.release_all();
                    // Pause a game in play mode; screenshot runs carry on,
                    // and a networked match cannot pause.
                    if r.demo.playing() && self.args.screenshot.is_none() && r.demo.net.is_none() {
                        r.ui.pause();
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if let Some(r) = self.run.as_mut() {
                    let down = state == ElementState::Pressed;
                    let b = match button {
                        MouseButton::Right => 1,
                        MouseButton::Middle => 2,
                        _ => 0,
                    };
                    r.ui.pointer_button(b, down);
                    if button == MouseButton::Left && !r.demo.playing() {
                        r.dragging = down;
                        r.drag = None;
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(r) = self.run.as_mut() {
                    r.ui.pointer_moved(position.x as f32, position.y as f32);
                    if r.dragging && !r.ui.menu.is_open() {
                        if let Some(p) = r.drag {
                            let dx = -(position.x - p.x) as f32 * 0.005;
                            let dy = (position.y - p.y) as f32 * 0.005;
                            if r.demo.photo.active {
                                r.demo.photo.rotate(dx, -dy);
                            } else {
                                r.demo.mode = CameraMode::Orbit;
                                r.demo.orbit.rotate(dx, dy);
                            }
                        }
                        r.drag = Some(position);
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(r) = self.run.as_mut() {
                    let lines = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                    };
                    if lines != 0.0 {
                        r.ui.input.wheel(if lines > 0.0 {
                            fate_ui::settings::Wheel::Up
                        } else {
                            fate_ui::settings::Wheel::Down
                        });
                    }
                    if !r.demo.playing() {
                        r.demo.orbit.zoom(0.9f32.powf(lines));
                    }
                }
            }
            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _el: &ActiveEventLoop,
        _id: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        if let (Some(r), winit::event::DeviceEvent::MouseMotion { delta }) =
            (self.run.as_mut(), event)
            && r.grabbed
        {
            r.ui.input.mouse_motion(delta.0 as f32, delta.1 as f32);
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        // Every way out (quit, screenshot, frame limit, window close) ends
        // here: save the play-mode recording once.
        if let Some(r) = &self.run {
            write_inputs(&self.args, &r.demo);
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(r) = self.run.as_ref() {
            r.window.request_redraw();
        }
    }
}

/// The per-user folder playtest builds save into: Application Support on
/// macOS, `%APPDATA%` on Windows, the XDG data folder elsewhere.
fn user_data_dir() -> PathBuf {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let home = env("HOME").unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Fate")
    } else if cfg!(target_os = "windows") {
        env("APPDATA").unwrap_or(home).join("Fate")
    } else {
        env("XDG_DATA_HOME")
            .unwrap_or_else(|| home.join(".local/share"))
            .join("fate")
    }
}

impl Client {
    /// Where settings, the inventory save and feedback go.
    /// Saves the current scene and starts `scene` in its place, with the
    /// same save folder and sound (FATE-53: the next mission, or a title
    /// mission row).
    fn switch_scene(&mut self, scene: &str) -> Result<()> {
        let dir = self.save_dir();
        let seed = self.args.seed;
        let time = self.args.time_option()?;
        let irradiance = self.args.irradiance()?;
        let Some(r) = self.run.as_mut() else {
            return Ok(());
        };
        if let Err(e) = r.demo.save_now() {
            eprintln!("fate-client-native: not saved before {scene}: {e}");
        }
        r.demo.compact_meta();
        let play = r.demo.playing();
        r.renderer.lighting = match &time {
            Some(TimeOption::Preset(lighting)) => *lighting,
            _ => Default::default(),
        };
        let mut demo =
            Demo::with_mode(&mut r.renderer, scene, seed, play).map_err(anyhow::Error::msg)?;
        if let Some(time) = time {
            demo.set_time(time);
        }
        demo.weather.set_option(&self.args.weather);
        demo.decals.hidden = self.args.no_decals;
        if let Some(tier) = irradiance {
            demo.set_irradiance(tier);
        }
        demo.show_overlay = !r.ui.show_hud;
        if let Some(m) = &r.mixer {
            demo.attach_audio(m.clone());
        }
        // The old scene's stores close before the new one opens them.
        drop(std::mem::replace(&mut r.demo, demo));
        let loaded = attach_stores(&dir, &mut r.demo);
        r.ui.set_can_continue(loaded);
        if let Some(activity) = r.demo.pick_at_start() {
            r.ui.open_roster(fate_ui::roster::RosterMode::Pick { activity });
        }
        println!("fate-client-native: playing {scene}");
        Ok(())
    }

    /// Leaves the title for the match the queue found (FATE-60): joins
    /// with its token, and the flow is playing.
    fn connect_to_match(&mut self, addr: &str, token: &[u8]) -> Result<()> {
        match self.join_now(addr, token) {
            Ok(()) => {
                if let Some(r) = self.run.as_mut() {
                    r.ui.menu = fate_ui::menu::MenuState::closed();
                    if let Some(o) = r.ui.online.as_mut() {
                        o.flow.playing();
                    }
                }
                Ok(())
            }
            Err(e) => {
                eprintln!("fate-client-native: could not join the match: {e:#}");
                if let Some(o) = self.run.as_mut().and_then(|r| r.ui.online.as_mut()) {
                    o.flow.match_over(demo::clock_ms() as u64);
                }
                Ok(())
            }
        }
    }

    /// Leaves the scene for a match on the server at `addr` (FATE-57).
    fn join_now(&mut self, addr: &str, token: &[u8]) -> Result<()> {
        let args = &self.args;
        let Some(r) = self.run.as_mut() else {
            return Ok(());
        };
        let mut demo = join_server(&mut r.renderer, args, addr, token)?;
        if let Some(tier) = args.irradiance()? {
            demo.set_irradiance(tier);
        }
        demo.show_overlay = !r.ui.show_hud;
        if let Some(m) = &r.mixer {
            demo.attach_audio(m.clone());
        }
        drop(std::mem::replace(&mut r.demo, demo));
        println!("fate-client-native: joined {addr}");
        Ok(())
    }

    fn save_dir(&self) -> PathBuf {
        match (&self.args.save_dir, self.args.playtest) {
            (Some(d), _) => d.clone(),
            (None, true) => user_data_dir(),
            (None, false) => PathBuf::from("save"),
        }
    }

    fn settings_path(&self) -> PathBuf {
        self.args
            .settings
            .clone()
            .unwrap_or_else(|| self.save_dir().join("settings.ron"))
    }
}

impl Args {
    fn irradiance(&self) -> Result<Option<fate_render::irradiance::Tier>> {
        self.gi
            .as_deref()
            .map(|value| {
                fate_render::irradiance::Tier::parse(value).context("--gi must be off, low or high")
            })
            .transpose()
    }

    fn time_option(&self) -> Result<Option<TimeOption>> {
        let mut time = match (&self.time, self.time_speed) {
            (None, None) => return Ok(None),
            (None, Some(_)) => TimeOption::Clock(Default::default()),
            (Some(value), _) => TimeOption::parse(value).with_context(|| {
                format!(
                    "invalid --time {value:?}, expected cycle, an hour (0–24), or a lighting preset"
                )
            })?,
        };
        if let Some(speed) = self.time_speed {
            anyhow::ensure!(
                speed.is_finite() && speed >= 0.0,
                "--time-speed must be finite and nonnegative"
            );
            let TimeOption::Clock(clock) = &mut time else {
                anyhow::bail!("--time-speed requires a cycle or numeric --time");
            };
            clock.set_speed(speed);
        }
        Ok(Some(time))
    }
}

/// UTC date and time of `secs` since the Unix epoch, as `YYYYMMDD-HHMMSS`
/// (the civil-from-days algorithm; no date crate needed).
fn utc_stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Writes a feedback folder: `<save dir>/feedback/<UTC stamp>/` with
/// `note.txt`, `screenshot.png`, `session.fateinputs.ron` (play mode) and
/// `info.txt`. Returns the folder.
fn save_feedback(
    base: &std::path::Path,
    note: &str,
    img: &fate_render::Image,
    demo: &Demo,
    r: &Renderer,
) -> Result<PathBuf> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let dir = base.join("feedback").join(utc_stamp(now));
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    std::fs::write(dir.join("note.txt"), format!("{note}\n"))?;
    save_png(&dir.join("screenshot.png"), img)?;
    let replay = match demo.input_log() {
        Some(log) => {
            std::fs::write(dir.join("session.fateinputs.ron"), log.to_ron())?;
            "session.fateinputs.ron: every input since the scene started; replay it with\n  fate-sim-run --inputs session.fateinputs.ron\n"
        }
        None => "No replay: the scene was not in play mode.\n",
    };
    let info = format!(
        "{}\nscene: {}\ntick: {} ({:.1} s)\nrenderer: {} on {}, {} preset\nos: {} {}\n\n{replay}",
        version_line(),
        demo.scenario(),
        demo.tick(),
        f64::from(demo.tick()) / f64::from(fate_core::TICK_HZ),
        r.backend(),
        r.adapter_name(),
        r.preset().name(),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    std::fs::write(dir.join("info.txt"), info)?;
    Ok(dir)
}

fn main() -> Result<()> {
    let mut args = Args::parse();
    if args.no_water {
        crate::demo::terrain_view::DRAW_WATER.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    if args.nav {
        crate::demo::terrain_view::SHOW_NAV.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if args.playtest {
        let p = playtest::Playtest::builtin();
        args.scene = p.scene();
        args.play = p.play;
        args.menu = p.title_menu;
    }
    if let Some(code) = account_commands(&args)? {
        std::process::exit(code);
    }
    if args.print_version {
        println!("{}", version_line());
        return Ok(());
    }
    if let Some(dir) = &args.weapons_capture {
        return garage_capture::run_weapons(dir);
    }
    if let Some(dir) = &args.pad_capture {
        return garage_capture::run_pad(dir);
    }
    if let Some(dir) = &args.workbench_capture {
        return workbench_capture::run(dir);
    }
    if let Some(dir) = &args.visual_smoke {
        return visual_smoke::run(dir);
    }
    if let Some(dir) = &args.roster_capture {
        return garage_capture::run_roster(dir);
    }
    if let Some(p) = &args.water_gpu {
        let size = args
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .context("--size must be WIDTHxHEIGHT")?;
        return water_capture::gpu(p, size, args.frames.unwrap_or(60));
    }
    if let Some(dir) = &args.sky_capture {
        return sky_capture::run(dir);
    }
    if let Some(dir) = &args.wind_capture {
        return wind_capture::run(dir);
    }
    if let Some(p) = &args.cull_gpu {
        let size = args
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .context("--size must be WIDTHxHEIGHT")?;
        let preset =
            PresetId::parse(&args.preset).context("--preset must be low, medium or high")?;
        return cull_capture::gpu(p, size, preset, args.frames.unwrap_or(20));
    }
    if let Some(dir) = &args.cull_capture {
        let size = args
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .context("--size must be WIDTHxHEIGHT")?;
        let preset =
            PresetId::parse(&args.preset).context("--preset must be low, medium or high")?;
        return cull_capture::run(dir, size, preset);
    }
    if let Some(p) = &args.postfx_gpu {
        let size = args
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .context("--size must be WIDTHxHEIGHT")?;
        let preset =
            PresetId::parse(&args.preset).context("--preset must be low, medium or high")?;
        return postfx_capture::gpu(p, size, preset, args.frames.unwrap_or(30));
    }
    if let Some(dir) = &args.postfx_capture {
        let size = args
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .context("--size must be WIDTHxHEIGHT")?;
        let preset =
            PresetId::parse(&args.preset).context("--preset must be low, medium or high")?;
        return postfx_capture::run(dir, size, preset);
    }
    if let Some(dir) = &args.world_capture {
        return world_capture::run(dir);
    }
    if let Some(dir) = &args.weather_capture {
        return weather_capture::run(dir, args.frames.unwrap_or(60));
    }
    if let Some(dir) = &args.decals_capture {
        return decals_capture::run(dir, args.frames.unwrap_or(60));
    }
    if let Some(dir) = &args.dressing_capture {
        if let Some(label) = &args.dressing_materials {
            return dressing_capture::run_materials(dir, label);
        }
        return dressing_capture::run(dir, args.dressing_strays, args.dressing_cover);
    }
    if let Some(dir) = &args.landmark_capture {
        return world_capture::run_landmarks(dir);
    }
    if let Some(dir) = &args.structures_capture {
        return structures_capture::run(dir, args.frames.unwrap_or(60));
    }
    if let Some(dir) = &args.far_capture {
        return far_capture::run(dir, args.frames.unwrap_or(60));
    }
    if let Some(dir) = &args.water_capture {
        return water_capture::run(dir);
    }
    if let Some(dir) = &args.repair_capture {
        return garage_capture::run_repair(dir);
    }
    if let Some(dir) = &args.camp_capture {
        return camp_capture::run(dir);
    }
    if let Some(dir) = &args.map_capture {
        return map_capture::run(dir);
    }
    if let Some(dir) = &args.excavator_capture {
        return excavator_capture::run(dir);
    }
    if let Some(dir) = &args.nav_capture {
        return nav_capture::run(dir);
    }
    if let Some(dir) = &args.terrain_capture {
        return terrain_capture::run(dir);
    }
    if let Some(dir) = &args.tread_capture {
        return tread_capture::run(dir);
    }
    if let Some(dir) = &args.perf_capture {
        if let Some(addr) = &args.join {
            return perf_capture::run_net(dir, &args.preset, args.perf_frames, |r| {
                join_server(r, &args, addr, args.join_token.as_bytes())
            });
        }
        return perf_capture::run(
            dir,
            args.perf_scenes.as_deref(),
            &args.preset,
            !args.no_model_lods,
        );
    }
    if let Some(dir) = &args.lod_capture {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        return lod_capture::run(dir, &root);
    }
    if let Some(dir) = &args.m2_capture {
        return m2_capture::run(dir);
    }
    if let Some(dir) = &args.pipes_capture {
        return pipes_capture::run(dir);
    }
    if let Some(dir) = &args.pumps_capture {
        return pumps_capture::run(dir);
    }
    if let Some(dir) = &args.aim_capture {
        return aim_capture::run(dir);
    }
    if let Some(dir) = &args.camera_aim_capture {
        return aim_capture::run_modes(dir);
    }
    if let Some(dir) = &args.orbit_pitch_capture {
        return orbit_capture::run(dir);
    }
    if let Some(dir) = &args.cue_capture {
        return cue_capture::run(dir);
    }
    if let Some(dir) = &args.brawl_capture {
        return brawl_capture::run(dir);
    }
    if let Some(dir) = &args.quarry_capture {
        return quarry_capture::run(dir);
    }
    if let Some(dir) = &args.hollow_capture {
        return hollow_capture::run(dir);
    }
    if let Some(dir) = &args.garage_capture {
        return garage_capture::run(dir);
    }
    if let Some(dir) = &args.frame_capture {
        return dent_capture::frames(dir);
    }
    if let Some(dir) = &args.camera_capture {
        return dent_capture::camera(dir);
    }
    if let Some(dir) = &args.crash_capture {
        return dent_capture::crash(dir);
    }
    if let Some(dir) = &args.dent_capture {
        return dent_capture::run(dir);
    }
    if let Some(id) = &args.vfx_capture {
        return vfx_capture::run(id, &args.out);
    }
    if let Some(dir) = &args.mission_capture {
        return mission_capture::run(dir, args.seed);
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,fate_render=info".into()),
        )
        .init();
    // Interactive play: vehicle and prop models prepare on the job pool and
    // show when ready, instead of stalling the frame (FATE-131).
    demo::showcase::WAIT_FOR_MODELS.store(false, std::sync::atomic::Ordering::Relaxed);
    let el = EventLoop::new()?;
    el.set_control_flow(ControlFlow::Poll);
    let mut client = Client {
        args,
        run: None,
        error: None,
    };
    el.run_app(&mut client)?;
    if let Some(r) = client.run.as_mut()
        && let Err(e) = r.demo.save_now()
    {
        eprintln!("fate-client-native: saving failed: {e}");
    }
    match client.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The solo store's storage on desktop (FATE-136): two text slots in the
/// save folder (`meta.<profile>.snapshot` and `.journal`).
/// Loads and saves `demo`'s slot, solo store and world in `dir`. Returns
/// whether a save was loaded.
fn attach_stores(dir: &std::path::Path, demo: &mut Demo) -> bool {
    let file = dir.join(format!("{}.ron", demo.save_slot()));
    let loaded =
        match demo.attach_save(Box::new(fate_game::save::FileStore::new(dir.to_path_buf()))) {
            Ok(true) => {
                println!("fate-client-native: loaded {}", file.display());
                true
            }
            Ok(false) => false,
            Err(e) => {
                eprintln!("fate-client-native: {} not loaded: {e}", file.display());
                false
            }
        };
    // The player's solo store (FATE-136): profile 0, beside the saves.
    let meta = fate_client_web_solo_storage(dir);
    if let Err(e) = demo.attach_meta(meta, "profile-0") {
        eprintln!("fate-client-native: solo store off: {e}");
    }
    // The solo map keeps its terrain edits (FATE-47, FATE-52).
    let worlds = dir.join("worlds");
    match demo.attach_world_store(Box::new(fate_world::persist::FileWorldStore::new(&worlds))) {
        Ok(Some(id)) => println!("fate-client-native: world {} in {}", id.0, worlds.display()),
        Ok(None) => {}
        Err(e) => eprintln!("fate-client-native: world saves off: {e}"),
    }
    loaded
}

fn fate_client_web_solo_storage(
    dir: &std::path::Path,
) -> Box<dyn fate_meta_memory::persist::SoloStorage> {
    Box::new(demo::solo_meta::SlotStorage::new(
        Box::new(fate_game::save::FileStore::new(dir.to_path_buf())),
        "profile-0",
    ))
}

/// Connects to an activity server, waits for its `JoinAccepted`, and builds
/// the match's scene as the server did (FATE-57 part 3).
fn join_server(renderer: &mut Renderer, args: &Args, addr: &str, token: &[u8]) -> Result<Demo> {
    use fate_transport::Transport;
    use fate_transport::endpoint::{Route, match_urls};
    use fate_transport::native::{ClientOptions, NativeClient, WT_TIMEOUT, parse_hash};
    let urls = match_urls(
        addr,
        &Route {
            ws_template: args.join_ws_url.clone(),
            ws_port: args.join_ws,
            webtransport: args.join_wt == "on",
        },
    )
    .map_err(|e| anyhow::anyhow!("joining {addr}: {e}"))?;
    let mut link = NativeClient::connect(ClientOptions {
        wt_url: urls.wt,
        cert_hashes: args
            .join_hash
            .as_deref()
            .and_then(parse_hash)
            .into_iter()
            .collect(),
        ws_url: Some(urls.ws),
        wt_timeout: WT_TIMEOUT,
        join: fate_net::netplay::NetPlay::join(token),
    })
    .map_err(|e| anyhow::anyhow!("joining {addr}: {e}"))?;
    eprintln!(
        "connected to {addr} over {:?} in {:?}",
        link.kind(),
        link.connect_time()
    );
    // Everything up to and including JoinAccepted, replayed into the scene.
    let start = Instant::now();
    let mut early = Vec::new();
    let (activity, seed) = loop {
        let mut found = None;
        for i in link.poll() {
            if let fate_transport::Incoming::Event(fate_net::events::Event::JoinAccepted {
                activity_cfg,
                world_seed,
                ..
            }) = &i
            {
                found = Some((activity_cfg.clone(), *world_seed));
            }
            if let fate_transport::Incoming::Event(fate_net::events::Event::Kick { reason }) = &i {
                anyhow::bail!("the server refused the join: {reason:?}");
            }
            early.push(i);
        }
        if let Some(f) = found {
            break f;
        }
        anyhow::ensure!(
            start.elapsed() < Duration::from_secs(10),
            "no JoinAccepted from {addr} in 10 s"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let scene = fate_game::activity::find(&activity)
        .map(|d| d.scenario)
        .unwrap_or(activity.clone());
    let players = fate_game::scenarios::make(&scene)
        .map(|s| usize::from(s.players()))
        .context("the server's scene is not in this build")?;
    eprintln!("joined {activity} (scene {scene}, seed {seed})");
    let session = NetSession::new(players, Box::new(link));
    let mut demo = Demo::networked(renderer, &scene, seed, session).map_err(anyhow::Error::msg)?;
    if let Some(net) = demo.net.as_mut() {
        for i in early {
            match i {
                fate_transport::Incoming::Event(e) => net.play.on_event(&mut demo.app, &e),
                fate_transport::Incoming::Datagram(d) => net.play.on_datagram(&d, 0),
                fate_transport::Incoming::Closed(c) => net.closed = Some(c),
            }
        }
    }
    Ok(demo)
}

/// The sign-in commands (FATE-99), which run and exit: `Some(exit code)`.
/// With only `--meta`, signs in beside the game's start and returns `None`.
fn account_commands(args: &Args) -> Result<Option<i32>> {
    use account::{Keychain, Meta, Provider, TokenStore};
    if args.sign_out {
        Keychain::APP.clear()?;
        println!("signed out: the token is gone from the keychain");
        return Ok(Some(0));
    }
    let Some(url) = &args.meta else {
        return Ok(None);
    };
    let meta = Meta {
        url: url.trim_end_matches('/').to_string(),
        db: args.meta_db.clone(),
    };
    if args.link_account || args.recover_account {
        let provider = Provider::configured(
            args.issuer.as_deref(),
            args.client_id.as_deref(),
            args.redirect_port,
        )?
        .context(
            "no identity provider: pass --issuer, or use a build made with FATE_OIDC_ISSUER",
        )?;
        let id_token = provider.id_token(&account::open_browser)?;
        let acc = if args.link_account {
            meta.sign_in(&Keychain::APP)?;
            meta.link(&Keychain::APP, &id_token)?
        } else {
            meta.recover(&Keychain::APP, &id_token)?
        };
        println!(
            "{} account {} ({})",
            if args.link_account {
                "linked"
            } else {
                "recovered"
            },
            acc.id,
            acc.display_name
        );
        return Ok(Some(0));
    }
    // Sign in without holding up the start; the game plays on either way.
    std::thread::spawn(move || match meta.sign_in(&Keychain::APP) {
        Ok(a) => eprintln!("fate: signed in as account {} ({})", a.id, a.display_name),
        Err(e) => eprintln!("fate: sign-in failed, playing solo: {e:#}"),
    });
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_line_names_the_package() {
        assert!(version_line().starts_with("fate-client-native "));
    }

    #[test]
    fn defaults_show_the_pickup() {
        let a = Args::parse_from(["fate-client-native"]);
        assert_eq!(a.scene, "smoke.pickup1");
        assert_eq!(a.backend, "auto");
    }
}
