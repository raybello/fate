//! The browser entry point: renderer on a canvas, the demo and the UI in a
//! `requestAnimationFrame` loop, and the DOM's input fed to the UI
//! (keyboard on the window; mouse, wheel and pointer lock on the canvas;
//! gamepads polled through the Gamepad API each frame).

use std::cell::{Cell, RefCell, RefMut};
use std::rc::Rc;

use fate_render::{BackendPreference, PresetId, RenderConfig, Renderer, SurfaceTarget};
use fate_ui::settings::{Action, PadAxis, PadButton, Wheel};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use super::UrlOptions;
use crate::demo::game_ui::GameUi;
use crate::demo::{CameraMode, Demo};

/// localStorage key of the player's settings (RON).
const SETTINGS_KEY: &str = "fate.settings";

thread_local! {
    /// The player's lobby, once its connection is open (FATE-60).
    static LOBBY: RefCell<Option<crate::web_lobby::ModuleLobby>> = const { RefCell::new(None) };
    /// Set by the panic hook on the first panic so later rAF, input and async
    /// callbacks stop cleanly instead of hitting `RefCell already borrowed`.
    static PANICKED: Cell<bool> = const { Cell::new(false) };
}

fn panicked() -> bool {
    PANICKED.with(Cell::get)
}

/// Mutably borrows the frame loop state, returning `None` if a panic already
/// occurred or the cell is already borrowed.
fn try_borrow_loop(state: &Rc<RefCell<Loop>>) -> Option<RefMut<'_, Loop>> {
    if panicked() {
        return None;
    }
    state.try_borrow_mut().ok()
}

/// Installs a panic hook that logs the first panic once and shows `#error`
/// instead of letting later frames cascade on a poisoned `RefCell`.
fn install_panic_hook() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            let first = !PANICKED.with(|p| p.replace(true));
            if !first {
                return;
            }
            console_error_panic_hook::hook(info);
            if let Some(el) = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.get_element_by_id("error"))
            {
                let msg = format!(
                    "Fate encountered an error and stopped:\n{info}\n\nReload the page to retry."
                );
                el.set_text_content(Some(&msg));
                let _ = el.set_attribute("style", "display: block");
            }
        }));
    });
}

/// The URL keys of a match from the queue: dropped on the way in and out.
const MATCH_KEYS: [&str; 9] = [
    "join",
    "scene",
    "token",
    "tokenhex",
    "lobby_match",
    "activity",
    "results",
    "menu",
    "play",
];

fn err(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn drawable(canvas: &web_sys::HtmlCanvasElement, dpr: f64) -> (u32, u32) {
    let w = (f64::from(canvas.client_width()) * dpr).round().max(1.0) as u32;
    let h = (f64::from(canvas.client_height()) * dpr).round().max(1.0) as u32;
    (w, h)
}

/// Everything the frame loop and the DOM listeners share.
struct Loop {
    renderer: Renderer,
    demo: Demo,
    ui: GameUi,
    status: String,
    last: Option<f64>,
    pad: [bool; 16],
    /// The canvas holds the pointer lock.
    locked: bool,
    /// Smoothed main-thread time of our frame callback, ms.
    cpu_ms: f64,
    /// Per frame, newest last: `(interval_ms, cpu_ms, triangles)` tuples, at most
    /// `FRAME_LOG` frames (FATE-37: the frame-interval chart of the VFX prewarm).
    frame_log: std::collections::VecDeque<(f32, f32, u64, f32, u32)>,
    /// Reusable buffer for joining `frame_log` into `data-frame-log`.
    frame_log_buf: String,
    /// Frames drawn.
    frames: u64,
    /// Cached `window.performance` handle (avoids per-frame JS lookups).
    perf: Option<web_sys::Performance>,
    /// Cached `window.__fateFrameMs` JS array (avoids per-frame Reflect lookups).
    frame_ms_arr: Option<js_sys::Array>,
    /// Cached DOM attribute states so we never poll or rewrite unchanged values.
    last_audio: Option<bool>,
    last_menu: Option<&'static str>,
    last_inventory_g: Option<u64>,
    first_frame_logged: bool,
    vfx_warm_logged: bool,
    detail_logged: bool,
    scene_logged: bool,
    models_logged: bool,
    /// Smoothed per-phase main-thread times, ms: `[demo, ui, render, detail, glue]`.
    phase_ms: [f64; 5],
    /// Sound (FATE-39).
    audio: crate::web_audio::WebAudio,
    /// The save store (IndexedDB): while it opens the scene does not step,
    /// so a saved checkpoint resumes before play.
    save: SaveState,
    /// When the store started opening, ms since navigation.
    save_wait_from: f64,
    /// Saved and reloading into another scene (FATE-53): the scene stops.
    switching: bool,
    /// This page plays a match from the queue (FATE-60): its id and
    /// activity, for the way back to the results.
    lobby_match: Option<(u64, String)>,
    /// Back from a match: its id and activity, whose results to show.
    results: Option<(u64, String)>,
    /// `demo` is still the empty one the title menu runs on (FATE-65).
    loading: bool,
    /// The scene's rehearsal in a worker, and until when the scene waits for
    /// it, ms since navigation.
    rehearsal: Option<(crate::rehearse::Rehearsal, f64)>,
    /// Frames left that stream nothing: the scene just appeared or started,
    /// which is work enough (FATE-65).
    settling: u32,
}

/// Where the save store is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SaveState {
    /// Opening; the scene waits (at most [`SAVE_WAIT_MS`]).
    Pending,
    /// Open, and being attached a step a frame; the scene waits.
    Attaching,
    /// Attached, or the scene keeps no saves.
    Ready,
    /// IndexedDB failed or did not open in time (private mode, storage
    /// blocked): the game plays without saves.
    Unavailable,
}

/// How long the scene waits for the save store before playing without it,
/// ms. A first-visit open is usually well under a second.
const SAVE_WAIT_MS: f64 = 3000.0;

/// How long the scene waits, once it is in, for its rehearsal to finish, ms.
/// It is usually done by then; a player who starts at once waits a moment
/// in place of a stutter.
const REHEARSAL_WAIT_MS: f64 = 2000.0;

