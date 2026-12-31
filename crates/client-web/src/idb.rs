//! The web client's save store (FATE-34): IndexedDB database `fate`,
//! object store `saves`, one record per slot holding the save's RON text.
//! World saves (FATE-47) are in the same database: object store
//! `world_meta` (one RON header per world id) and `world_chunks` (one
//! record per chunk, keyed `<world id>/<x>_<y>_<z>`, holding
//! `StoredChunk::to_bytes`).
//!
//! IndexedDB is asynchronous and [`SaveStore`] is not, so the store keeps a
//! [`MemoryStore`] cache: [`IdbStore::open`] reads the scene's slot into it
//! before the scene starts, loads come from the cache, and every store updates the
//! cache and queues an IndexedDB `put` that completes in the background.

use fate_game::save::{MemoryStore, SaveError, SaveStore};
use fate_world::persist::{
    Append, ChunkKey, EditRecord, MemoryWorldStore, StoreError, StoredChunk, WorldId, WorldKind,
    WorldMeta, WorldProfile, WorldStore,
};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

const DB: &str = "fate";
const STORE: &str = "saves";
const WORLD_META: &str = "world_meta";
const WORLD_CHUNKS: &str = "world_chunks";
/// Version 2 added the world stores (FATE-47).
const DB_VERSION: u32 = 2;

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

/// Opens (creating or upgrading on first use) the `fate` database with
/// every object store.
async fn open_db() -> Result<web_sys::IdbDatabase, JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let factory = window.indexed_db()?.ok_or("IndexedDB is not available")?;
    let open = factory.open_with_u32(DB, DB_VERSION)?;
    let upgrade = Closure::<dyn FnMut(web_sys::IdbVersionChangeEvent)>::new(
        move |ev: web_sys::IdbVersionChangeEvent| {
            let db = ev
                .target()
                .and_then(|t| t.dyn_into::<web_sys::IdbOpenDbRequest>().ok())
                .and_then(|r| r.result().ok())
                .and_then(|r| r.dyn_into::<web_sys::IdbDatabase>().ok());
            if let Some(db) = db {
                for name in [STORE, WORLD_META, WORLD_CHUNKS] {
                    if !db.object_store_names().contains(name) {
                        let _ = db.create_object_store(name);
                    }
                }
            }
        },
    );
    open.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    let db: web_sys::IdbDatabase = wait(&open).await?.dyn_into()?;
    drop(upgrade);
    Ok(db)
}

impl IdbStore {
    /// Opens (creating on first use) the database and reads `slot`.
    pub async fn open(slot: &str) -> Result<Self, JsValue> {
        Self::open_slots(&[slot]).await
    }

