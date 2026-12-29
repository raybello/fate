//! The solo store in the clients (FATE-136): a `fate_meta_memory`
//! [`SoloStore`] for the player's profile, persisted through the save store
//! the client already has (IndexedDB on the web, files on desktop), and the
//! drain that answers the sim's [`fate_game::meta_bridge`] requests after
//! every frame.
//!
//! The snapshot and the journal are two text slots:
//! `meta.<profile>.snapshot` (hex) and `meta.<profile>.journal` (one hex
//! line per entry).

use std::sync::Arc;

use bevy_ecs::prelude::World;
use fate_game::save::SaveStore;
use fate_meta::MetaError;
use fate_meta_memory::persist::{Saved, SoloStorage, SoloStore};
use fate_meta_memory::{MemoryConfig, TestVerifier};

/// The two slots of a profile.
pub fn slots(profile: &str) -> [String; 2] {
    [
        format!("meta.{profile}.snapshot"),
        format!("meta.{profile}.journal"),
    ]
}

fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push_str(&format!("{x:02x}"));
    }
    s
}

fn unhex(s: &str) -> Result<Vec<u8>, MetaError> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return Err(MetaError::Backend("solo store: odd hex length".into()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&s[i..i + 2], 16)
                .map_err(|e| MetaError::Backend(format!("solo store: {e}")))
        })
        .collect()
}

fn save_err(e: impl std::fmt::Display) -> MetaError {
    MetaError::Backend(format!("solo store: {e}"))
}

/// A solo store's bytes in two slots of a [`SaveStore`].
pub struct SlotStorage {
    store: Box<dyn SaveStore>,
    snapshot: String,
    journal: String,
}

impl SlotStorage {
    /// The profile's slots in `store`.
    pub fn new(store: Box<dyn SaveStore>, profile: &str) -> Self {
        let [snapshot, journal] = slots(profile);
        Self {
            store,
            snapshot,
            journal,
        }
    }
}

impl SoloStorage for SlotStorage {
    fn load(&mut self) -> Result<Saved, MetaError> {
        let snap = self
            .store
            .load_text(&self.snapshot)
            .map_err(save_err)?
            .filter(|t| !t.trim().is_empty())
            .map(|t| unhex(&t))
            .transpose()?;
        let journal = self
            .store
            .load_text(&self.journal)
            .map_err(save_err)?
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(unhex)
            .collect::<Result<_, _>>()?;
        Ok((snap, journal))
    }

    fn append(&mut self, entry: &[u8]) -> Result<(), MetaError> {
        let mut text = self
            .store
            .load_text(&self.journal)
            .map_err(save_err)?
            .unwrap_or_default();
        text.push_str(&hex(entry));
        text.push('\n');
        self.store
            .store_text(&self.journal, &text)
            .map_err(save_err)
    }

    fn compact(&mut self, snapshot: &[u8]) -> Result<(), MetaError> {
        self.store
            .store_text(&self.snapshot, &hex(snapshot))
            .map_err(save_err)?;
        self.store.store_text(&self.journal, "").map_err(save_err)
    }
}

/// The wall clock: `Date.now()` in the browser, the system time elsewhere.
pub struct WallClock;

impl fate_meta::rules::Clock for WallClock {
    fn now_ms(&self) -> u64 {
        #[cfg(target_arch = "wasm32")]
        {
            js_sys::Date::now() as u64
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64)
        }
    }
}

/// The player's solo store, answering the sim's requests.
pub struct SoloMeta {
    store: SoloStore,
    /// This session's nonce and request count, for the calls the client
    /// makes itself (the garage).
    nonce: u64,
    seq: u32,
}

impl SoloMeta {
    /// Opens profile `profile`'s store from `storage` (restoring and
    /// replaying what it holds).
    pub fn open(storage: Box<dyn SoloStorage>, profile: &str) -> Result<Self, String> {
        Self::open_with_clock(storage, profile, Arc::new(WallClock))
    }