/// Frames that stream nothing after the scene appears, and after it starts.
const SETTLE_FRAMES: u32 = 3;

/// The notice when saves are off.
const SAVES_OFF: &str =
    "Saves are unavailable in this browser (storage blocked); playing without saves.";

/// Starts the client on the canvas with id `canvas_id`. Resolves once the
/// renderer is up and the frame loop is running; the canvas then carries
/// `data-backend` (`WebGPU` or `WebGL2`) for tests and screenshots.
#[wasm_bindgen]
pub async fn start(canvas_id: String) -> Result<(), JsValue> {
    install_panic_hook();
    // Logs go to the console at INFO and up, and not into the page's
    // performance timeline: tracing-wasm's default (TRACE, every event a
    // `performance.measure`) kept an entry per log line for the session
    // (FATE-131). A profiling build (`--features perf`) keeps the timings,
    // which `scripts/perf-web.mjs` reads.
    let mut cfg = tracing_wasm::WASMLayerConfigBuilder::new();
    cfg.set_max_level(tracing::Level::INFO)
        .set_report_logs_in_timings(cfg!(feature = "perf"));
    tracing_wasm::set_as_global_default_with_config(cfg.build());
    // Interactive play: models prepare a slice per frame and show when
    // ready, and terrain uploads keep to their budget (FATE-131).
    crate::demo::showcase::WAIT_FOR_MODELS.store(false, std::sync::atomic::Ordering::Relaxed);
    let window = web_sys::window().ok_or("no window")?;
    // Start-up phases, ms since navigation, for load-time reports (FATE-119).
    let now = || {
        web_sys::window()
            .and_then(|w| w.performance())
            .map_or(0.0, |p| p.now())
    };
    let t_start = now();
    let document = window.document().ok_or("no document")?;
    let canvas: web_sys::HtmlCanvasElement = document
        .get_element_by_id(&canvas_id)
        .ok_or_else(|| err(format!("no element #{canvas_id}")))?
        .dyn_into()?;
    let opts = UrlOptions::parse(&window.location().search()?);
    let isolated = js_sys::Reflect::get(&window, &"crossOriginIsolated".into())
        .map(|v| v.is_truthy())
        .unwrap_or(false);

    let dpr = window.device_pixel_ratio();
    let (w, h) = drawable(&canvas, dpr);
    canvas.set_width(w);
    canvas.set_height(h);
    let mut cfg = RenderConfig::new(w, h);
    if opts.force_webgl2 {
        cfg.backend = BackendPreference::Gl;
    }
    cfg.preset = PresetId::parse(&opts.preset).unwrap_or(PresetId::Medium);
    let mut renderer = Renderer::new(SurfaceTarget::Canvas(canvas.clone()), cfg)
        .await
        .map_err(err)?;
    renderer.set_model_lods(!opts.lods_off);
    if let Some(on) = opts.gpu_cull {
        renderer.set_gpu_culling(on);
    }
    if let Some(on) = opts.hiz {
        renderer.set_hiz_culling(on);
    }
    renderer.post_mut().enabled = !opts.post_off;
    let time = fate_render::day_night::TimeOption::parse(&opts.time);
    if let Some(fate_render::day_night::TimeOption::Preset(lighting)) = &time {
        renderer.lighting = *lighting;
    }
    let t_renderer = now();
    canvas.set_attribute("data-backend", renderer.backend().name())?;
    canvas.set_attribute(
        "data-gpu-timing",
        if renderer.gpu_timing() { "1" } else { "0" },
    )?;
    canvas.set_attribute(
        "data-gpu-cull",
        if renderer.gpu_culling() { "1" } else { "0" },
    )?;
    canvas.set_attribute(
        "data-mdi",
        if renderer.multi_draw_indirect() {
            "1"
        } else {
            "0"
        },
    )?;
    // Sound (FATE-39): the mixer runs now; Web Audio starts on the first gesture.
    let audio = crate::web_audio::WebAudio::new(&window)?;
    let storage = window.local_storage().ok().flatten();
    let saved = storage
        .as_ref()
        .and_then(|s| s.get_item(SETTINGS_KEY).ok().flatten());
    let preset_in_url = window.location().search()?.contains("preset=");
    let mut ui = GameUi::new(
        &mut renderer,
        saved.as_deref(),
        Box::new(move |text| {
            if let Some(s) = &storage {
                let _ = s.set_item(SETTINGS_KEY, text);
            }
        }),
        false,
    );
    // `?preset=` wins over the saved setting, for tests and screenshots.
    if preset_in_url {
        renderer.set_preset(cfg.preset);
    }
    ui.pixels_per_point = dpr as f32;
    // Off until there is a scene to show it over.
    ui.show_hud = false;
    ui.demo_hud = opts.hud == "demo";
    ui.activity_preview = opts.hud.strip_prefix("activity_").map(str::to_string);
    if opts.playtest {
        ui.set_missions(crate::Playtest::builtin().mission_rows());
    }
    if let Some(m) = &opts.menu {
        ui.open_screen(m).map_err(err)?;
    }
    let mut empty = Demo::empty(&opts.scene);
    empty.show_overlay = false;
    let t_ui = now();

    let state = Rc::new(RefCell::new(Loop {
        renderer,
        demo: empty,
        ui,
        status: format!("WEB  ISOLATED {}", if isolated { "YES" } else { "NO" }),
        last: None,
        pad: [false; 16],
        locked: false,
        cpu_ms: 0.0,
        frame_log: std::collections::VecDeque::new(),
        frame_log_buf: String::new(),
        frames: 0,
        perf: window.performance(),
        frame_ms_arr: None,
        last_audio: None,
        last_menu: None,
        last_inventory_g: None,
        first_frame_logged: false,
        vfx_warm_logged: false,
        detail_logged: false,
        scene_logged: false,
        models_logged: false,
        phase_ms: [0.0; 5],
        audio,
        save: SaveState::Ready,
        save_wait_from: 0.0,
        switching: false,
        lobby_match: opts.lobby_match.zip(opts.lobby_activity.clone()),
        results: opts.results.zip(opts.lobby_activity.clone()),
        loading: true,
        rehearsal: None,
        settling: 0,
    }));
    listen(&window, &document, &canvas, &state)?;
    // Online play (FATE-60): the lobby on the meta store, a wasm module that
    // loads beside the start. Not while playing a match: the page comes back
    // here for the results.
    if let (Some((url, db)), None) = (opts.meta.clone(), opts.lobby_match) {
        let name = opts.join_token.clone();
        wasm_bindgen_futures::spawn_local(async move {
            match crate::web_lobby::ModuleLobby::connect(&url, &db, &name).await {
                Ok(l) => LOBBY.with(|c| *c.borrow_mut() = Some(l)),
                Err(e) => tracing::warn!("meta store {url}: {e:?}"),
            }
        });
    }
    // The sim's models the scene declares stream in first (FATE-132).
    let models = crate::sim_models::for_scene(&opts.scene);
    crate::sim_models::request(&models);
    // The title menu covers the scene, so it shows now and the scene loads
    // behind it (FATE-65). Anything else waits for its scene.
    let title_first = opts.playtest && opts.menu.as_deref() == Some("title");
    if title_first {
        run_frames(&window, &canvas, &state)?;
        crate::demo::next_frame().await;
    }
    let fetched = crate::sim_models::fetch(&models).await;
    let t_models = now();
    // A networked match connects before its scene is built.
    let session = match &opts.join {
        Some(addr) => {
            // A networked match (FATE-57): the network worker owns the
            // WebTransport session (or the WebSocket fallback).
            let urls = fate_transport::endpoint::match_urls(
                addr,
                &fate_transport::endpoint::Route {
                    ws_template: opts.join_ws_url.clone(),
                    ws_port: opts.join_ws,
                    webtransport: opts.join_wt,
                },
            )
            .map_err(|e| err(&e))?;
            let no_webtransport = urls.wt.is_none();
            let link =
                fate_transport::web::WorkerTransport::start(&fate_transport::web::WebOptions {
                    worker_url: "./net-worker.js".into(),
                    wt_url: urls.wt,
                    cert_hashes: opts
                        .join_hash
                        .as_deref()
                        .and_then(fate_transport::cert::parse_hash)
                        .into_iter()
                        .collect(),
                    ws_url: Some(urls.ws),
                    wt_timeout_ms: 3000,
                    no_webtransport,
                    join: fate_net::netplay::NetPlay::join(
                        opts.join_token_hex
                            .as_deref()
                            .unwrap_or(opts.join_token.as_bytes()),
                    ),
                })?;
            let players =
                fate_game::scenarios::make(&opts.scene).map_or(1, |s| usize::from(s.players()));
            Some(crate::demo::NetSession::new(players, Box::new(link)))
        }
        None => None,
    };
    if title_first {
        let r = crate::rehearse::Rehearsal::start(&window, &opts.scene, opts.seed, &models);
        state.borrow_mut().rehearsal = r.map(|r| (r, f64::INFINITY));
    }
    // Behind the menu, a slice in what each frame leaves; with no menu there
    // are no frames yet, and the slice is all of it.
    let mut load = match session {
        Some(net) => crate::demo::SceneLoad::networked(&opts.scene, opts.seed, net),
        None => crate::demo::SceneLoad::new(&opts.scene, opts.seed, opts.play),
    }
    .map_err(err)?;
    let mut demo = loop {
        let slice = crate::demo::task_slice();
        let step = load.step(&mut state.borrow_mut().renderer, &slice);
        if let Some(demo) = step.map_err(err)? {
            break demo;
        }
        crate::demo::next_frame().await;
    };
    if let Some(time) = time {
        demo.set_time(time);
    }
    demo.weather.set_option(&opts.weather);
    demo.decals.hidden = opts.no_decals;
    demo.foliage.density_scale = opts.scatter.max(1);
    if let Some(tier) = opts
        .gi
        .as_deref()
        .and_then(fate_render::irradiance::Tier::parse)
    {
        demo.set_irradiance(tier);
    }
    let save_slot = {
        let s = &mut *state.borrow_mut();
        if let Some(s) = demo.showcase.as_mut() {
            s.flash_on = opts.flash;
        }
        if let (Some(far), Some(t)) = (opts.far, demo.game_terrain.as_mut()) {
            t.far = far;
        }
        demo.attach_audio(s.audio.mixer.clone());
        // Scenes with an inventory (test.scavenge, Mission 1) load and save it
        // in IndexedDB (FATE-34), each in its own slot. Opening the database can
        // take seconds on a first visit (the browser sets up the origin's
        // storage), so the UI and the frame loop do not wait for it: the store
        // is attached when it opens, and the scene does not step until then, so
        // a saved checkpoint resumes before play (FATE-37). `data-save` says
        // whether a save was found.
        let save_slot = demo.inventory_grams().is_some().then(|| demo.save_slot());
        // `?account=workbench` (FATE-136, the workbench capture): the scripted
        // account in a store in memory, so no IndexedDB. The row of its pattern
        // offer goes on the canvas for the script.
        let save_slot = match opts.account.as_deref() {
            Some("workbench") => {
                let row = demo.seed_workbench_account().map_err(err)?;
                let _ = canvas.set_attribute("data-workbench-offer", &row.to_string());
                None
            }
            _ => save_slot,
        };
        if opts.hud.starts_with("reticle_") {
            s.ui.reticle_preview = Some(opts.hud.clone());
            demo.set_chase_focus();
            if opts.hud.ends_with("_sky") {
                demo.chase.look_up = 8.0;
                demo.chase.look_ahead = 14.0;
            } else if opts.hud.ends_with("_ground") {
                demo.chase.look_up = 0.0;
                demo.chase.look_ahead = 12.0;
            }
        }
        s.ui.show_hud = opts.hud != "off";
        demo.show_overlay = !s.ui.show_hud;
        if let Some(activity) = demo.pick_at_start() {
            s.ui.open_roster(fate_ui::roster::RosterMode::Pick { activity });
        }
        s.demo = demo;
        s.loading = false;
        s.settling = SETTLE_FRAMES;
        if let Some((_, until)) = &mut s.rehearsal {
            *until = now() + REHEARSAL_WAIT_MS;
        }
        if save_slot.is_some() {
            s.save = SaveState::Pending;
            s.save_wait_from = now();
        }
        save_slot
    };
    let t_scene = now();
    tracing::info!(
        "start-up (ms since navigation): wasm ready {t_start:.0}, renderer {t_renderer:.0}, \
         ui {t_ui:.0}, sim models {t_models:.0} ({fetched}), scene {} {t_scene:.0}",
        opts.scene,
    );
    // For load-time reports: the same phases on the canvas.
    let _ = canvas.set_attribute(
        "data-startup-ms",
        &format!(
            "wasm={t_start:.0},renderer={t_renderer:.0},ui={t_ui:.0},models={t_models:.0},scene={t_scene:.0}"
        ),
    );
    if let Some(slot) = save_slot {
        let (state, canvas) = (state.clone(), canvas.clone());
        let saves_off = opts.saves_off;
        wasm_bindgen_futures::spawn_local(async move {
            let opened = if saves_off {
                Err(JsValue::from_str("saves=off"))
            } else {
                crate::idb::IdbStore::open(&slot).await
            };
            // The player's world (FATE-47, FATE-52), in the same database.
            let worlds = if saves_off {
                Err(JsValue::from_str("saves=off"))
            } else {
                crate::idb::IdbWorldStore::open().await
            };
            // The save's garage vehicles stream in before it is applied
            // (FATE-132: the scene does not know them).
            let mut opened = opened;
            if let Ok(store) = opened.as_mut() {
                crate::sim_models::fetch(&crate::sim_models::for_save(store, &slot)).await;
            }
            // The player's solo store (FATE-136): its snapshot and journal
            // slots, in the same database.
            let [snap, journal] = crate::demo::solo_meta::slots("profile-0");
            let meta = if saves_off {
                Err(JsValue::from_str("saves=off"))
            } else {
                crate::idb::IdbStore::open_slots(&[&snap, &journal]).await
            };
            // Too late: the scene already started without saves, or the loop panicked.
            {
                let Some(mut s) = try_borrow_loop(&state) else {
                    return;
                };
                if s.save != SaveState::Pending {
                    return;
                }
                // Attaching takes tens of ms in all, so each part gets a frame
                // that streams nothing else (FATE-65).
                s.save = SaveState::Attaching;
            }
            if let Ok(m) = meta {
                crate::demo::next_frame().await;
                let storage = crate::demo::solo_meta::SlotStorage::new(Box::new(m), "profile-0");
                let mut open =
                    crate::demo::solo_meta::SoloMeta::open(Box::new(storage), "profile-0");
                // Fetch sim models for vehicles and items in the solo store
                // (e.g. the starter pickup's gun) before attaching and
                // binding the player vehicle (FATE-132, FATE-136).
                if let Ok(meta_store) = open.as_mut() {
                    let paths = crate::sim_models::for_meta(meta_store);
                    if !paths.is_empty() {
                        crate::sim_models::fetch(&paths).await;
                    }
                }
                crate::demo::next_frame().await;
                let attached = open.and_then(|m| {
                    let Some(mut s) = try_borrow_loop(&state) else {
                        return Ok(());
                    };
                    s.demo.attach_opened_meta(m)
                });
                if let Err(e) = attached {
                    web_sys::console::warn_1(&e.into());
                }
            }
            crate::demo::next_frame().await;
            if panicked() {
                return;
            }
            let found = match opened {
                Ok(store) => {
                    let Some(mut s) = try_borrow_loop(&state) else {
                        return;
                    };
                    match s.demo.attach_save(Box::new(store)) {
                        Ok(found) => Some(found),
                        Err(e) => {
                            web_sys::console::warn_1(&e.into());
                            None
                        }
                    }
                }
                Err(e) => {
                    web_sys::console::warn_1(&e);
                    None
                }
            };
            crate::demo::next_frame().await;
            {
                let Some(mut s) = try_borrow_loop(&state) else {
                    return;
                };
                s.demo.prepare();
            }
            crate::demo::next_frame().await;
            let Some(mut s) = try_borrow_loop(&state) else {
                return;
            };
            match found {
                Some(found) => {
                    s.save = SaveState::Ready;
                    s.ui.set_can_continue(found);
                    let _ = canvas.set_attribute("data-save", if found { "loaded" } else { "new" });
                    // The solo map keeps its terrain edits.
                    let world = match worlds {
                        Ok(store) => s.demo.attach_world_store(Box::new(store)),
                        Err(e) => Err(format!("{e:?}")),
                    };
                    match world {
                        Ok(Some(id)) => {
                            let _ = canvas.set_attribute("data-world", &id.0);
                        }
                        Ok(None) => {}
                        Err(e) => web_sys::console::warn_1(&format!("world saves off: {e}").into()),
                    }
                }
                None => {
                    s.save = SaveState::Unavailable;
                    s.ui.notice(SAVES_OFF);
                    let _ = canvas.set_attribute("data-save", "unavailable");
                }
            }
            let t = web_sys::window()
                .and_then(|w| w.performance())
                .map_or(0.0, |p| p.now());
            let _ = canvas.set_attribute("data-save-ms", &format!("{t:.0}"));
        });
    }

    if !title_first {
        run_frames(&window, &canvas, &state)?;
    }
    Ok(())
}

