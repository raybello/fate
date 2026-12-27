//! The web client's save store (FATE-34): IndexedDB database `fate`,
//! object store `saves`, one record per slot holding the save's RON text.
//!
//! IndexedDB is asynchronous and [`SaveStore`] is not, so the store keeps a
//! [`MemoryStore`] cache: [`IdbStore::open`] reads the scene's slot into it
//! before the scene starts, loads come from the cache, and every store updates the
//! cache and queues an IndexedDB `put` that completes in the background.

use fate_game::save::{MemoryStore, SaveError, SaveStore};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

const DB: &str = "fate";
const STORE: &str = "saves";

fn js_err(e: JsValue) -> SaveError {
    SaveError::Store(format!("{e:?}"))
}

/// Resolves when `req` succeeds, with its result.
async fn wait(req: &web_sys::IdbRequest) -> Result<JsValue, JsValue> {
    let promise = js_sys::Promise::new(&mut |resolve, reject| {
        let ok = Closure::once_into_js(move |ev: web_sys::Event| {
            let r = ev
                .target()
                .and_then(|t| t.dyn_into::<web_sys::IdbRequest>().ok())
                .and_then(|r| r.result().ok())
                .unwrap_or(JsValue::UNDEFINED);
            let _ = resolve.call1(&JsValue::NULL, &r);
        });
        let fail = Closure::once_into_js(move |ev: web_sys::Event| {
            let _ = reject.call1(&JsValue::NULL, &ev);
        });
        req.set_onsuccess(Some(ok.unchecked_ref()));
        req.set_onerror(Some(fail.unchecked_ref()));
    });
    JsFuture::from(promise).await
}

/// IndexedDB-backed saves with an in-memory cache.
pub struct IdbStore {
    db: web_sys::IdbDatabase,
    cache: MemoryStore,
}

impl IdbStore {
    /// Opens (creating on first use) the database and reads `slot`.
    pub async fn open(slot: &str) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("no window")?;
        let factory = window.indexed_db()?.ok_or("IndexedDB is not available")?;
        let open = factory.open_with_u32(DB, 1)?;
        let upgrade = Closure::<dyn FnMut(web_sys::IdbVersionChangeEvent)>::new(
            move |ev: web_sys::IdbVersionChangeEvent| {
                let db = ev
                    .target()
                    .and_then(|t| t.dyn_into::<web_sys::IdbOpenDbRequest>().ok())
                    .and_then(|r| r.result().ok())
                    .and_then(|r| r.dyn_into::<web_sys::IdbDatabase>().ok());
                if let Some(db) = db
                    && !db.object_store_names().contains(STORE)
                {
                    let _ = db.create_object_store(STORE);
                }
            },
        );
        open.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
        let db: web_sys::IdbDatabase = wait(&open).await?.dyn_into()?;
        drop(upgrade);
        let mut cache = MemoryStore::default();
        let tx = db.transaction_with_str(STORE)?;
        let req = tx.object_store(STORE)?.get(&JsValue::from_str(slot))?;
        if let Some(text) = wait(&req).await?.as_string() {
            cache.slots.insert(slot.to_string(), text);
        }
        Ok(Self { db, cache })
    }
}

impl SaveStore for IdbStore {
    fn load_text(&mut self, slot: &str) -> Result<Option<String>, SaveError> {
        self.cache.load_text(slot)
    }

    fn store_text(&mut self, slot: &str, text: &str) -> Result<(), SaveError> {
        self.cache.store_text(slot, text)?;
        let tx = self
            .db
            .transaction_with_str_and_mode(STORE, web_sys::IdbTransactionMode::Readwrite)
            .map_err(js_err)?;
        tx.object_store(STORE)
            .map_err(js_err)?
            .put_with_key(&JsValue::from_str(text), &JsValue::from_str(slot))
            .map_err(js_err)?;
        Ok(())
    }
}