    /// [`SoloMeta::open`] on `clock` (a test's manual clock).
    #[allow(
        dead_code,
        reason = "the restart test's; fate-client-native compiles this file too"
    )]
    pub fn open_with_clock(
        storage: Box<dyn SoloStorage>,
        profile: &str,
        clock: Arc<dyn fate_meta::rules::Clock>,
    ) -> Result<Self, String> {
        let (rules, catalog, roller) = fate_game::meta_bridge::solo_parts();
        let cfg = MemoryConfig {
            rules,
            catalog,
            roller,
            // Solo play trusts no server.
            verifier: Arc::new(TestVerifier::default()),
            clock: clock.clone(),
            // One seed per profile: its rolls replay from the journal.
            seed: xxhash_rust::xxh3::xxh3_64(profile.as_bytes()),
            allow_sandbox: false,
        };
        let store = pollster::block_on(SoloStore::open(cfg, storage, profile, profile))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            store,
            nonce: clock.now_ms(),
            seq: 0,
        })
    }

    /// The signed-in session.
    #[cfg(test)]
    pub fn session(&self) -> fate_meta::Session {
        self.store.session()
    }

    /// Answers the world's pending requests (the in-memory store replies at
    /// once); the replies reach the sim at the start of the next tick.
    /// Returns how many it answered.
    pub fn drain(&mut self, world: &mut World) -> usize {
        let store = &mut self.store;
        fate_game::meta_bridge::drain_with(world, |r| {
            pollster::block_on(store.call(r.call.clone()))
        })
    }

    /// Imports a pre-store save once (FATE-136); see
    /// `fate_meta_memory::persist::SoloStore::import`.
    pub fn import(
        &mut self,
        imp: &fate_meta::SoloImport,
    ) -> Result<fate_meta::ImportReceipt, String> {
        self.store.import(imp).map_err(|e| e.to_string())
    }

    /// Folds the journal into the snapshot (on quit).
    pub fn compact(&mut self) -> Result<(), String> {
        self.store.compact().map_err(|e| e.to_string())
    }
}

impl fate_game::garage::store::MetaCall for SoloMeta {
    fn next_req(&mut self) -> fate_meta::RequestId {
        self.seq = self.seq.wrapping_add(1);
        // Player usize::MAX: never a sim player, so never a sim request's id.
        fate_game::meta_bridge::request_id(self.nonce, usize::MAX, 0, self.seq)
    }

    fn call(&mut self, call: fate_meta::wire::Call) -> Result<fate_meta::wire::Reply, MetaError> {
        pollster::block_on(self.store.call(call))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_game::save::MemoryStore as Slots;

    /// A [`SaveStore`] whose slots the test can read after the store moved.
    #[derive(Clone, Default)]
    struct Shared(std::rc::Rc<std::cell::RefCell<Slots>>);

    impl SaveStore for Shared {
        fn load_text(&mut self, slot: &str) -> Result<Option<String>, fate_game::save::SaveError> {
            self.0.borrow_mut().load_text(slot)
        }
        fn store_text(&mut self, slot: &str, text: &str) -> Result<(), fate_game::save::SaveError> {
            self.0.borrow_mut().store_text(slot, text)
        }
    }

    #[test]
    fn hex_round_trips() {
        let b = vec![0u8, 1, 0xab, 0xff];
        assert_eq!(unhex(&hex(&b)).unwrap(), b);
        assert!(unhex("abc").is_err());
    }

    #[test]
    fn a_profile_reopens_with_its_account() {
        let slots_store = Shared::default();
        let a = SoloMeta::open(
            Box::new(SlotStorage::new(Box::new(slots_store.clone()), "p")),
            "p",
        )
        .expect("open");
        let account = a.session().account;
        drop(a);
        // The snapshot slot holds the new profile.
        assert!(
            slots_store
                .0
                .borrow_mut()
                .load_text("meta.p.snapshot")
                .unwrap()
                .is_some()
        );
        let b = SoloMeta::open(
            Box::new(SlotStorage::new(Box::new(slots_store.clone()), "p")),
            "p",
        )
        .expect("reopen");
        assert_eq!(b.session().account, account);
    }
}
