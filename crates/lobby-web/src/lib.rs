//! `fate-lobby-web`: the browser client's lobby on SpacetimeDB (FATE-60), as
//! a wasm module of its own.
//!
//! The SpacetimeDB SDK is about a third of a megabyte of gzip that a solo
//! player never runs, so the client (`fate-client-web`) does not link it.
//! The page loads this module when it has a meta store to play online with
//! (`window.fateLobby` in `web/index.html`), and the client's `web_lobby`
//! talks to it. The two modules share no memory: calls, replies and changes
//! cross as [`fate_meta::wire`] bytes, the format they already have on the
//! network.
//!
//! When the store goes away, the module connects again by itself, as the
//! desktop's lobby does: with the token the store gave last (kept in
//! localStorage), after 250 ms, then twice as long each time up to 10 s,
//! one attempt at a time. The page's status reads "reconnecting" meanwhile,
//! and once back the lobby says its ticket, garage and items changed, so
//! the client reads them again.
//!
//! Empty on other targets: the native client links the lobby itself.

/// This crate's package name.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Internal crates this one depends on (docs/architecture/overview.md), on
/// wasm32 only.
pub const INTERNAL_DEPS: &[&str] = &["fate-meta", "fate-meta-spacetime"];

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;
    use std::future::Future;
    use std::time::Duration;

    use fate_meta::lobby::{Changes, LobbyBackend, answer};
    use fate_meta::{MetaError, wire};
    use fate_meta_spacetime::lobby::{RETRY_FIRST, SpacetimeLobby, next_delay};
    use wasm_bindgen::prelude::*;

    /// localStorage key of the store's sign-in token (FATE-99).
    const TOKEN_KEY: &str = "fate.meta.token";

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(catch, js_namespace = localStorage, js_name = getItem)]
        fn get_item(key: &str) -> Result<Option<String>, JsValue>;
        #[wasm_bindgen(catch, js_namespace = localStorage, js_name = setItem)]
        fn set_item(key: &str, value: &str) -> Result<(), JsValue>;
        /// The page's clock, ms.
        #[wasm_bindgen(js_namespace = Date)]
        fn now() -> f64;
        #[wasm_bindgen(js_namespace = console, js_name = info)]
        fn console_info(s: &str);
    }

    /// Where the lobby connected, to connect there again, and when.
    struct Retry {
        url: String,
        db: String,
        name: String,
        /// The wait before the next attempt.
        delay: Duration,
        /// When the next attempt may start (page clock, ms), once the
        /// connection is lost.
        next_at: Option<f64>,
        /// When the attempt on its way started (page clock, ms).
        busy: Option<f64>,
        /// Connected again: the next update says everything changed.
        back: bool,
    }

    /// How long one attempt to connect again may take before another may
    /// start, ms.
    const ATTEMPT_MS: f64 = 15_000.0;

    thread_local! {
        /// The page's one lobby, once its connection is open.
        static LOBBY: RefCell<Option<SpacetimeLobby>> = const { RefCell::new(None) };
        static RETRY: RefCell<Option<Retry>> = const { RefCell::new(None) };
    }

    fn open(
        url: &str,
        db: &str,
        name: &str,
    ) -> impl Future<Output = Result<SpacetimeLobby, MetaError>> {
        // A page without storage plays as a new player each time.
        let token = get_item(TOKEN_KEY).ok().flatten();
        let keep = |t: &str| {
            let _ = set_item(TOKEN_KEY, t);
        };
        SpacetimeLobby::connect(url, db, token, name, keep)
    }

    /// Starts an attempt to connect again if the connection is lost and
    /// the wait is over. Its result replaces the lobby, or sets the next wait.
    fn reconnect() {
        let Some(why) = LOBBY.with(|l| l.borrow().as_ref().and_then(SpacetimeLobby::lost)) else {
            return;
        };
        let start = RETRY.with(|r| {
            let mut r = r.borrow_mut();
            let r = r.as_mut()?;
            let t = now();
            // A socket that never opens nor fails must not stop the
            // retries: past ATTEMPT_MS another attempt may start.
            if r.busy.is_some_and(|at| t - at < ATTEMPT_MS) {
                return None;
            }
            let at = *r.next_at.get_or_insert(t + r.delay.as_secs_f64() * 1e3);
            if t < at {
                return None;
            }
            r.busy = Some(t);
            Some((r.url.clone(), r.db.clone(), r.name.clone()))
        });
        LOBBY.with(|l| {
            if let Some(lobby) = l.borrow().as_ref() {
                lobby.mark_reconnecting(None);
            }
        });
        let Some((url, db, name)) = start else {
            return;
        };
        console_info(&format!("lobby lost ({why}): connecting again"));
        wasm_bindgen_futures::spawn_local(async move {
            let result = open(&url, &db, &name).await;
            RETRY.with(|r| {
                let mut r = r.borrow_mut();
                let Some(r) = r.as_mut() else { return };
                r.busy = None;
                match &result {
                    Ok(_) => {
                        r.delay = RETRY_FIRST;
                        r.next_at = None;
                        r.back = true;
                    }
                    Err(_) => {
                        r.next_at = Some(now() + r.delay.as_secs_f64() * 1e3);
                        r.delay = next_delay(r.delay);
                    }
                }
            });
            match result {
                Ok(lobby) => LOBBY.with(|l| *l.borrow_mut() = Some(lobby)),
                Err(e) => LOBBY.with(|l| {
                    if let Some(lobby) = l.borrow().as_ref() {
                        lobby.mark_reconnecting(Some(e.to_string()));
                    }
                }),
            }
        });
    }

    /// Connects to `db` on `url` with the token kept from last time (as a
    /// new anonymous player without one), and signs in as `name`.
    #[wasm_bindgen]
    pub async fn connect(url: String, db: String, name: String) -> Result<(), JsValue> {
        console_error_panic_hook::set_once();
        let lobby = open(&url, &db, &name)
            .await
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        LOBBY.with(|l| *l.borrow_mut() = Some(lobby));
        RETRY.with(|r| {
            *r.borrow_mut() = Some(Retry {
                url,
                db,
                name,
                delay: RETRY_FIRST,
                next_at: None,
                busy: None,
                back: false,
            });
        });
        Ok(())
    }

    /// Runs one encoded `wire::Call`; the answer is the encoded
    /// `Result<Reply, MetaError>`.
    #[wasm_bindgen]
    pub fn call(bytes: &[u8]) -> Vec<u8> {
        let answer = wire::decode(bytes).and_then(|call| {
            LOBBY.with(|l| match l.borrow_mut().as_mut() {
                Some(lobby) => answer(lobby, call),
                None => Err(MetaError::Backend("not connected".into())),
            })
        });
        wire::encode(&answer)
    }

    /// The connection status to show, if online play is not ready.
    #[wasm_bindgen]
    pub fn status() -> Option<String> {
        LOBBY.with(|l| {
            l.borrow()
                .as_ref()
                .and_then(LobbyBackend::connection_status)
        })
    }

    /// Handles the messages that arrived, and connects again if the store
    /// went away; the page calls it every frame. The encoded [`Changes`], or
    /// nothing in the many frames without any.
    #[wasm_bindgen]
    pub fn update() -> Option<Vec<u8>> {
        let mut changes = LOBBY.with(|l| l.borrow_mut().as_mut().and_then(LobbyBackend::update))?;
        reconnect();
        if RETRY.with(|r| {
            r.borrow_mut()
                .as_mut()
                .is_some_and(|r| std::mem::take(&mut r.back))
        }) {
            changes.ticket = true;
            changes.garage = true;
            changes.items = true;
        }
        (changes != Changes::default()).then(|| wire::encode(&changes))
    }
}
