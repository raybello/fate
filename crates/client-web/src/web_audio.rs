//! Web audio output (FATE-39): the shared [`Mixer`] played through Web
//! Audio. Browsers only allow sound after a user gesture, so the page's
//! `AudioContext` (`web/index.html` makes it, suspended) starts on the first
//! key or pointer press; until then the mixer runs but nothing is heard.
//!
//! A `ScriptProcessorNode` pulls 1024-frame buffers on the main thread. It
//! is deprecated in favour of `AudioWorklet`, which would need the mixer in
//! a worklet scope; the callback costs well under a millisecond, so the
//! simple node is enough for Phase 1.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use fate_audio::Mixer;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// The sample rate the mixer is built for and the context is asked to use.
pub const SAMPLE_RATE: f32 = 48_000.0;
const BUFFER: u32 = 1024;

/// Sound for the page: the mixer now, the context after the first gesture.
pub struct WebAudio {
    /// The mixer the demo feeds.
    pub mixer: Arc<Mutex<Mixer>>,
    started: Rc<RefCell<Option<(web_sys::AudioContext, web_sys::ScriptProcessorNode)>>>,
}

impl WebAudio {
    /// A mixer, and listeners that start the output on the first gesture.
    pub fn new(window: &web_sys::Window) -> Result<Self, JsValue> {
        let mixer = Arc::new(Mutex::new(Mixer::new(SAMPLE_RATE)));
        let started = Rc::new(RefCell::new(None));
        for name in ["keydown", "pointerdown", "touchstart"] {
            let m = mixer.clone();
            let s = started.clone();
            let c = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
                if s.borrow().is_some() {
                    return;
                }
                match start(&m) {
                    Ok(pair) => *s.borrow_mut() = Some(pair),
                    Err(e) => web_sys::console::warn_1(&e),
                }
            });
            window.add_event_listener_with_callback(name, c.as_ref().unchecked_ref())?;
            c.forget();
        }
        Ok(Self { mixer, started })
    }

    /// Whether sound has started (after the first gesture).
    pub fn running(&self) -> bool {
        self.started.borrow().is_some()
    }
}

fn start(
    mixer: &Arc<Mutex<Mixer>>,
) -> Result<(web_sys::AudioContext, web_sys::ScriptProcessorNode), JsValue> {
    let opts = web_sys::AudioContextOptions::new();
    opts.set_sample_rate(SAMPLE_RATE);
    // The page made one while the wasm downloaded (FATE-65): making it opens
    // the sound device, which held up the frame of the first key for 0.15 s.
    let ready = js_sys::Reflect::get(&js_sys::global(), &"fateAudio".into())
        .ok()
        .and_then(|c| c.dyn_into::<web_sys::AudioContext>().ok())
        .filter(|c| c.sample_rate() == SAMPLE_RATE);
    let ctx = match ready {
        Some(ctx) => ctx,
        None => web_sys::AudioContext::new_with_context_options(&opts)?,
    };
    let node = ctx.create_script_processor_with_buffer_size_and_number_of_input_channels_and_number_of_output_channels(
        BUFFER, 0, 2,
    )?;
    let m = mixer.clone();
    let mut stereo = vec![0.0f32; 2 * BUFFER as usize];
    let mut left = vec![0.0f32; BUFFER as usize];
    let mut right = vec![0.0f32; BUFFER as usize];
    let cb = Closure::<dyn FnMut(web_sys::AudioProcessingEvent)>::new(
        move |e: web_sys::AudioProcessingEvent| {
            let Ok(out) = e.output_buffer() else { return };
            let n = out.length() as usize;
            stereo.resize(2 * n, 0.0);
            left.resize(n, 0.0);
            right.resize(n, 0.0);
            match m.try_lock() {
                Ok(mut m) => m.render(&mut stereo),
                Err(_) => stereo.fill(0.0),
            }
            for i in 0..n {
                left[i] = stereo[2 * i];
                right[i] = stereo[2 * i + 1];
            }
            let _ = out.copy_to_channel(&left, 0);
            let _ = out.copy_to_channel(&right, 1);
        },
    );
    node.set_onaudioprocess(Some(cb.as_ref().unchecked_ref()));
    cb.forget();
    node.connect_with_audio_node(&ctx.destination())?;
    let _ = ctx.resume()?;
    Ok((ctx, node))
}
