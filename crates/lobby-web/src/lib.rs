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
//! Empty on other targets: the native client links the lobby itself.

/// This crate's package name.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Internal crates this one depends on (docs/architecture/overview.md), on
/// wasm32 only.
pub const INTERNAL_DEPS: &[&str] = &["fate-meta", "fate-meta-spacetime"];

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;

    use fate_meta::lobby::{Changes, LobbyBackend, answer};
    use fate_meta::{MetaError, wire};
    use fate_meta_spacetime::lobby::SpacetimeLobby;
    use wasm_bindgen::prelude::*;

    /// localStorage key of the store's sign-in token (FATE-99).
    const TOKEN_KEY: &str = "fate.meta.token";

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(catch, js_namespace = localStorage, js_name = getItem)]
        fn get_item(key: &str) -> Result<Option<String>, JsValue>;
        #[wasm_bindgen(catch, js_namespace = localStorage, js_name = setItem)]
        fn set_item(key: &str, value: &str) -> Result<(), JsValue>;
    }

    thread_local! {
        /// The page's one lobby, once its connection is open.
        static LOBBY: RefCell<Option<SpacetimeLobby>> = const { RefCell::new(None) };
    }

    /// Connects to `db` on `url` with the token kept from last time (as a
    /// new anonymous player without one), and signs in as `name`.
    #[wasm_bindgen]
    pub async fn connect(url: String, db: String, name: String) -> Result<(), JsValue> {
        console_error_panic_hook::set_once();
        // A page without storage plays as a new player each time.
        let token = get_item(TOKEN_KEY).ok().flatten();
        let keep = |t: &str| {
            let _ = set_item(TOKEN_KEY, t);
        };
        let lobby = SpacetimeLobby::connect(&url, &db, token, &name, keep)
            .await
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        LOBBY.with(|l| *l.borrow_mut() = Some(lobby));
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

    /// Handles the messages that arrived; the page calls it every frame. The
    /// encoded [`Changes`], or nothing in the many frames without any.
    #[wasm_bindgen]
    pub fn update() -> Option<Vec<u8>> {
        let changes = LOBBY.with(|l| l.borrow_mut().as_mut().and_then(LobbyBackend::update))?;
        (changes != Changes::default()).then(|| wire::encode(&changes))
    }
}
