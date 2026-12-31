//! The player's world saves through fate-meta (FATE-47, FATE-53): a
//! [`fate_world::persist::WorldStore`] over a [`MetaStore`]'s world calls,
//! so the terrain's edit log lives in the backend (the solo store or
//! SpacetimeDB) as the inventory does. The store keeps each chunk's edit
//! records; snapshots are object storage's (Phase 3), so here they are not
//! kept: every edit stays in the log, which is what a reload replays.
//!
//! The calls block (each is one store round trip). An append's request id
//! is the hash of what it appends, so a retry after a lost answer replays
//! instead of appending twice; each `create_world` makes a new world.

use fate_meta::{ChunkCoord, MetaError, MetaStore, Session, WorldAuth, WorldSettings};
use fate_world::persist::{
    Append, ChunkKey, EditRecord, StoreError, WorldId, WorldKind, WorldMeta, WorldProfile,
    WorldStore,
};

/// The player's worlds in a [`MetaStore`], as the account `session`.
pub struct MetaWorldStore<'a> {
    store: &'a dyn MetaStore,
    session: Session,
    /// This store's nonce and the worlds it created, for `create_world`'s
    /// request ids (a world is new each time).
    nonce: u64,
    created: u64,
}

impl<'a> MetaWorldStore<'a> {
    /// Worlds in `store`, owned by `session`'s account. `nonce` keeps this
    /// session's new worlds apart from earlier sessions' (the bridge's
    /// session nonce, `MetaRequests::nonce`).
    pub fn new(store: &'a dyn MetaStore, session: Session, nonce: u64) -> Self {
        Self {
            store,
            session,
            nonce,
            created: 0,
        }
    }

    fn auth(&self) -> WorldAuth {
        WorldAuth::Member(self.session)
    }
}

fn id_of(id: &WorldId) -> Result<fate_meta::WorldId, StoreError> {
    id.0.parse().map_err(|_| StoreError::NoWorld(id.clone()))
}

fn err(id: &WorldId, e: MetaError) -> StoreError {
    match e {
        MetaError::NotFound => StoreError::NoWorld(id.clone()),
        MetaError::Locked => StoreError::Activity(id.clone()),
        MetaError::Backend(m) => StoreError::Unavailable(m),
        other => StoreError::Unavailable(other.to_string()),
    }
}

fn chunk(c: ChunkKey) -> ChunkCoord {
    let n = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    ChunkCoord {
        x: n(c.x),
        y: n(c.y),
        z: n(c.z),
    }
}

fn kind_to_meta(k: WorldKind) -> fate_meta::WorldKind {
    match k {
        WorldKind::PlayerWorld => fate_meta::WorldKind::PlayerWorld,
        WorldKind::Settlement => fate_meta::WorldKind::Settlement,
        WorldKind::Activity => fate_meta::WorldKind::Activity,
    }
}

fn kind_from_meta(k: fate_meta::WorldKind) -> WorldKind {
    match k {
        fate_meta::WorldKind::PlayerWorld => WorldKind::PlayerWorld,
        fate_meta::WorldKind::Settlement => WorldKind::Settlement,
        fate_meta::WorldKind::Activity => WorldKind::Activity,
    }
}

/// A world's own settings in the store's `settings_ron` (FATE-128). A
/// mission world keeps it empty, as worlds made before profiles do.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Settings {
    #[serde(default)]
    profile: WorldProfile,
}

fn settings_ron(profile: WorldProfile) -> String {
    match profile {
        WorldProfile::Mission => String::new(),
        p => ron::to_string(&Settings { profile: p }).expect("settings serialise"),
    }
}

/// The profile in `settings_ron`; an empty, older or unreadable one is a
/// mission world.
fn profile_of(settings_ron: &str) -> WorldProfile {
    ron::from_str::<Settings>(settings_ron)
        .map(|s| s.profile)
        .unwrap_or_default()
}

fn req(parts: &[u8]) -> fate_meta::RequestId {
    xxhash_rust::xxh3::xxh3_128(parts)
}