/// Starts the frame loop.
fn run_frames(
    window: &web_sys::Window,
    canvas: &web_sys::HtmlCanvasElement,
    state: &Rc<RefCell<Loop>>,
) -> Result<(), JsValue> {
    /// The rAF callback, shared so it can schedule itself again.
    type FrameCallback = Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>>;
    let cb: FrameCallback = Rc::new(RefCell::new(None));
    let next = cb.clone();
    let (win, canvas, state) = (window.clone(), canvas.clone(), state.clone());
    *cb.borrow_mut() = Some(Closure::new(move |now_ms: f64| {
        let Some(mut s) = try_borrow_loop(&state) else {
            return;
        };
        frame(&win, &canvas, &mut s, now_ms);
        drop(s);
        if !panicked()
            && let Some(f) = next.borrow().as_ref()
        {
            let _ = win.request_animation_frame(f.as_ref().unchecked_ref());
        }
    }));
    if let Some(f) = cb.borrow().as_ref() {
        window.request_animation_frame(f.as_ref().unchecked_ref())?;
    }
    Ok(())
}

/// Frames kept in `data-frame-log`.
const FRAME_LOG: usize = 3600;

/// One frame: input, the demo, the UI, present.
fn frame(win: &web_sys::Window, canvas: &web_sys::HtmlCanvasElement, s: &mut Loop, now_ms: f64) {
    let perf_now = |s: &Loop| s.perf.as_ref().map_or(0.0, web_sys::Performance::now);
    let t0 = perf_now(s);
    crate::demo::begin_frame_budget(t0);
    crate::demo::hold_streaming(s.settling > 0 || s.save == SaveState::Attaching);
    s.settling = s.settling.saturating_sub(1);
    let dt = s.last.map_or(fate_core::DT_F64, |t| (now_ms - t) / 1e3);
    s.last = Some(now_ms);
    let dpr = win.device_pixel_ratio();
    let (w, h) = drawable(canvas, dpr);
    if (w, h) != s.renderer.size() {
        canvas.set_width(w);
        canvas.set_height(h);
        s.renderer.resize(w, h);
    }
    s.ui.pixels_per_point = dpr as f32;
    follow_lobby(s);
    poll_gamepad(win, &mut s.pad, &mut s.ui);
    let live = s.ui.begin(dt as f32, s.demo.forward_speed());
    if let (Some(f), true) = (live, s.demo.playing()) {
        s.demo.set_live_input(f);
    }
    if s.ui.playing() && s.demo.mode == CameraMode::Orbit {
        let (yaw, pitch) = s.ui.input.actions().look;
        s.demo.orbit.rotate(yaw, pitch);
    }
    if s.ui.input.actions().pressed.contains(&Action::Camera) {
        s.demo.toggle_camera();
    }
    let v = &s.ui.settings;
    s.demo
        .set_volumes(v.master_volume, v.effects_volume, v.music_volume);
    // For tests: whether Web Audio has started (it needs a user gesture).
    let running = s.audio.running();
    if s.last_audio != Some(running) {
        s.last_audio = Some(running);
        let _ = canvas.set_attribute("data-audio", if running { "running" } else { "waiting" });
    }
    let menu = match s.ui.menu.screen() {
        Some(fate_ui::menu::Screen::Title) => "title",
        Some(_) => "open",
        None => "closed",
    };
    if s.last_menu != Some(menu) {
        s.last_menu = Some(menu);
        let _ = canvas.set_attribute("data-menu", menu);
    }
    // A store that has not opened in time: play without saves.
    if s.save == SaveState::Pending && perf_now(s) - s.save_wait_from > SAVE_WAIT_MS {
        s.save = SaveState::Unavailable;
        s.ui.notice(SAVES_OFF);
        let _ = canvas.set_attribute("data-save", "unavailable");
    }
    let was_paused = s.demo.paused;
    let t_before_demo = perf_now(s);
    if (s.rehearsal.as_ref()).is_some_and(|(r, until)| r.done() || t_before_demo > *until) {
        s.rehearsal = None;
        let _ = canvas.set_attribute("data-rehearsed-ms", &format!("{t_before_demo:.0}"));
    }
    s.demo.paused = (s.demo.playing() && s.ui.menu.is_open())
        || matches!(s.save, SaveState::Pending | SaveState::Attaching)
        || s.rehearsal.is_some()
        || s.switching;
    if was_paused && !s.demo.paused {
        s.settling = SETTLE_FRAMES;
        crate::demo::hold_streaming(true);
    }
    let mut f = s.demo.frame(&mut s.renderer, dt, &s.status);
    let t_after_demo = perf_now(s);
    let req = s.ui.end(&mut s.renderer, &mut f, &mut s.demo);
    let t_after_ui = perf_now(s);
    // The lock needs a click to take (see `mousedown`); a menu gives it back.
    if !req.capture_cursor
        && s.locked
        && let Some(d) = win.document()
    {
        d.exit_pointer_lock();
    }
    s.renderer.end_frame(f);
    let t_after_render = perf_now(s);
    // The queue found a match (FATE-60): the page reloads into it.
    if let Some((addr, token)) = &req.connect
        && !s.switching
        && let Some(o) = s.ui.online.as_ref()
        && let Some((activity, scene)) = o.chosen_activity()
        && let fate_net::lobby::Stage::Ready { match_id, .. } = o.flow.stage()
    {
        s.switching = true;
        reload_with(
            win,
            &[
                ("join", addr.clone()),
                ("scene", scene),
                ("tokenhex", crate::hex(token)),
                ("lobby_match", match_id.to_string()),
                ("activity", activity),
            ],
            0,
        );
    }
    // The match closed: back to the title, for its results.
    if let Some((id, activity)) = s.lobby_match.clone()
        && !s.switching
        && s.demo.net.as_ref().is_some_and(|n| n.is_closed())
    {
        s.switching = true;
        reload_with(
            win,
            &[
                ("results", id.to_string()),
                ("activity", activity),
                ("menu", "title".into()),
            ],
            0,
        );
    }
    if let Some(scene) = &req.scene
        && !s.switching
    {
        // FATE-53: the next mission, or a title mission row. The scene
        // saves now; the page reloads into the new scene once IndexedDB
        // has had time to write it.
        if let Err(e) = s.demo.save_now() {
            tracing::warn!("not saved before {scene}: {e}");
        }
        s.demo.compact_meta();
        s.switching = true;
        reload_into(win, scene);
    }
    if let Some(note) = &req.feedback {
        // F8 (FATE-116): the page can't write a folder, so the note, the
        // screenshot and the session's inputs download as three files.
        // The canvas still holds this frame within the same task.
        let place =
            save_feedback(win, canvas, s, note).unwrap_or_else(|e| format!("not saved ({e:?})"));
        s.ui.feedback_saved(&place);
    }
    // FATE-124: the terrain textures' detail, built a band per frame after
    // the first one; `data-terrain-detail-ms` says when it was all in.
    // Keep within the 6.0 ms ceiling so steady frames stay under 8 ms CPU.
    let detail_elapsed = t_after_render - t0;
    let detail_budget = (6.0 - detail_elapsed).clamp(0.0, 1.0);
    let detail_done = s
        .renderer
        .pump_terrain_detail(crate::demo::clock_ms, detail_budget);
    let since_nav = perf_now(s);
    let spent = since_nav - t0;
    let phases = [
        t_after_demo - t_before_demo,
        t_after_ui - t_after_demo,
        t_after_render - t_after_ui,
        since_nav - t_after_render,
        (t_before_demo - t0).max(0.0),
    ];
    for (acc, v) in s.phase_ms.iter_mut().zip(phases) {
        *acc = if s.frames == 0 {
            v
        } else {
            *acc * 0.95 + v * 0.05
        };
    }
    // For load and hitch reports: `data-frame-log` lists the last frames as
    // `interval/cpu/triangles` (ms, ms, both main and shadow passes),
    // refreshed every 60 frames without per-frame String allocations.
    if s.frame_log.len() == FRAME_LOG {
        s.frame_log.pop_front();
    }
    let st = s.renderer.stats();
    let tris = st.triangles + st.shadow_triangles;
    let gpu_ms = st.gpu_total_ms().unwrap_or(0.0);
    s.frame_log
        .push_back(((dt * 1e3) as f32, spent as f32, tris, gpu_ms, st.draw_calls));
    s.frames += 1;
    s.cpu_ms = if s.cpu_ms == 0.0 {
        spent
    } else {
        s.cpu_ms * 0.95 + spent * 0.05
    };
    if s.frames.is_multiple_of(60) {
        use std::fmt::Write as _;
        s.frame_log_buf.clear();
        for (idx, &(interval, cpu, t, gpu, draws)) in s.frame_log.iter().enumerate() {
            if idx > 0 {
                s.frame_log_buf.push(',');
            }
            let _ = write!(
                s.frame_log_buf,
                "{interval:.1}/{cpu:.1}/{t}/{gpu:.2}/{draws}"
            );
        }
        let _ = canvas.set_attribute("data-frame-log", &s.frame_log_buf);
        // FATE-131: frames so far, so a profiler polling the log can stitch
        // a run longer than the log.
        let _ = canvas.set_attribute("data-frames", &s.frames.to_string());
        let _ = canvas.set_attribute("data-instances", &st.instances.to_string());
        if let Some(post_ms) = st.post_ms() {
            let _ = canvas.set_attribute("data-post-gpu-ms", &format!("{post_ms:.3}"));
        }
        if let Some(gpu_ms) = st.gpu_total_ms() {
            let _ = canvas.set_attribute("data-gpu-frame-ms", &format!("{gpu_ms:.3}"));
        }
        if !st.gpu_ms.is_empty() {
            let passes: Vec<String> = st
                .gpu_ms
                .iter()
                .map(|(k, v)| format!("{k}={v:.3}"))
                .collect();
            let _ = canvas.set_attribute("data-gpu-passes", &passes.join(","));
        }
        let _ = canvas.set_attribute(
            "data-cpu-phases",
            &format!(
                "demo={:.2},ui={:.2},render={:.2},detail={:.2},glue={:.2}",
                s.phase_ms[0], s.phase_ms[1], s.phase_ms[2], s.phase_ms[3], s.phase_ms[4]
            ),
        );
    }
    if s.frames == 1 || s.frames.is_multiple_of(15) {
        let _ = canvas.set_attribute("data-cpu-ms", &format!("{:.2}", s.cpu_ms));
        if let Some(g) = st.gpu_total_ms() {
            let _ = canvas.set_attribute("data-gpu-ms", &format!("{g:.2}"));
        }
    }
    // For load-time reports (FATE-119): milliseconds since navigation when
    // the first frame was presented, and when the last vehicle model that a
    // scene asked for arrived.
    if !s.first_frame_logged {
        s.first_frame_logged = true;
        let _ = canvas.set_attribute("data-first-frame-ms", &format!("{since_nav:.0}"));
    }
    // FATE-37: when the VFX prewarm finished, and its longest frame.
    if !s.vfx_warm_logged
        && let Some(t) = s.demo.vfx_warm_done_ms
    {
        s.vfx_warm_logged = true;
        let _ = canvas.set_attribute("data-vfx-warm-ms", &format!("{t:.0}"));
        let _ = canvas.set_attribute(
            "data-vfx-warm-max-ms",
            &format!("{:.2}", s.demo.vfx_warm_max_ms),
        );
    }
    if detail_done && !s.loading && !s.detail_logged {
        s.detail_logged = true;
        let _ = canvas.set_attribute("data-terrain-detail-ms", &format!("{since_nav:.0}"));
    }
    // When each frame ran and what it cost, the first 1,800 frames, for
    // load-time reports.
    log_frame_ms(win, &mut s.frame_ms_arr, since_nav, spent);
    // The first with the scene in it.
    if !s.loading && !s.scene_logged {
        s.scene_logged = true;
        let _ = canvas.set_attribute("data-scene-ms", &format!("{since_nav:.0}"));
    }
    if !s.loading
        && !s.models_logged
        && crate::demo::assets::pending_models() + crate::demo::showcase::preparing() == 0
    {
        s.models_logged = true;
        let _ = canvas.set_attribute("data-models-ms", &format!("{since_nav:.0}"));
    }
    // For tests and screenshots: grams held, when the scene has an inventory.
    if let Some(g) = s.demo.inventory_grams()
        && s.last_inventory_g != Some(g)
    {
        s.last_inventory_g = Some(g);
        let _ = canvas.set_attribute("data-inventory-g", &g.to_string());
    }
}