    /// Opens the database and reads every slot in `slots` (the solo store
    /// keeps its snapshot and journal in two, FATE-136).
    pub async fn open_slots(slots: &[&str]) -> Result<Self, JsValue> {
        let db = open_db().await?;
        let mut cache = MemoryStore::default();
        for slot in slots {
            let tx = db.transaction_with_str(STORE)?;
            let req = tx.object_store(STORE)?.get(&JsValue::from_str(slot))?;
            if let Some(text) = wait(&req).await?.as_string() {
                cache.slots.insert(slot.to_string(), text);
            }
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

fn store_err(e: JsValue) -> StoreError {
    StoreError::Unavailable(format!("{e:?}"))
}

/// World saves in IndexedDB (FATE-47), with an in-memory cache:
/// [`IdbWorldStore::open`] reads every world into it before a scene starts;
/// reads come from the cache, and every change updates it and queues an
/// IndexedDB `put` of the world header or the chunk that changed.
pub struct IdbWorldStore {
    db: web_sys::IdbDatabase,
    cache: MemoryWorldStore,
}

fn chunk_key(id: &WorldId, c: ChunkKey) -> String {
    format!("{}/{}_{}_{}", id.0, c.x, c.y, c.z)
}

fn parse_chunk_key(k: &str) -> Option<(WorldId, ChunkKey)> {
    let (id, c) = k.rsplit_once('/')?;
    let v: Vec<i64> = c
        .split('_')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    (v.len() == 3).then(|| (WorldId(id.to_string()), ChunkKey::new(v[0], v[1], v[2])))
}

impl IdbWorldStore {
    /// Opens the database and reads every saved world into the cache.
    pub async fn open() -> Result<Self, JsValue> {
        let db = open_db().await?;
        let mut cache = MemoryWorldStore::default();
        let tx = db.transaction_with_str_sequence(&js_sys::Array::of2(
            &JsValue::from_str(WORLD_META),
            &JsValue::from_str(WORLD_CHUNKS),
        ))?;
        let metas = js_sys::Array::from(&wait(&tx.object_store(WORLD_META)?.get_all()?).await?);
        for m in metas.iter() {
            if let Some(text) = m.as_string()
                && let Ok(meta) = ron::from_str::<WorldMeta>(&text)
            {
                cache.insert_world(meta);
            }
        }
        let chunks = tx.object_store(WORLD_CHUNKS)?;
        let keys = js_sys::Array::from(&wait(&chunks.get_all_keys()?).await?);
        let values = js_sys::Array::from(&wait(&chunks.get_all()?).await?);
        for (k, v) in keys.iter().zip(values.iter()) {
            let (Some(k), Ok(bytes)) = (k.as_string(), v.dyn_into::<js_sys::Uint8Array>()) else {
                continue;
            };
            if let (Some((id, c)), Ok(stored)) = (
                parse_chunk_key(&k),
                StoredChunk::from_bytes(&bytes.to_vec()),
            ) {
                cache.insert_chunk(&id, c, stored);
            }
        }
        Ok(Self { db, cache })
    }

    fn put(&self, store: &str, key: &str, value: &JsValue) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_str_and_mode(store, web_sys::IdbTransactionMode::Readwrite)
            .map_err(store_err)?;
        tx.object_store(store)
            .map_err(store_err)?
            .put_with_key(value, &JsValue::from_str(key))
            .map_err(store_err)?;
        Ok(())
    }

    fn put_meta(&self, id: &WorldId) -> Result<(), StoreError> {
        let Some(meta) = self.cache.worlds.get(id).map(|(m, _)| m) else {
            return Ok(());
        };
        let text = ron::to_string(meta).map_err(|e| StoreError::Corrupt(e.to_string()))?;
        self.put(WORLD_META, &id.0, &JsValue::from_str(&text))
    }

    fn put_chunk(&self, id: &WorldId, c: ChunkKey) -> Result<(), StoreError> {
        let Some(stored) = self.cache.stored_chunk(id, c) else {
            return Ok(());
        };
        let bytes = js_sys::Uint8Array::from(&stored.to_bytes()[..]);
        self.put(WORLD_CHUNKS, &chunk_key(id, c), &bytes.into())
    }
}

impl WorldStore for IdbWorldStore {
    fn create_world(
        &mut self,
        seed: u64,
        gen_version: u32,
        kind: WorldKind,
        profile: WorldProfile,
    ) -> Result<WorldId, StoreError> {
        let id = self.cache.create_world(seed, gen_version, kind, profile)?;
        self.put_meta(&id)?;
        Ok(id)
    }
    fn world(&mut self, id: &WorldId) -> Result<Option<WorldMeta>, StoreError> {
        self.cache.world(id)
    }
    fn chunks(&mut self, id: &WorldId) -> Result<Vec<ChunkKey>, StoreError> {
        self.cache.chunks(id)
    }
    fn append_edits(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        from_seq: u64,
        edits: &[EditRecord],
    ) -> Result<Append, StoreError> {
        let r = self.cache.append_edits(id, chunk, from_seq, edits)?;
        if matches!(r, Append::Ok { .. }) {
            self.put_chunk(id, chunk)?;
        }
        Ok(r)
    }
    fn edits_since(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        from_seq: u64,
    ) -> Result<Vec<(u64, EditRecord)>, StoreError> {
        self.cache.edits_since(id, chunk, from_seq)
    }
    fn put_snapshot(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        upto_seq: u64,
        bytes: &[u8],
    ) -> Result<(), StoreError> {
        self.cache.put_snapshot(id, chunk, upto_seq, bytes)?;
        self.put_chunk(id, chunk)
    }
    fn snapshot(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
    ) -> Result<Option<(u64, Vec<u8>)>, StoreError> {
        self.cache.snapshot(id, chunk)
    }
    fn prune(&mut self, id: &WorldId, chunk: ChunkKey, upto_seq: u64) -> Result<(), StoreError> {
        self.cache.prune(id, chunk, upto_seq)?;
        self.put_chunk(id, chunk)
    }
}