impl WorldStore for MetaWorldStore<'_> {
    fn now_ms(&mut self) -> Option<u64> {
        pollster::block_on(self.store.now_ms()).ok()
    }

    fn create_world(
        &mut self,
        seed: u64,
        gen_version: u32,
        kind: WorldKind,
        profile: WorldProfile,
    ) -> Result<WorldId, StoreError> {
        let mut b = b"create_world".to_vec();
        b.extend_from_slice(&self.session.account.to_le_bytes());
        b.extend_from_slice(&self.nonce.to_le_bytes());
        b.extend_from_slice(&self.created.to_le_bytes());
        self.created += 1;
        b.extend_from_slice(&seed.to_le_bytes());
        b.extend_from_slice(&gen_version.to_le_bytes());
        let settings_ron = settings_ron(profile);
        b.extend_from_slice(settings_ron.as_bytes());
        let settings = WorldSettings {
            kind: kind_to_meta(kind),
            settings_ron,
            gen_version: gen_version.min(u32::from(u16::MAX)) as u16,
        };
        let id =
            pollster::block_on(
                self.store
                    .create_world(req(&b), &self.session, seed, settings),
            )
            .map_err(|e| StoreError::Unavailable(e.to_string()))?;
        Ok(WorldId(id.to_string()))
    }

    fn world(&mut self, id: &WorldId) -> Result<Option<WorldMeta>, StoreError> {
        let Ok(w) = id_of(id) else { return Ok(None) };
        match pollster::block_on(self.store.world(&self.auth(), w)) {
            Ok(v) => Ok(Some(WorldMeta {
                id: id.clone(),
                seed: v.seed,
                gen_version: u32::from(v.settings.gen_version),
                kind: kind_from_meta(v.settings.kind),
                profile: profile_of(&v.settings.settings_ron),
            })),
            Err(MetaError::NotFound) => Ok(None),
            Err(e) => Err(err(id, e)),
        }
    }

    fn chunks(&mut self, id: &WorldId) -> Result<Vec<ChunkKey>, StoreError> {
        let w = id_of(id)?;
        let c = pollster::block_on(self.store.chunks(&self.auth(), w)).map_err(|e| err(id, e))?;
        Ok(c.into_iter()
            .map(|c| ChunkKey::new(i64::from(c.x), i64::from(c.y), i64::from(c.z)))
            .collect())
    }

    fn append_edits(
        &mut self,
        id: &WorldId,
        key: ChunkKey,
        from_seq: u64,
        edits: &[EditRecord],
    ) -> Result<Append, StoreError> {
        let w = id_of(id)?;
        let c = chunk(key);
        let mut b = b"append_edits".to_vec();
        b.extend_from_slice(&w.to_le_bytes());
        for v in [c.x, c.y, c.z] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&from_seq.to_le_bytes());
        for e in edits {
            b.extend_from_slice(&e.0);
        }
        let records: Vec<fate_meta::EditRecord> =
            edits.iter().map(|e| fate_meta::EditRecord(e.0)).collect();
        let from = u32::try_from(from_seq).map_err(|_| StoreError::Corrupt("seq".into()))?;
        match pollster::block_on(self.store.append_edits(
            req(&b),
            &self.auth(),
            w,
            c,
            from,
            records,
        )) {
            Ok(next) => Ok(Append::Ok {
                next_seq: u64::from(next),
            }),
            Err(MetaError::Conflict) => {
                let next = pollster::block_on(self.store.edits_since(&self.auth(), w, c, u32::MAX))
                    .map_err(|e| err(id, e))?
                    .next_seq;
                Ok(Append::Conflict {
                    next_seq: u64::from(next),
                })
            }
            Err(e) => Err(err(id, e)),
        }
    }

    fn edits_since(
        &mut self,
        id: &WorldId,
        key: ChunkKey,
        from_seq: u64,
    ) -> Result<Vec<(u64, EditRecord)>, StoreError> {
        let w = id_of(id)?;
        let from = u32::try_from(from_seq).unwrap_or(u32::MAX);
        let e = pollster::block_on(self.store.edits_since(&self.auth(), w, chunk(key), from))
            .map_err(|e| err(id, e))?;
        Ok(e.edits
            .into_iter()
            .map(|(s, r)| (u64::from(s), EditRecord(r.0)))
            .collect())
    }

    /// Snapshots go to object storage (Phase 3): none is kept, so every
    /// edit stays in the log.
    fn put_snapshot(
        &mut self,
        _id: &WorldId,
        _chunk: ChunkKey,
        _upto_seq: u64,
        _bytes: &[u8],
    ) -> Result<(), StoreError> {
        Ok(())
    }

    fn snapshot(
        &mut self,
        _id: &WorldId,
        _chunk: ChunkKey,
    ) -> Result<Option<(u64, Vec<u8>)>, StoreError> {
        Ok(None)
    }

    /// No snapshot is kept, so nothing is pruned.
    fn prune(&mut self, _id: &WorldId, _chunk: ChunkKey, _upto_seq: u64) -> Result<(), StoreError> {
        Ok(())
    }
}