/// Appends `[ms since navigation, frame cost ms]` to `window.__fateFrameMs`,
/// up to 1,800 frames.
fn log_frame_ms(win: &web_sys::Window, cache: &mut Option<js_sys::Array>, at: f64, ms: f64) {
    let arr = cache.get_or_insert_with(|| {
        let key = JsValue::from_str("__fateFrameMs");
        match js_sys::Reflect::get(win, &key) {
            Ok(v) if v.is_object() => v.unchecked_into::<js_sys::Array>(),
            _ => {
                let a = js_sys::Array::new();
                let _ = js_sys::Reflect::set(win, &key, &a);
                a
            }
        }
    });
    if arr.length() < 1800 {
        let pair = js_sys::Array::of2(&JsValue::from_f64(at), &JsValue::from_f64(ms));
        arr.push(&pair);
    }
}

/// Downloads `bytes` as `name` through a temporary link.
fn download(doc: &web_sys::Document, name: &str, blob: &web_sys::Blob) -> Result<(), JsValue> {
    let url = web_sys::Url::create_object_url_with_blob(blob)?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a")?.dyn_into()?;
    a.set_href(&url);
    a.set_download(name);
    a.click();
    web_sys::Url::revoke_object_url(&url)?;
    Ok(())
}

fn text_blob(text: &str) -> Result<web_sys::Blob, JsValue> {
    let parts = js_sys::Array::of1(&JsValue::from_str(text));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type("text/plain");
    web_sys::Blob::new_with_str_sequence_and_options(&parts, &opts)
}

