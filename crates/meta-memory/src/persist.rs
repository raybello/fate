//! The solo store, persisted (FATE-136): a [`MemoryStore`] that survives
//! restarts as a snapshot plus a journal.
//!
//! - **Snapshot:** the account-side tables and the credential subjects (not
//!   sessions, subscribers or the clock), bincode-encoded ([`MemoryStore::snapshot`],
//!   [`MemoryStore::restore`]).
//! - **Journal:** each successful call that changes something, with the time
//!   it was made at ([`JournalEntry`]). Opening replays the journal over the
//!   snapshot at the recorded times; the engine is deterministic (rolls are
//!   seeded from the store seed and the request), so the replay rebuilds the
//!   same rows. Every [`COMPACT_EVERY`] entries the journal folds into a new
//!   snapshot.
//!
//! Where the bytes live is the client's business ([`SoloStorage`]): a file
//! on desktop, IndexedDB on the web, memory in tests.

use std::collections::BTreeMap;

use fate_meta::engine::{AccountRow, ItemRow, PatternRow, StoredRequest, VehicleRow};
use fate_meta::wire::{Call, Reply, call_store};
use fate_meta::*;
use serde::{Deserialize, Serialize};

use crate::{MemoryConfig, MemoryStore};

/// Snapshot format version.
const VERSION: u32 = 1;

/// Journal entries between snapshots.
pub const COMPACT_EVERY: usize = 64;

#[derive(Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    next_id: u64,
    accounts: BTreeMap<AccountId, AccountRow>,
    items: BTreeMap<ItemId, ItemRow>,
    materials: BTreeMap<(AccountId, MaterialId), u64>,
    daily: BTreeMap<(AccountId, u32, Rarity), u64>,
    patterns: BTreeMap<(AccountId, ArchetypeId), PatternRow>,
    vehicles: BTreeMap<VehicleId, VehicleRow>,
    pity: BTreeMap<(AccountId, ActivityId), u16>,
    projects: BTreeMap<(AccountId, ProjectId), Vec<(MaterialId, u64)>>,
    requests: BTreeMap<RequestId, StoredRequest>,
    audit: Vec<AuditRow>,
    subjects: BTreeMap<String, AccountId>,
}

/// One journalled call: who made it (their credential subject), when, and
/// what.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JournalEntry {
    /// Milliseconds since the epoch when the call was made.
    pub now_ms: u64,
    /// The `Credential::Dev` subject of the caller.
    pub subject: String,
    /// Their display name (for signing in on replay).
    pub display_name: String,
    /// The call.
    pub call: Call,
}

/// Whether a call can change the store (only those are journalled).
pub fn mutates(call: &Call) -> bool {
    !matches!(
        call,
        Call::Account
            | Call::Inventory
            | Call::Garage
            | Call::ProjectProgress { .. }
            | Call::MatchResult { .. }
    )
}

impl MemoryStore {
    /// The account-side tables and the credential subjects, encoded. The
    /// world-log and queue tables (worlds, edits, chunk snapshots, tickets)
    /// are left out: a solo store only takes a client's calls
    /// ([`call_store`] refuses the world-log and queue ones), so they stay
    /// empty, and leaving them out keeps their code out of the web build.
    pub fn snapshot(&self) -> Vec<u8> {
        let st = self.lock();
        let t = &st.t;
        wire::encode(&Snapshot {
            version: VERSION,
            next_id: t.next_id,
            accounts: t.accounts.clone(),
            items: t.items.clone(),
            materials: t.materials.clone(),
            daily: t.daily.clone(),
            patterns: t.patterns.clone(),
            vehicles: t.vehicles.clone(),
            pity: t.pity.clone(),
            projects: t.projects.clone(),
            requests: t.requests.clone(),
            audit: t.audit.clone(),
            subjects: st.subjects.clone(),
        })
    }

    /// A store built from `cfg` holding a snapshot's rows.
    pub fn restore(cfg: MemoryConfig, bytes: &[u8]) -> Result<Self, MetaError> {
        let s: Snapshot = wire::decode(bytes)?;
        if s.version != VERSION {
            return Err(MetaError::Backend(format!(
                "solo store snapshot version {} (expected {VERSION})",
                s.version
            )));
        }
        let store = Self::new(cfg);
        {
            let mut st = store.lock();
            let t = &mut st.t;
            t.next_id = s.next_id;
            t.accounts = s.accounts;
            t.items = s.items;
            t.materials = s.materials;
            t.daily = s.daily;
            t.patterns = s.patterns;
            t.vehicles = s.vehicles;
            t.pity = s.pity;
            t.projects = s.projects;
            t.requests = s.requests;
            t.audit = s.audit;
            st.subjects = s.subjects;
        }
        Ok(store)
    }

    /// Replays journalled calls in order, each at its recorded time. A call
    /// that fails now (it failed then too, or was a duplicate) is skipped.
    pub async fn replay(&self, entries: &[JournalEntry]) -> Result<(), MetaError> {
        for e in entries {
            let s = self
                .sign_in(Credential::Dev {
                    subject: e.subject.clone(),
                    display_name: e.display_name.clone(),
                })
                .await?;
            self.lock().t.clock_override = Some(e.now_ms);
            let _ = call_store(self, &s, e.call.clone()).await;
            self.lock().t.clock_override = None;
        }
        Ok(())
    }
}

