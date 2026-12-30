//! A rehearsal of the scene's first ticks in a worker (FATE-65).
//!
//! Browsers compile a wasm function when it is first called, on the thread
//! that calls it. The first tick calls about 600 for the first time, the
//! whole physics step among them: 36 of the 47 ms it held up a frame for. A
//! worker given the page's compiled module shares its code, so while the
//! title menu shows, a worker builds the same scene and runs it for a few
//! seconds of game time; by the time the player starts, the code is there.
//!
//! The worker has its own memory and its world is thrown away: nothing it
//! does reaches the game. A browser that shares no code, or runs no worker,
//! starts as it would without.

use std::cell::Cell;
use std::rc::Rc;

use fate_core::App;
use fate_game::scenarios;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

const WORKER: &str = include_str!("../web/rehearse.js");

/// Ticks rehearsed: past the first contacts, wheel loads and AI decisions.
const TICKS: u32 = 180;

/// Fewest processor threads to rehearse on: the page, the browser's GPU
/// process and the worker each want one.
const MIN_THREADS: f64 = 4.0;

/// A rehearsal under way.
pub struct Rehearsal {
    done: Rc<Cell<bool>>,
}

impl Rehearsal {
    /// Starts one of `scene`, which uses the sim models `models`; `None`
    /// where it would not help.
    pub fn start(
        window: &web_sys::Window,
        scene: &str,
        seed: u64,
        models: &[String],
    ) -> Option<Self> {
        // A threaded module's copy would have no job pool, and its workers
        // want the processor threads.
        if cfg!(target_feature = "atomics")
            || window.navigator().hardware_concurrency() < MIN_THREADS
        {
            return None;
        }
        Self::try_start(scene, seed, models)
            .map_err(|e| tracing::info!("no rehearsal: {e:?}"))
            .ok()
    }

    fn try_start(scene: &str, seed: u64, models: &[String]) -> Result<Self, JsValue> {
        // The page names its JS (a hashed file on the hosted build).
        let glue = js_sys::Reflect::get(&js_sys::global(), &"fateGlue".into())?;
        if !glue.is_string() {
            return Err("the page does not name its JS".into());
        }
        let with = js_sys::Array::new();
        for path in models {
            if let Some(bytes) = fate_game::content::model_bytes(path) {
                let bytes = js_sys::Uint8Array::from(bytes);
                with.push(&js_sys::Array::of2(&path.into(), &bytes));
            }
        }
        let msg = js_sys::Object::new();
        for (k, v) in [
            ("glue", glue),
            ("module", wasm_bindgen::module()),
            ("models", with.into()),
            ("scene", scene.into()),
            ("seed", (seed as f64).into()),
        ] {
            js_sys::Reflect::set(&msg, &k.into(), &v)?;
        }
        let js = web_sys::BlobPropertyBag::new();
        js.set_type("text/javascript");
        let source = js_sys::Array::of1(&WORKER.into());
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&source, &js)?;
        let url = web_sys::Url::create_object_url_with_blob(&blob)?;
        let worker = web_sys::Worker::new(&url);
        web_sys::Url::revoke_object_url(&url)?;
        let worker = worker?;

        // Done, or failed: either way nothing is left to wait for.
        let done = Rc::new(Cell::new(false));
        let (d, w) = (done.clone(), worker.clone());
        let over = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
            d.set(true);
            w.terminate();
        });
        worker.set_onmessage(Some(over.as_ref().unchecked_ref()));
        worker.set_onerror(Some(over.as_ref().unchecked_ref()));
        over.forget();
        worker.post_message(&msg)?;
        Ok(Self { done })
    }

    /// It has finished.
    pub fn done(&self) -> bool {
        self.done.get()
    }
}

/// The worker's: hands over the sim model `bytes` at `path`.
#[wasm_bindgen]
pub fn rehearse_model(path: &str, bytes: Vec<u8>) {
    fate_game::content::provide_model(path, bytes);
}

/// The worker's: builds scene `id` and runs its first ticks.
#[wasm_bindgen]
pub fn rehearse(id: &str, seed: f64) {
    let Some(scenario) = scenarios::make(id) else {
        return;
    };
    let mut app = App::new();
    scenarios::run_scripted(&mut app, scenario, seed as u64);
    // Only what physics reads: the far terrain is the page's to load.
    if let Some(mut t) = app.world.get_resource_mut::<fate_game::terrain::Terrain>() {
        t.residency.config.far_budget = Some((|| 0.0, 0.0));
    }
    app.step_ticks(TICKS);
}