/// Saves a feedback note as downloads: `fate-feedback-<stamp>.txt` (the note
/// and the build), `.png` (this frame) and `.fateinputs.ron` (play mode).
/// Returns where they went.
fn save_feedback(
    win: &web_sys::Window,
    canvas: &web_sys::HtmlCanvasElement,
    s: &Loop,
    note: &str,
) -> Result<String, JsValue> {
    let doc = win.document().ok_or("no document")?;
    let stamp: String = js_sys::Date::new_0()
        .to_iso_string()
        .as_string()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == 'T')
        .take(15)
        .collect::<String>()
        .replace('T', "-");
    let base = format!("fate-feedback-{stamp}");
    let tick = s.demo.tick();
    let info = format!(
        "{note}\n\n---\n{}\nscene: {}\ntick: {tick} ({:.1} s)\nrenderer: {}, {} preset\nbrowser: {}\n",
        crate::version(),
        s.demo.scenario(),
        f64::from(tick) / f64::from(fate_core::TICK_HZ),
        s.renderer.backend(),
        s.renderer.preset().name(),
        win.navigator().user_agent().unwrap_or_default(),
    );
    download(&doc, &format!("{base}.txt"), &text_blob(&info)?)?;
    if let Some(log) = s.demo.input_log() {
        download(
            &doc,
            &format!("{base}.fateinputs.ron"),
            &text_blob(&log.to_ron())?,
        )?;
    }
    // The frame as a PNG (a data URL, so no async readback).
    let png = canvas.to_data_url_with_type("image/png")?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a")?.dyn_into()?;
    a.set_href(&png);
    a.set_download(&format!("{base}.png"));
    a.click();
    Ok(format!("{base}.* in your downloads"))
}

