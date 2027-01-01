//! The clock and the web's per-frame streaming budgets.

/// Milliseconds on a monotonic clock, for the start-up timeline (FATE-124):
/// `performance.now()` in a browser, time since first use natively.
pub fn clock_ms() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        thread_local! {
            static PERF: Option<web_sys::Performance> =
                web_sys::window().and_then(|w| w.performance());
        }
        PERF.with(|p| p.as_ref().map_or(0.0, web_sys::Performance::now))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        T0.get_or_init(std::time::Instant::now)
            .elapsed()
            .as_secs_f64()
            * 1e3
    }
}

/// Web per-frame budgets after the first frame, ms (FATE-124): terrain
/// chunks loaded beyond the synchronous ring, chunks meshed, and terrain
/// texture detail built. Slow devices then stream the world in over more
/// frames instead of dropping them.
#[cfg(target_arch = "wasm32")]
pub const WEB_LOAD_BUDGET_MS: f32 = 1.0;
/// See [`WEB_LOAD_BUDGET_MS`].
#[cfg(target_arch = "wasm32")]
pub const WEB_MESH_BUDGET_MS: f64 = 1.0;
/// See [`WEB_LOAD_BUDGET_MS`].
#[cfg(target_arch = "wasm32")]
pub const WEB_TEXTURE_BUDGET_MS: f64 = 1.0;

/// Wall-clock deadline from frame start for all web streaming work (far
/// chunk loads, glb preparation/upload, chunk meshing, terrain texture
/// detail), ms (FATE-131): leaves headroom for render encode/submit and
/// browser compositing so steady frames stay under 8 ms CPU on the main
/// thread.
#[cfg(target_arch = "wasm32")]
pub const WEB_FRAME_STREAM_DEADLINE_MS: f64 = 3.5;

#[cfg(target_arch = "wasm32")]
thread_local! {
    static FRAME_DEADLINE_MS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    static STREAM_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STREAM_STARVED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Records the start of a frame for the shared web streaming deadline.
#[cfg(target_arch = "wasm32")]
pub fn begin_frame_budget(t0: f64) {
    FRAME_DEADLINE_MS.with(|c| c.set(t0 + WEB_FRAME_STREAM_DEADLINE_MS));
}

/// Stops (or lets go on) all streaming, for frames that have one longer step
/// to do: attaching the save (FATE-65).
#[cfg(target_arch = "wasm32")]
pub fn hold_streaming(hold: bool) {
    STREAM_HELD.with(|h| h.set(hold));
}

/// Remaining streaming budget in this frame, capped at `cap_ms` (ms).
/// Returns `0.0` once the frame's wall-clock deadline has passed, except
/// after 15 consecutive starved frames where a 0.5 ms slice is allowed so
/// slow devices still make forward progress.
#[cfg(target_arch = "wasm32")]
pub fn stream_budget(cap_ms: f64) -> f64 {
    if STREAM_HELD.with(|h| h.get()) {
        return 0.0;
    }
    let left = FRAME_DEADLINE_MS.with(|c| c.get()) - clock_ms();
    if left > 0.0 {
        STREAM_STARVED.with(|s| s.set(0));
        left.min(cap_ms)
    } else {
        STREAM_STARVED.with(|s| {
            let n = s.get() + 1;
            if n >= 15 {
                s.set(0);
                0.5_f64.min(cap_ms)
            } else {
                s.set(n);
                0.0
            }
        })
    }
}

/// When a frame's work outside its callback stops, from the frame's start,
/// ms (FATE-65): building a scene behind the menu, unpacking assets. A menu
/// frame costs a few ms, so most of this is work.
#[cfg(target_arch = "wasm32")]
pub const WEB_FRAME_TASK_DEADLINE_MS: f64 = 11.5;

/// When this frame started; 0 before the first.
#[cfg(target_arch = "wasm32")]
pub fn frame_start() -> f64 {
    let deadline = FRAME_DEADLINE_MS.with(|c| c.get());
    (deadline - WEB_FRAME_STREAM_DEADLINE_MS).max(0.0)
}

/// Resolves in the next animation frame, after its callbacks.
#[cfg(target_arch = "wasm32")]
pub async fn next_frame() {
    let drawn = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.request_animation_frame(&resolve);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(drawn).await;
}

/// The rest of this frame for work outside its callback. Before the first
/// frame there is nothing to hold up: all of it.
#[cfg(target_arch = "wasm32")]
pub fn task_slice() -> fate_core::Slice {
    match frame_start() {
        0.0 => fate_core::Slice::WHOLE,
        t => fate_core::Slice::until(clock_ms, t + WEB_FRAME_TASK_DEADLINE_MS),
    }
}