/// What a [`SoloStorage`] holds: the last snapshot, if any, and the journal
/// entries after it, oldest first.
pub type Saved = (Option<Vec<u8>>, Vec<Vec<u8>>);

/// Where a solo store's bytes live.
pub trait SoloStorage {
    /// What was saved.
    fn load(&mut self) -> Result<Saved, MetaError>;
    /// Appends one journal entry.
    fn append(&mut self, entry: &[u8]) -> Result<(), MetaError>;
    /// Replaces the snapshot and empties the journal.
    fn compact(&mut self, snapshot: &[u8]) -> Result<(), MetaError>;
}

/// Storage in memory (tests).
#[derive(Clone, Debug, Default)]
pub struct MemoryStorage {
    /// The snapshot.
    pub snapshot: Option<Vec<u8>>,
    /// The journal.
    pub journal: Vec<Vec<u8>>,
}

impl SoloStorage for MemoryStorage {
    fn load(&mut self) -> Result<Saved, MetaError> {
        Ok((self.snapshot.clone(), self.journal.clone()))
    }
    fn append(&mut self, entry: &[u8]) -> Result<(), MetaError> {
        self.journal.push(entry.to_vec());
        Ok(())
    }
    fn compact(&mut self, snapshot: &[u8]) -> Result<(), MetaError> {
        self.snapshot = Some(snapshot.to_vec());
        self.journal.clear();
        Ok(())
    }
}

/// One player's solo store: a [`MemoryStore`] signed in as the profile, its
/// changes saved to a [`SoloStorage`] as they happen.
pub struct SoloStore {
    store: MemoryStore,
    storage: Box<dyn SoloStorage>,
    subject: String,
    display_name: String,
    session: Session,
    journal: usize,
}

impl SoloStore {
    /// Opens the profile `subject`'s store: the saved snapshot (or a new
    /// store), with the journal replayed, signed in (a new account on first
    /// use).
    pub async fn open(
        cfg: MemoryConfig,
        mut storage: Box<dyn SoloStorage>,
        subject: &str,
        display_name: &str,
    ) -> Result<Self, MetaError> {
        let (snap, journal) = storage.load()?;
        let fresh = snap.is_none() && journal.is_empty();
        let store = match snap {
            Some(b) => MemoryStore::restore(cfg, &b)?,
            None => MemoryStore::new(cfg),
        };
        let entries: Vec<JournalEntry> = journal
            .iter()
            .map(|b| wire::decode(b))
            .collect::<Result<_, _>>()?;
        store.replay(&entries).await?;
        let session = store
            .sign_in(Credential::Dev {
                subject: subject.to_string(),
                display_name: display_name.to_string(),
            })
            .await?;
        let mut out = Self {
            store,
            storage,
            subject: subject.to_string(),
            display_name: display_name.to_string(),
            session,
            journal: entries.len(),
        };
        // A new profile: save its account (made by signing in) at once.
        if fresh || out.journal >= COMPACT_EVERY {
            out.compact()?;
        }
        Ok(out)
    }

    /// The signed-in session.
    pub fn session(&self) -> Session {
        self.session
    }

    /// The store, for reads and the admin checks.
    pub fn store(&self) -> &MemoryStore {
        &self.store
    }

    /// Runs `call` as this profile; a successful change is journalled (and
    /// the journal compacted every [`COMPACT_EVERY`] entries).
    pub async fn call(&mut self, call: Call) -> Result<Reply, MetaError> {
        let now_ms = self.store.lock().t.now_ms_for_journal();
        let journal = mutates(&call).then(|| call.clone());
        let r = call_store(&self.store, &self.session, call).await;
        if let (Ok(_), Some(call)) = (&r, journal) {
            let entry = JournalEntry {
                now_ms,
                subject: self.subject.clone(),
                display_name: self.display_name.clone(),
                call,
            };
            self.storage.append(&wire::encode(&entry))?;
            self.journal += 1;
            if self.journal >= COMPACT_EVERY {
                self.compact()?;
            }
        }
        r
    }

    /// Imports a pre-store solo save once (FATE-136), then folds it into
    /// a new snapshot at once: the import is not journalled, so the snapshot
    /// is what keeps it. Its request id stays in the store, so running it
    /// again (after a crash before the client marked its save migrated)
    /// changes nothing.
    pub fn import(&mut self, imp: &SoloImport) -> Result<ImportReceipt, MetaError> {
        let r = self.store.import_solo(&self.session, imp)?;
        if r.imported {
            self.compact()?;
        }
        Ok(r)
    }

    /// Folds the journal into a new snapshot now (on quit, for example).
    pub fn compact(&mut self) -> Result<(), MetaError> {
        self.storage.compact(&self.store.snapshot())?;
        self.journal = 0;
        Ok(())
    }
}

impl crate::Tables {
    fn now_ms_for_journal(&self) -> u64 {
        use fate_meta::engine::Db;
        self.now_ms()
    }
}