/// The Standard Gamepad layout's buttons by index
/// (<https://w3c.github.io/gamepad/#remapping>); 6 and 7 are the triggers,
/// read as axes.
const PAD_BUTTONS: [Option<PadButton>; 16] = [
    Some(PadButton::South),
    Some(PadButton::East),
    Some(PadButton::West),
    Some(PadButton::North),
    Some(PadButton::LeftBumper),
    Some(PadButton::RightBumper),
    None,
    None,
    Some(PadButton::View),
    Some(PadButton::Menu),
    Some(PadButton::LeftStick),
    Some(PadButton::RightStick),
    Some(PadButton::DPadUp),
    Some(PadButton::DPadDown),
    Some(PadButton::DPadLeft),
    Some(PadButton::DPadRight),
];

/// Reads the first connected gamepad with the standard mapping; `prev` holds
/// last frame's buttons, to turn polling into presses and releases.
fn poll_gamepad(win: &web_sys::Window, prev: &mut [bool; 16], ui: &mut GameUi) {
    let Ok(pads) = win.navigator().get_gamepads() else {
        return;
    };
    let pad = pads
        .iter()
        .filter_map(|p| p.dyn_into::<web_sys::Gamepad>().ok())
        .find(|p| p.connected() && p.mapping() == web_sys::GamepadMappingType::Standard);
    let Some(pad) = pad else {
        return;
    };
    let buttons = pad.buttons();
    let button = |i: u32| {
        buttons
            .get(i)
            .dyn_into::<web_sys::GamepadButton>()
            .map(|b| (b.pressed(), b.value() as f32))
            .unwrap_or((false, 0.0))
    };
    for (i, b) in PAD_BUTTONS.iter().enumerate() {
        let (down, _) = button(i as u32);
        if let Some(b) = b
            && down != prev[i]
        {
            ui.input.pad_button(*b, down);
        }
        prev[i] = down;
    }
    ui.input.pad_axis(PadAxis::LeftTrigger, button(6).1);
    ui.input.pad_axis(PadAxis::RightTrigger, button(7).1);
    let axes = pad.axes();
    let axis = |i: u32| axes.get(i).as_f64().unwrap_or(0.0) as f32;
    // The Gamepad API's sticks grow down and right, as Fate's do.
    ui.input.pad_axis(PadAxis::LeftX, axis(0));
    ui.input.pad_axis(PadAxis::LeftY, axis(1));
    ui.input.pad_axis(PadAxis::RightX, axis(2));
    ui.input.pad_axis(PadAxis::RightY, axis(3));
}

