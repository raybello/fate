//! Online play's lobby in the browser (FATE-60): the SpacetimeDB client is a
//! wasm module of its own (`fate-lobby-web`), which the page loads only when
//! it has a meta store. [`ModuleLobby`] is the client's end of it.
//!
//! Calls cross to it as `fate_meta::wire` bytes and are answered at once,
//! from what the store has pushed.

use fate_meta::MetaError;
use fate_meta::lobby::{CallLobby, Changes};
use fate_meta::wire::{self, Call, Reply};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// The page's loader (`web/index.html`): the started lobby module.
    #[wasm_bindgen(catch, js_name = fateLobby)]
    async fn load() -> Result<JsValue, JsValue>;

    /// The lobby module's exports (`crates/lobby-web`).
    type Module;
    #[wasm_bindgen(method, catch)]
    async fn connect(this: &Module, url: &str, db: &str, name: &str) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch)]
    fn call(this: &Module, call: &[u8]) -> Result<Vec<u8>, JsValue>;
    #[wasm_bindgen(method, catch)]
    fn status(this: &Module) -> Result<Option<String>, JsValue>;
    #[wasm_bindgen(method, catch)]
    fn update(this: &Module) -> Result<Option<Vec<u8>>, JsValue>;
}

/// The lobby module, connected.
pub struct ModuleLobby {
    module: Module,
    /// Why the module stopped, if it has (a wasm trap): it stays unusable.
    broken: Option<String>,
}

impl ModuleLobby {
    /// Loads the module and connects to `db` on `url`, signed in as `name`
    /// (the name a new account gets).
    pub async fn connect(url: &str, db: &str, name: &str) -> Result<Self, JsValue> {
        let module: Module = load().await?.unchecked_into();
        module.connect(url, db, name).await?;
        Ok(Self {
            module,
            broken: None,
        })
    }

    fn stopped(&mut self, e: &JsValue) -> MetaError {
        let why = format!("online play stopped: {e:?}");
        tracing::error!("{why}");
        self.broken = Some(why.clone());
        MetaError::Backend(why)
    }

    fn usable(&self) -> Result<(), MetaError> {
        self.broken
            .clone()
            .map_or(Ok(()), |why| Err(MetaError::Backend(why)))
    }
}

impl CallLobby for ModuleLobby {
    fn call(&mut self, call: Call) -> Result<Reply, MetaError> {
        self.usable()?;
        match self.module.call(&wire::encode(&call)) {
            Ok(answer) => wire::decode::<Result<Reply, MetaError>>(&answer)?,
            Err(e) => Err(self.stopped(&e)),
        }
    }

    fn status(&self) -> Option<String> {
        self.broken
            .clone()
            .or_else(|| self.module.status().ok().flatten())
    }

    fn changes(&mut self) -> Option<Changes> {
        let news = self.usable().and_then(|()| match self.module.update() {
            Ok(None) => Ok(Changes::default()),
            Ok(Some(b)) => wire::decode(&b),
            Err(e) => Err(self.stopped(&e)),
        });
        Some(news.unwrap_or_else(|e| Changes {
            refused: Some(e),
            ..Changes::default()
        }))
    }
}
