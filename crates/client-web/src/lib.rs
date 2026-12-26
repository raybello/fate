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
//! - `?time=noon|dusk` picks the lighting from `data/lighting.ron`;
//! - `?flash=1` runs the post-slot flash in `render.showcase`.
//!
//! It builds as a `cdylib` for the browser and as an `rlib` so native tests
//! can link it. `scripts/web-build.sh` produces `dist/web`.

#[cfg(feature = "render")]
pub mod demo;

#[cfg(target_arch = "wasm32")]
mod bench;
#[cfg(all(target_arch = "wasm32", feature = "render"))]
mod idb;

#[cfg(all(target_arch = "wasm32", feature = "threads"))]
pub use wasm_bindgen_rayon::init_thread_pool;

/// The client's version string, for the loading screen and bug reports.
pub fn version() -> String {
    format!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
}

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
    /// Post-slot flash in the showcase (`flash=1`).
    pub flash: bool,
}

impl UrlOptions {
    /// Parses `?a=b&c=d` pairs; unknown keys are ignored.
    pub fn parse(query: &str) -> Self {
        let mut o = Self {
            force_webgl2: false,
            scene: "smoke.pickup1".into(),
            seed: 1,
            preset: "medium".into(),
            time: "noon".into(),
            flash: false,
        };
        for pair in query.trim_start_matches('?').split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            match k {
                "backend" => o.force_webgl2 = v.eq_ignore_ascii_case("webgl2"),
                "scene" if !v.is_empty() => o.scene = v.to_string(),
                "seed" => o.seed = v.parse().unwrap_or(1),
                "preset" if !v.is_empty() => o.preset = v.to_ascii_lowercase(),
                "time" if !v.is_empty() => o.time = v.to_ascii_lowercase(),
                "flash" => o.flash = v != "0",
                _ => {}
            }
        }
        o
    }
}

/// Browser entry points.
#[cfg(all(target_arch = "wasm32", feature = "render"))]
mod web {
    use std::cell::RefCell;
    use std::rc::Rc;

    use fate_render::{
        BackendPreference, Lighting, PresetId, RenderConfig, Renderer, SurfaceTarget,
    };
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::*;

    use super::UrlOptions;
    use crate::demo::Demo;

    fn err(e: impl std::fmt::Display) -> JsValue {
        JsValue::from_str(&e.to_string())
    }

    fn drawable(canvas: &web_sys::HtmlCanvasElement, dpr: f64) -> (u32, u32) {
        let w = (f64::from(canvas.client_width()) * dpr).round().max(1.0) as u32;
        let h = (f64::from(canvas.client_height()) * dpr).round().max(1.0) as u32;
        (w, h)
    }

    /// Starts the client on the canvas with id `canvas_id`. Resolves once the
    /// renderer is up and the frame loop is running; the canvas then carries
    /// `data-backend` (`WebGPU` or `WebGL2`) for tests and screenshots.
    #[wasm_bindgen]
    pub async fn start(canvas_id: String) -> Result<(), JsValue> {
        console_error_panic_hook::set_once();
        let _ = tracing_wasm::try_set_as_global_default();
        let window = web_sys::window().ok_or("no window")?;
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
        if let Some(l) = Lighting::preset(&opts.time) {
            renderer.lighting = l;
        }
        let mut demo = Demo::new(&mut renderer, &opts.scene, opts.seed).map_err(err)?;
        if let Some(s) = demo.showcase.as_mut() {
            s.flash_on = opts.flash;
        }
        // Scenes with an inventory (test.scavenge) load and save it in
        // IndexedDB (FATE-34); `data-save` says whether a save was found.
        if demo.inventory_grams().is_some() {
            let found = match crate::idb::IdbStore::open().await {
                Ok(store) => demo.attach_save(Box::new(store)).map_err(err)?,
                Err(e) => {
                    web_sys::console::warn_1(&e);
                    false
                }
            };
            canvas.set_attribute("data-save", if found { "loaded" } else { "new" })?;
        }
        canvas.set_attribute("data-backend", renderer.backend().name())?;
        let status = format!("WEB  ISOLATED {}", if isolated { "YES" } else { "NO" });

        struct Loop {
            renderer: Renderer,
            demo: Demo,
            last: Option<f64>,
        }
        let state = Rc::new(RefCell::new(Loop {
            renderer,
            demo,
            last: None,
        }));
        /// The rAF callback, shared so it can schedule itself again.
        type FrameCallback = Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>>;
        let cb: FrameCallback = Rc::new(RefCell::new(None));
        let next = cb.clone();
        let win = window.clone();
        *cb.borrow_mut() = Some(Closure::new(move |now_ms: f64| {
            {
                let mut s = state.borrow_mut();
                let s = &mut *s;
                let dt = s.last.map_or(fate_core::DT_F64, |t| (now_ms - t) / 1e3);
                s.last = Some(now_ms);
                let (w, h) = drawable(&canvas, win.device_pixel_ratio());
                if (w, h) != s.renderer.size() {
                    canvas.set_width(w);
                    canvas.set_height(h);
                    s.renderer.resize(w, h);
                }
                let frame = s.demo.frame(&mut s.renderer, dt, &status);
                s.renderer.end_frame(frame);
                // For tests and screenshots: grams held, when the scene has an inventory.
                if let Some(g) = s.demo.inventory_grams() {
                    let _ = canvas.set_attribute("data-inventory-g", &g.to_string());
                }
            }
            if let Some(f) = next.borrow().as_ref() {
                let _ = win.request_animation_frame(f.as_ref().unchecked_ref());
            }
        }));
        if let Some(f) = cb.borrow().as_ref() {
            window.request_animation_frame(f.as_ref().unchecked_ref())?;
        }
        Ok(())
    }
}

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
        let o = UrlOptions::parse("?backend=webgl2&scene=smoke.drop&seed=9&x");
        assert!(o.force_webgl2);
        assert_eq!((o.scene.as_str(), o.seed), ("smoke.drop", 9));
        let p = UrlOptions::parse("?preset=LOW&time=dusk&flash=1");
        assert_eq!(
            (p.preset.as_str(), p.time.as_str(), p.flash),
            ("low", "dusk", true)
        );
    }
}