/// Adds a listener for the page's lifetime.
fn on<E: JsCast + wasm_bindgen::convert::FromWasmAbi + 'static>(
    target: &web_sys::EventTarget,
    name: &str,
    f: impl FnMut(E) + 'static,
) -> Result<(), JsValue> {
    let c = Closure::<dyn FnMut(E)>::new(f);
    target.add_event_listener_with_callback(name, c.as_ref().unchecked_ref())?;
    c.forget();
    Ok(())
}

/// Keyboard on the window; mouse, wheel and pointer lock on the canvas.
fn listen(
    window: &web_sys::Window,
    document: &web_sys::Document,
    canvas: &web_sys::HtmlCanvasElement,
    state: &Rc<RefCell<Loop>>,
) -> Result<(), JsValue> {
    for (name, down) in [("keydown", true), ("keyup", false)] {
        let st = state.clone();
        on(window, name, move |e: web_sys::KeyboardEvent| {
            let key = e.key();
            // Keep Tab, Space and the arrows from moving the page.
            if matches!(
                key.as_str(),
                "Tab" | " " | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight"
            ) {
                e.prevent_default();
            }
            if !(down && e.repeat())
                && let Some(mut s) = try_borrow_loop(&st)
            {
                s.ui.key(&key, down);
                // Printable keys also type into the feedback note.
                if down && key.chars().count() == 1 {
                    s.ui.text(&key);
                }
            }
        })?;
    }
    let st = state.clone();
    on(window, "blur", move |_: web_sys::Event| {
        let Some(mut s) = try_borrow_loop(&st) else {
            return;
        };
        s.ui.input.release_all();
        if s.demo.playing() {
            s.ui.pause();
        }
    })?;
    let st = state.clone();
    let win = window.clone();
    on(canvas, "mousemove", move |e: web_sys::MouseEvent| {
        let Some(mut s) = try_borrow_loop(&st) else {
            return;
        };
        if s.locked {
            s.ui.input
                .mouse_motion(e.movement_x() as f32, e.movement_y() as f32);
        } else {
            let k = win.device_pixel_ratio() as f32;
            s.ui.pointer_moved(e.offset_x() as f32 * k, e.offset_y() as f32 * k);
        }
    })?;
    let st = state.clone();
    let c = canvas.clone();
    on(canvas, "mousedown", move |e: web_sys::MouseEvent| {
        let Some(mut s) = try_borrow_loop(&st) else {
            return;
        };
        s.ui.pointer_button(e.button() as u8, true);
        // A click while playing takes the pointer lock.
        if s.ui.playing() && s.demo.playing() && !s.locked {
            c.request_pointer_lock();
        }
    })?;
    let st = state.clone();
    on(window, "mouseup", move |e: web_sys::MouseEvent| {
        if let Some(mut s) = try_borrow_loop(&st) {
            s.ui.pointer_button(e.button() as u8, false);
        }
    })?;
    on(canvas, "contextmenu", |e: web_sys::MouseEvent| {
        e.prevent_default()
    })?;
    let st = state.clone();
    on(canvas, "wheel", move |e: web_sys::WheelEvent| {
        e.prevent_default();
        let Some(mut s) = try_borrow_loop(&st) else {
            return;
        };
        let dy = e.delta_y();
        if dy != 0.0 {
            s.ui.input
                .wheel(if dy > 0.0 { Wheel::Down } else { Wheel::Up });
            if !s.demo.playing() {
                s.demo.orbit.zoom(if dy > 0.0 { 1.0 / 0.9 } else { 0.9 });
            }
        }
    })?;
    let st = state.clone();
    let c: web_sys::Element = canvas.clone().into();
    let doc = document.clone();
    on(document, "pointerlockchange", move |_: web_sys::Event| {
        let Some(mut s) = try_borrow_loop(&st) else {
            return;
        };
        let locked = doc.pointer_lock_element().is_some_and(|el| el == c);
        // Esc releases the lock before the page sees the key: pause.
        if s.locked && !locked && s.ui.playing() {
            s.ui.pause();
        }
        s.locked = locked;
    })?;
    Ok(())
}

/// Installs the lobby once its connection is open, back on the results of
/// the match this page came from (FATE-60).
fn follow_lobby(s: &mut Loop) {
    if s.ui.online.is_none()
        && let Some(lobby) = LOBBY.with(|c| c.borrow_mut().take())
    {
        let now = crate::demo::clock_ms();
        let mut o = crate::demo::online::Online::new(Box::new(lobby), now as u128);
        if let Some((id, activity)) = &s.results {
            o.resume(activity, *id, now);
        }
        s.ui.online = Some(o);
    }
}

/// Reloads the page with `set` in place of the match keys
/// ([`MATCH_KEYS`]), the other URL options kept, after `delay_ms`.
fn reload_with(win: &web_sys::Window, set: &[(&str, String)], delay_ms: i32) {
    let search = win.location().search().unwrap_or_default();
    let mut pairs: Vec<String> = search
        .trim_start_matches('?')
        .split('&')
        .filter(|kv| !kv.is_empty())
        .filter(|kv| {
            !kv.split('=')
                .next()
                .is_some_and(|k| MATCH_KEYS.contains(&k))
        })
        .map(str::to_string)
        .collect();
    pairs.extend(set.iter().map(|(k, v)| format!("{k}={v}")));
    let url = format!("?{}", pairs.join("&"));
    let w = win.clone();
    let go = Closure::once_into_js(move || {
        let _ = w.location().set_search(&url);
    });
    if win
        .set_timeout_with_callback_and_timeout_and_arguments_0(go.unchecked_ref(), delay_ms)
        .is_err()
    {
        tracing::warn!("reload not scheduled");
    }
}

/// How long a scene switch waits for IndexedDB to write the save before the
/// page reloads, ms (FATE-53).
const SWITCH_WAIT_MS: i32 = 1500;

/// Reloads the page into `scene` after [`SWITCH_WAIT_MS`], keeping the other
/// URL options and skipping the title (`menu=none`).
fn reload_into(win: &web_sys::Window, scene: &str) {
    let search = win.location().search().unwrap_or_default();
    let mut pairs: Vec<String> = search
        .trim_start_matches('?')
        .split('&')
        .filter(|kv| !kv.is_empty())
        .filter(|kv| !matches!(kv.split('=').next(), Some("scene" | "menu")))
        .map(str::to_string)
        .collect();
    pairs.push(format!("scene={scene}"));
    pairs.push("menu=none".into());
    let url = format!("?{}", pairs.join("&"));
    let w = win.clone();
    let go = Closure::once_into_js(move || {
        let _ = w.location().set_search(&url);
    });
    if win
        .set_timeout_with_callback_and_timeout_and_arguments_0(go.unchecked_ref(), SWITCH_WAIT_MS)
        .is_err()
    {
        tracing::warn!("scene switch not scheduled");
    }
}
