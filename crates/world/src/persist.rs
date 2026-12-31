//! Solo world saves (FATE-47, spec 07a §7): a world is its seed plus, per
//! chunk, a log of 16-byte edit records, compacted now and then into an SDF
//! snapshot ([`crate::serial`]'s FCHK format).
//!
//! - [`EditRecord`] is the on-disk edit: chunk-local and quantised, so the
//!   same bytes come back on every platform. Worlds that persist quantise
//!   their edits on apply ([`quantize`]), so the live world and a reloaded
//!   one are identical.
//! - [`WorldStore`] is the seam a server can host later (fate-meta's world
//!   ops): one call per operation, opaque record and snapshot bytes, and
//!   per-chunk sequence numbers. [`MemoryWorldStore`] and [`FileWorldStore`]
//!   are the local stores.
//! - Activity worlds never keep edits (owner rule): stores refuse to append
//!   to them.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use fate_core::math::{EulerRot, I64Vec3};
use fate_core::{Quat, Vec3, WorldPos};
use serde::{Deserialize, Serialize};

use crate::edit::{Brush, Edit, EditOp};
use crate::voxel::{ChunkCoord, Material};

/// `data/world_saves.ron`, compiled in.
pub const RULES: (&str, &str) = (
    "data/world_saves.ron",
    include_str!("../../../data/world_saves.ron"),
);

/// The save rules (`data/world_saves.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveRules {
    /// Format version (1).
    pub version: u32,
    /// The journal flushes at least this often, s.
    pub flush_every_s: f32,
    /// ...or once this many edits are waiting.
    pub flush_every_edits: usize,
    /// A chunk with more edits than this since its snapshot is compacted.
    pub compact_after_edits: usize,
    /// How long a server keeps pruned edits, h (a local store prunes at once).
    pub server_prune_after_h: f32,
}

impl SaveRules {
    /// Parses and validates the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported version {}", r.version));
        }
        if !(r.flush_every_s > 0.0 && r.flush_every_edits > 0 && r.compact_after_edits > 0) {
            return Err(
                "flush_every_s, flush_every_edits and compact_after_edits must be positive".into(),
            );
        }
        Ok(r)
    }

    /// The compiled-in file.
    pub fn builtin() -> &'static Self {
        static R: OnceLock<SaveRules> = OnceLock::new();
        R.get_or_init(|| Self::parse(RULES.1).expect("data/world_saves.ron"))
    }
}

/// The terrain generator's version. A world keeps the version it was made
/// with: an older world loads and generates its untouched chunks as that
/// version did (version 1 has no caves, FATE-133), and a world from a newer
/// generator refuses to load.
///
/// | Version | Adds |
/// | --- | --- |
/// | 1 | FATE-28 generation |
/// | 2 | caves ([`crate::worldgen::CAVES_FROM`], FATE-133) |
pub const GEN_VERSION: u32 = 2;

/// Bytes in one [`EditRecord`].
pub const RECORD_BYTES: usize = 16;

/// Position steps per metre in a record (1/64 m).
pub const POS_STEPS: f32 = 64.0;

/// Size steps per metre in a record (1/16 m, to 15.9 m).
pub const SIZE_STEPS: f32 = 16.0;

/// One edit as stored: 16 bytes, little-endian, relative to the chunk whose
/// log holds it. The bytes are opaque to a server.
///
/// ```text
/// 0..6   x, y, z   i16 ×3   position from the chunk's corner, 1/64 m (±512 m)
/// 6..9   sx, sy, sz u8 ×3   size, 1/16 m (to 15.9 m)
/// 9      brush | op << 2 | brush_hi << 4   brush 0 sphere, 1 box, 2 capsule, 3 blade, 4 cone, 5 stroke, 6 island
///                           (bits 0-1 and 4-5; FATE-133); op 0 add, 1 remove, 2 smooth, 3 paint
/// 10     material   u8
/// 11..13 yaw        u16     [−π, π) in 65,536 steps
/// 13     pitch      i8      [−π/2, π/2] in 254 steps
/// 14     roll       i8      [−π, π] in 254 steps
/// 15     strength   u8      tool strength against material hardness, 255 = full (FATE-133)
/// ```
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EditRecord(pub [u8; RECORD_BYTES]);

/// Why an edit does not fit a record.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RecordError {
    /// The position is more than 512 m from the chunk.
    #[error("edit position out of range for chunk {0:?}")]
    OutOfRange(I64Vec3),
    /// A size is negative or over 15.9 m.
    #[error("edit size {0:?} out of range (0 to 15.9 m)")]
    Size(Vec3),
    /// Bytes that are not a record.
    #[error("bad brush or op byte {0}")]
    Kind(u8),
}

fn q_pos(v: f32) -> Option<i16> {
    let s = (v * POS_STEPS).round();
    (s >= i16::MIN as f32 && s <= i16::MAX as f32).then_some(s as i16)
}

fn q_size(v: f32) -> Option<u8> {
    let s = (v * SIZE_STEPS).round();
    (0.0..=255.0).contains(&s).then_some(s as u8)
}

impl EditRecord {
    /// The record of `e` in the log of the LOD 0 chunk at `chunk`.
    pub fn from_edit(e: &Edit, chunk: I64Vec3) -> Result<Self, RecordError> {
        let rel = (e.pos.chunk - chunk).as_vec3() * fate_core::CHUNK_SIZE + e.pos.local;
        let (Some(x), Some(y), Some(z)) = (q_pos(rel.x), q_pos(rel.y), q_pos(rel.z)) else {
            return Err(RecordError::OutOfRange(chunk));
        };
        let size = match e.brush {
            Brush::Blade { w, h, d } => Vec3::new(w, h, d),
            _ => e.size,
        };
        let (Some(sx), Some(sy), Some(sz)) = (q_size(size.x), q_size(size.y), q_size(size.z))
        else {
            return Err(RecordError::Size(size));
        };
        let brush = match e.brush {
            Brush::Sphere => 0u8,
            Brush::Box => 1,
            Brush::Capsule => 2,
            Brush::Blade { .. } => 3,
            Brush::Cone => 4,
            Brush::Stroke => 5,
            Brush::Island => 6,
        };
        let op = match e.op {
            EditOp::Add => 0u8,
            EditOp::Remove => 1,
            EditOp::Smooth => 2,
            EditOp::Paint => 3,
        };
        let (yaw, pitch, roll) = e.rot.to_euler(EulerRot::YXZ);
        let pi = std::f32::consts::PI;
        let yaw_q = ((yaw / (2.0 * pi)).rem_euclid(1.0) * 65_536.0).round() as u32 as u16;
        let pitch_q = (pitch / (pi / 2.0) * 127.0).round().clamp(-127.0, 127.0) as i8;
        let roll_q = (roll / pi * 127.0).round().clamp(-127.0, 127.0) as i8;
        let mut b = [0u8; RECORD_BYTES];
        b[0..2].copy_from_slice(&x.to_le_bytes());
        b[2..4].copy_from_slice(&y.to_le_bytes());
        b[4..6].copy_from_slice(&z.to_le_bytes());
        b[6] = sx;
        b[7] = sy;
        b[8] = sz;
        b[9] = (brush & 3) | (op << 2) | ((brush >> 2) << 4);
        b[10] = e.material as u8;
        b[11..13].copy_from_slice(&yaw_q.to_le_bytes());
        b[13] = pitch_q as u8;
        b[14] = roll_q as u8;
        b[15] = e.strength;
        Ok(Self(b))
    }

    /// The edit this record holds, in the log of the chunk at `chunk`.
    pub fn to_edit(&self, chunk: I64Vec3) -> Result<Edit, RecordError> {
        let b = &self.0;
        let i16_at = |o: usize| i16::from_le_bytes([b[o], b[o + 1]]) as f32 / POS_STEPS;
        let rel = Vec3::new(i16_at(0), i16_at(2), i16_at(4));
        let size = Vec3::new(b[6] as f32, b[7] as f32, b[8] as f32) / SIZE_STEPS;
        let brush = match (b[9] & 3) | ((b[9] >> 4) & 3) << 2 {
            0 => Brush::Sphere,
            1 => Brush::Box,
            2 => Brush::Capsule,
            3 => Brush::Blade {
                w: size.x,
                h: size.y,
                d: size.z,
            },
            4 => Brush::Cone,
            5 => Brush::Stroke,
            6 => Brush::Island,
            _ => return Err(RecordError::Kind(b[9])),
        };
        let op = match (b[9] >> 2) & 3 {
            0 => EditOp::Add,
            1 => EditOp::Remove,
            2 => EditOp::Smooth,
            _ => EditOp::Paint,
        };
        if b[9] >> 6 != 0 {
            return Err(RecordError::Kind(b[9]));
        }
        let pi = std::f32::consts::PI;
        let yaw = u16::from_le_bytes([b[11], b[12]]) as f32 / 65_536.0 * 2.0 * pi;
        let yaw = if yaw >= pi { yaw - 2.0 * pi } else { yaw };
        let pitch = (b[13] as i8) as f32 / 127.0 * (pi / 2.0);
        let roll = (b[14] as i8) as f32 / 127.0 * pi;
        let rot = if (yaw, pitch, roll) == (0.0, 0.0, 0.0) {
            Quat::IDENTITY
        } else {
            Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll)
        };
        Ok(Edit {
            brush,
            size,
            pos: WorldPos::new(chunk, rel),
            rot,
            material: Material::from_id(b[10]),
            op,
            seq: 0,
            strength: b[15],
        })
    }
}

/// `e` as a world that persists applies it: through its record in its own
/// chunk's log and back, so a reloaded world matches the live one exactly.
/// The chunk-local grid lines up across chunks (16 m is a whole number of
/// 1/64 m steps), so the record in any other chunk's log decodes to the same
/// edit.
pub fn quantize(e: &Edit) -> Result<Edit, RecordError> {
    let mut q = EditRecord::from_edit(e, e.pos.chunk)?.to_edit(e.pos.chunk)?;
    q.seq = e.seq;
    Ok(q)
}

/// A world's id. The store assigns it ([`WorldStore::create_world`]); a
/// local world that goes online takes its server id.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct WorldId(pub String);

/// What a world is for.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorldKind {
    /// A player's own world: edits persist.
    PlayerWorld,
    /// A settlement: edits persist.
    Settlement,
    /// An activity map: edits reset every run and are never stored.
    Activity,
}

impl WorldKind {
    /// Whether its edits are stored.
    pub fn persists(self) -> bool {
        self != WorldKind::Activity
    }
}

/// Which terrain a world's seed is read with (FATE-128).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorldProfile {
    /// The mission terrain ([`crate::worldgen::Generator::new`]). Worlds
    /// saved before profiles were recorded are mission worlds.
    #[default]
    Mission,
    /// The open world: roads, mesas and the far ring
    /// ([`crate::worldgen::Generator::open_world`]).
    OpenWorld,
}

impl WorldProfile {
    /// The generator for `seed` with this profile, at the current version.
    pub fn generator(self, seed: u64) -> crate::worldgen::Generator {
        match self {
            WorldProfile::Mission => crate::worldgen::Generator::new(seed),
            WorldProfile::OpenWorld => crate::worldgen::Generator::open_world(seed),
        }
    }
}

/// A world's header.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldMeta {
    /// Its id.
    pub id: WorldId,
    /// Terrain seed.
    pub seed: u64,
    /// The generator version it was made with ([`GEN_VERSION`]).
    pub gen_version: u32,
    /// What it is for.
    pub kind: WorldKind,
    /// Which terrain its seed makes; missing in older saves, which are
    /// mission worlds.
    #[serde(default)]
    pub profile: WorldProfile,
}

impl WorldMeta {
    /// The generator that makes this world's ground: its profile and seed,
    /// at the version it was made with.
    pub fn generator(&self) -> crate::worldgen::Generator {
        let mut g = self.profile.generator(self.seed);
        crate::world_data::ChunkSource::set_gen_version(&mut g, self.gen_version);
        g
    }
}

/// A chunk's key in a store: a LOD 0 chunk coordinate.
pub type ChunkKey = I64Vec3;

/// What [`WorldStore::append_edits`] did.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Append {
    /// Stored; the chunk's next sequence number.
    Ok {
        /// The chunk's next seq (its number of edits).
        next_seq: u64,
    },
    /// `from_seq` was not the chunk's next seq: someone else appended.
    /// Fetch with [`WorldStore::edits_since`], re-apply, and try again.
    Conflict {
        /// The chunk's next seq.
        next_seq: u64,
    },
}

/// Store errors.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum StoreError {
    /// No such world.
    #[error("no world {0:?}")]
    NoWorld(WorldId),
    /// Activity worlds keep no edits.
    #[error("world {0:?} is an activity map and keeps no edits")]
    Activity(WorldId),
    /// A snapshot that does not cover a stored edit.
    #[error("snapshot upto_seq {upto} must be below next_seq {next}")]
    Snapshot {
        /// Its upto_seq.
        upto: u64,
        /// The chunk's next seq.
        next: u64,
    },
    /// The store cannot be reached (offline): try again later.
    #[error("store unavailable: {0}")]
    Unavailable(String),
    /// Stored bytes that do not read back.
    #[error("corrupt store: {0}")]
    Corrupt(String),
}

/// Where worlds are kept. One call per operation, so a server can host it
/// (fate-meta's world ops plus object storage for snapshots).
///
/// Sequence numbers are per chunk and 0-based: a chunk's next seq is its
/// number of edits, appends must start exactly there, and a snapshot covers
/// every edit up to and including its `upto_seq`.
pub trait WorldStore {
    /// The store's own time, ms since the epoch, when it has a trusted one
    /// (a server or a backend store). Local stores (files, IndexedDB, the
    /// in-memory test store) answer `None`: the device clock is not trusted
    /// for timed rules such as loot cache refills (FATE-128).
    fn now_ms(&mut self) -> Option<u64> {
        None
    }
    /// Creates a world and returns its id.
    fn create_world(
        &mut self,
        seed: u64,
        gen_version: u32,
        kind: WorldKind,
        profile: WorldProfile,
    ) -> Result<WorldId, StoreError>;
    /// A world's header.
    fn world(&mut self, id: &WorldId) -> Result<Option<WorldMeta>, StoreError>;
    /// The chunks with edits or a snapshot.
    fn chunks(&mut self, id: &WorldId) -> Result<Vec<ChunkKey>, StoreError>;
    /// Appends `edits` to a chunk's log, starting at seq `from_seq`.
    fn append_edits(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        from_seq: u64,
        edits: &[EditRecord],
    ) -> Result<Append, StoreError>;
    /// A chunk's edits with seq ≥ `from_seq`, after its newest snapshot,
    /// oldest first.
    fn edits_since(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        from_seq: u64,
    ) -> Result<Vec<(u64, EditRecord)>, StoreError>;
    /// Stores a chunk snapshot covering every edit up to `upto_seq`.
    fn put_snapshot(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        upto_seq: u64,
        bytes: &[u8],
    ) -> Result<(), StoreError>;
    /// A chunk's newest snapshot: (upto_seq, bytes).
    fn snapshot(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
    ) -> Result<Option<(u64, Vec<u8>)>, StoreError>;
    /// Drops a chunk's edits up to `upto_seq` (covered by a snapshot).
    fn prune(&mut self, id: &WorldId, chunk: ChunkKey, upto_seq: u64) -> Result<(), StoreError>;
}

/// One chunk in a store.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StoredChunk {
    /// Seq of `edits[0]`.
    pub base_seq: u64,
    /// Its edits from `base_seq` on.
    pub edits: Vec<EditRecord>,
    /// Its newest snapshot: (upto_seq, bytes).
    pub snapshot: Option<(u64, Vec<u8>)>,
}

impl StoredChunk {
    /// The chunk as bytes (the web client's IndexedDB record): its log in
    /// [`FileWorldStore`]'s format, then the snapshot:
    /// `log | has_snapshot u8 | upto u64 LE | len u32 LE | bytes`.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(13 + self.edits.len() * RECORD_BYTES + 13);
        b.extend_from_slice(b"FEDL");
        b.push(1);
        b.extend_from_slice(&self.base_seq.to_le_bytes());
        b.extend_from_slice(&(self.edits.len() as u32).to_le_bytes());
        for r in &self.edits {
            b.extend_from_slice(&r.0);
        }
        match &self.snapshot {
            Some((upto, bytes)) => {
                b.push(1);
                b.extend_from_slice(&upto.to_le_bytes());
                b.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                b.extend_from_slice(bytes);
            }
            None => b.push(0),
        }
        b
    }

    /// Reads [`StoredChunk::to_bytes`].
    pub fn from_bytes(b: &[u8]) -> Result<Self, StoreError> {
        let bad = || StoreError::Corrupt("stored chunk".into());
        let u32_at = |o: usize| -> Result<u32, StoreError> {
            Ok(u32::from_le_bytes(
                b.get(o..o + 4)
                    .ok_or_else(bad)?
                    .try_into()
                    .expect("4 bytes"),
            ))
        };
        let u64_at = |o: usize| -> Result<u64, StoreError> {
            Ok(u64::from_le_bytes(
                b.get(o..o + 8)
                    .ok_or_else(bad)?
                    .try_into()
                    .expect("8 bytes"),
            ))
        };
        if b.get(..5) != Some(&b"FEDL\x01"[..]) {
            return Err(bad());
        }
        let base_seq = u64_at(5)?;
        let n = u32_at(13)? as usize;
        let mut o = 17;
        let mut edits = Vec::with_capacity(n);
        for _ in 0..n {
            let r = b.get(o..o + RECORD_BYTES).ok_or_else(bad)?;
            edits.push(EditRecord(r.try_into().expect("16 bytes")));
            o += RECORD_BYTES;
        }
        let snapshot = match b.get(o) {
            Some(1) => {
                let upto = u64_at(o + 1)?;
                let len = u32_at(o + 9)? as usize;
                let bytes = b.get(o + 13..o + 13 + len).ok_or_else(bad)?.to_vec();
                Some((upto, bytes))
            }
            Some(0) => None,
            _ => return Err(bad()),
        };
        Ok(Self {
            base_seq,
            edits,
            snapshot,
        })
    }

    fn next_seq(&self) -> u64 {
        self.base_seq + self.edits.len() as u64
    }

    fn append(&mut self, from_seq: u64, edits: &[EditRecord]) -> Append {
        let next = self.next_seq();
        if from_seq != next {
            return Append::Conflict { next_seq: next };
        }
        self.edits.extend_from_slice(edits);
        Append::Ok {
            next_seq: self.next_seq(),
        }
    }

    fn since(&self, from_seq: u64) -> Vec<(u64, EditRecord)> {
        let after_snap = self.snapshot.as_ref().map_or(0, |(u, _)| u + 1);
        let from = from_seq.max(after_snap).max(self.base_seq);
        (from..self.next_seq())
            .map(|s| (s, self.edits[(s - self.base_seq) as usize]))
            .collect()
    }

    fn put_snapshot(&mut self, upto: u64, bytes: &[u8]) -> Result<(), StoreError> {
        let next = self.next_seq();
        if upto >= next {
            return Err(StoreError::Snapshot { upto, next });
        }
        self.snapshot = Some((upto, bytes.to_vec()));
        Ok(())
    }

    fn prune(&mut self, upto: u64) {
        if upto < self.base_seq {
            return;
        }
        let drop = ((upto + 1 - self.base_seq) as usize).min(self.edits.len());
        self.edits.drain(..drop);
        self.base_seq += drop as u64;
    }
}

/// A world in a [`MemoryWorldStore`]: its header and its chunks.
pub type StoredWorld = (WorldMeta, BTreeMap<(i64, i64, i64), StoredChunk>);

/// A store in memory: tests, and the web client's cache in front of
/// IndexedDB.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MemoryWorldStore {
    /// Worlds by id: header and chunks.
    pub worlds: BTreeMap<WorldId, StoredWorld>,
    /// Ids handed out so far.
    pub created: u64,
    /// While true every call fails as offline (tests).
    #[serde(skip)]
    pub offline: bool,
}

fn key(c: ChunkKey) -> (i64, i64, i64) {
    (c.x, c.y, c.z)
}

impl MemoryWorldStore {
    fn check(&self) -> Result<(), StoreError> {
        if self.offline {
            Err(StoreError::Unavailable("offline".into()))
        } else {
            Ok(())
        }
    }

    fn chunk_mut(&mut self, id: &WorldId, chunk: ChunkKey) -> Result<&mut StoredChunk, StoreError> {
        let (_, chunks) = self
            .worlds
            .get_mut(id)
            .ok_or_else(|| StoreError::NoWorld(id.clone()))?;
        Ok(chunks.entry(key(chunk)).or_default())
    }

    /// A world's chunk, for a store that writes through (IndexedDB).
    pub fn stored_chunk(&self, id: &WorldId, chunk: ChunkKey) -> Option<&StoredChunk> {
        self.worlds.get(id)?.1.get(&key(chunk))
    }

    /// Puts back a world read from a backing store.
    pub fn insert_world(&mut self, meta: WorldMeta) {
        if let Some(n) = meta
            .id
            .0
            .strip_prefix("local-")
            .and_then(|n| n.parse::<u64>().ok())
        {
            self.created = self.created.max(n);
        }
        self.worlds
            .entry(meta.id.clone())
            .or_insert_with(|| (meta, BTreeMap::new()));
    }

    /// Puts back a chunk read from a backing store.
    pub fn insert_chunk(&mut self, id: &WorldId, chunk: ChunkKey, stored: StoredChunk) {
        if let Some((_, chunks)) = self.worlds.get_mut(id) {
            chunks.insert(key(chunk), stored);
        }
    }

    /// Gives world `old` the id `new` (a local world that went online takes
    /// its server id).
    pub fn remap(&mut self, old: &WorldId, new: WorldId) -> Result<(), StoreError> {
        let (mut meta, chunks) = self
            .worlds
            .remove(old)
            .ok_or_else(|| StoreError::NoWorld(old.clone()))?;
        meta.id = new.clone();
        self.worlds.insert(new, (meta, chunks));
        Ok(())
    }
}

impl WorldStore for MemoryWorldStore {
    fn create_world(
        &mut self,
        seed: u64,
        gen_version: u32,
        kind: WorldKind,
        profile: WorldProfile,
    ) -> Result<WorldId, StoreError> {
        self.check()?;
        self.created += 1;
        let id = WorldId(format!("local-{}", self.created));
        let meta = WorldMeta {
            id: id.clone(),
            seed,
            gen_version,
            kind,
            profile,
        };
        self.worlds.insert(id.clone(), (meta, BTreeMap::new()));
        Ok(id)
    }

    fn world(&mut self, id: &WorldId) -> Result<Option<WorldMeta>, StoreError> {
        self.check()?;
        Ok(self.worlds.get(id).map(|(m, _)| m.clone()))
    }

    fn chunks(&mut self, id: &WorldId) -> Result<Vec<ChunkKey>, StoreError> {
        self.check()?;
        let (_, chunks) = self
            .worlds
            .get(id)
            .ok_or_else(|| StoreError::NoWorld(id.clone()))?;
        Ok(chunks
            .iter()
            .filter(|(_, c)| !c.edits.is_empty() || c.snapshot.is_some())
            .map(|((x, y, z), _)| I64Vec3::new(*x, *y, *z))
            .collect())
    }

    fn append_edits(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        from_seq: u64,
        edits: &[EditRecord],
    ) -> Result<Append, StoreError> {
        self.check()?;
        let kind = self.worlds.get(id).map(|(m, _)| m.kind);
        if kind == Some(WorldKind::Activity) {
            return Err(StoreError::Activity(id.clone()));
        }
        Ok(self.chunk_mut(id, chunk)?.append(from_seq, edits))
    }

    fn edits_since(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        from_seq: u64,
    ) -> Result<Vec<(u64, EditRecord)>, StoreError> {
        self.check()?;
        Ok(self.chunk_mut(id, chunk)?.since(from_seq))
    }

    fn put_snapshot(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        upto_seq: u64,
        bytes: &[u8],
    ) -> Result<(), StoreError> {
        self.check()?;
        self.chunk_mut(id, chunk)?.put_snapshot(upto_seq, bytes)
    }

    fn snapshot(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
    ) -> Result<Option<(u64, Vec<u8>)>, StoreError> {
        self.check()?;
        Ok(self.chunk_mut(id, chunk)?.snapshot.clone())
    }

    fn prune(&mut self, id: &WorldId, chunk: ChunkKey, upto_seq: u64) -> Result<(), StoreError> {
        self.check()?;
        self.chunk_mut(id, chunk)?.prune(upto_seq);
        Ok(())
    }
}

/// A store on disk, one directory per world:
///
/// ```text
/// <dir>/<world id>/world.ron                header (WorldMeta)
/// <dir>/<world id>/<x>_<y>_<z>.log          "FEDL" | format u8 = 1 | base_seq u64 LE | records, 16 B each
/// <dir>/<world id>/<x>_<y>_<z>.<upto>.fchk  the newest snapshot (crate::serial)
/// ```
///
/// Each write goes to a temporary file that is then renamed, so a crash
/// never leaves half a log.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct FileWorldStore {
    /// The directory holding the worlds.
    pub dir: std::path::PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
mod file {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    const MAGIC: &[u8; 4] = b"FEDL";
    const FORMAT: u8 = 1;

    fn io(e: std::io::Error) -> StoreError {
        StoreError::Unavailable(e.to_string())
    }

    fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
        if let Some(d) = path.parent() {
            fs::create_dir_all(d).map_err(io)?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, bytes).map_err(io)?;
        fs::rename(&tmp, path).map_err(io)
    }

    impl FileWorldStore {
        /// A store in `dir`.
        pub fn new(dir: impl Into<PathBuf>) -> Self {
            Self { dir: dir.into() }
        }

        fn world_dir(&self, id: &WorldId) -> PathBuf {
            self.dir.join(&id.0)
        }

        fn log_path(&self, id: &WorldId, c: ChunkKey) -> PathBuf {
            self.world_dir(id)
                .join(format!("{}_{}_{}.log", c.x, c.y, c.z))
        }

        fn read_meta(&self, id: &WorldId) -> Result<Option<WorldMeta>, StoreError> {
            let p = self.world_dir(id).join("world.ron");
            match fs::read_to_string(&p) {
                Ok(t) => ron::from_str(&t)
                    .map(Some)
                    .map_err(|e| StoreError::Corrupt(e.to_string())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(io(e)),
            }
        }

        fn need(&self, id: &WorldId) -> Result<WorldMeta, StoreError> {
            self.read_meta(id)?
                .ok_or_else(|| StoreError::NoWorld(id.clone()))
        }

        fn read_chunk(&self, id: &WorldId, c: ChunkKey) -> Result<StoredChunk, StoreError> {
            let mut out = StoredChunk::default();
            match fs::read(self.log_path(id, c)) {
                Ok(b) => {
                    if b.len() < 13
                        || &b[..4] != MAGIC
                        || b[4] != FORMAT
                        || (b.len() - 13) % RECORD_BYTES != 0
                    {
                        return Err(StoreError::Corrupt(format!("log of chunk {c:?}")));
                    }
                    out.base_seq = u64::from_le_bytes(b[5..13].try_into().expect("8 bytes"));
                    out.edits = b[13..]
                        .as_chunks::<RECORD_BYTES>()
                        .0
                        .iter()
                        .map(|r| EditRecord(*r))
                        .collect();
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(io(e)),
            }
            if let Some((upto, path)) = self.newest_snapshot(id, c)? {
                out.snapshot = Some((upto, fs::read(path).map_err(io)?));
            }
            Ok(out)
        }

        fn snapshot_files(
            &self,
            id: &WorldId,
            c: ChunkKey,
        ) -> Result<Vec<(u64, PathBuf)>, StoreError> {
            let prefix = format!("{}_{}_{}.", c.x, c.y, c.z);
            let mut out = Vec::new();
            let dir = match fs::read_dir(self.world_dir(id)) {
                Ok(d) => d,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
                Err(e) => return Err(io(e)),
            };
            for entry in dir {
                let entry = entry.map_err(io)?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if let Some(rest) = name.strip_prefix(&prefix)
                    && let Some(n) = rest.strip_suffix(".fchk")
                    && let Ok(upto) = n.parse::<u64>()
                {
                    out.push((upto, entry.path()));
                }
            }
            out.sort();
            Ok(out)
        }

        fn newest_snapshot(
            &self,
            id: &WorldId,
            c: ChunkKey,
        ) -> Result<Option<(u64, PathBuf)>, StoreError> {
            Ok(self.snapshot_files(id, c)?.pop())
        }

        fn write_log(
            &self,
            id: &WorldId,
            c: ChunkKey,
            chunk: &StoredChunk,
        ) -> Result<(), StoreError> {
            let mut b = Vec::with_capacity(13 + chunk.edits.len() * RECORD_BYTES);
            b.extend_from_slice(MAGIC);
            b.push(FORMAT);
            b.extend_from_slice(&chunk.base_seq.to_le_bytes());
            for r in &chunk.edits {
                b.extend_from_slice(&r.0);
            }
            write_atomic(&self.log_path(id, c), &b)
        }

        /// Gives world `old` the id `new` (a local world that went online
        /// takes its server id).
        pub fn remap(&mut self, old: &WorldId, new: WorldId) -> Result<(), StoreError> {
            let mut meta = self.need(old)?;
            fs::rename(self.world_dir(old), self.world_dir(&new)).map_err(io)?;
            meta.id = new.clone();
            let text = ron::ser::to_string_pretty(&meta, Default::default())
                .map_err(|e| StoreError::Corrupt(e.to_string()))?;
            write_atomic(&self.world_dir(&new).join("world.ron"), text.as_bytes())
        }
    }

    impl WorldStore for FileWorldStore {
        fn create_world(
            &mut self,
            seed: u64,
            gen_version: u32,
            kind: WorldKind,
            profile: WorldProfile,
        ) -> Result<WorldId, StoreError> {
            fs::create_dir_all(&self.dir).map_err(io)?;
            let mut n = 1u64;
            let id = loop {
                let id = WorldId(format!("local-{n}"));
                if !self.world_dir(&id).exists() {
                    break id;
                }
                n += 1;
            };
            let meta = WorldMeta {
                id: id.clone(),
                seed,
                gen_version,
                kind,
                profile,
            };
            let text = ron::ser::to_string_pretty(&meta, Default::default())
                .map_err(|e| StoreError::Corrupt(e.to_string()))?;
            write_atomic(&self.world_dir(&id).join("world.ron"), text.as_bytes())?;
            Ok(id)
        }

        fn world(&mut self, id: &WorldId) -> Result<Option<WorldMeta>, StoreError> {
            self.read_meta(id)
        }

        fn chunks(&mut self, id: &WorldId) -> Result<Vec<ChunkKey>, StoreError> {
            self.need(id)?;
            let mut out = std::collections::BTreeSet::new();
            for entry in fs::read_dir(self.world_dir(id)).map_err(io)? {
                let name = entry
                    .map_err(io)?
                    .file_name()
                    .to_string_lossy()
                    .into_owned();
                let stem = name.split('.').next().unwrap_or("");
                let parts: Vec<_> = stem
                    .split('_')
                    .filter_map(|p| p.parse::<i64>().ok())
                    .collect();
                if parts.len() == 3 && (name.ends_with(".log") || name.ends_with(".fchk")) {
                    out.insert((parts[0], parts[1], parts[2]));
                }
            }
            let mut keys = Vec::new();
            for (x, y, z) in out {
                let c = I64Vec3::new(x, y, z);
                let s = self.read_chunk(id, c)?;
                if !s.edits.is_empty() || s.snapshot.is_some() {
                    keys.push(c);
                }
            }
            Ok(keys)
        }

        fn append_edits(
            &mut self,
            id: &WorldId,
            chunk: ChunkKey,
            from_seq: u64,
            edits: &[EditRecord],
        ) -> Result<Append, StoreError> {
            let meta = self.need(id)?;
            if !meta.kind.persists() {
                return Err(StoreError::Activity(id.clone()));
            }
            let mut c = self.read_chunk(id, chunk)?;
            let r = c.append(from_seq, edits);
            if matches!(r, Append::Ok { .. }) {
                self.write_log(id, chunk, &c)?;
            }
            Ok(r)
        }

        fn edits_since(
            &mut self,
            id: &WorldId,
            chunk: ChunkKey,
            from_seq: u64,
        ) -> Result<Vec<(u64, EditRecord)>, StoreError> {
            self.need(id)?;
            Ok(self.read_chunk(id, chunk)?.since(from_seq))
        }

        fn put_snapshot(
            &mut self,
            id: &WorldId,
            chunk: ChunkKey,
            upto_seq: u64,
            bytes: &[u8],
        ) -> Result<(), StoreError> {
            self.need(id)?;
            let mut c = self.read_chunk(id, chunk)?;
            c.put_snapshot(upto_seq, bytes)?;
            let path = self.world_dir(id).join(format!(
                "{}_{}_{}.{upto_seq}.fchk",
                chunk.x, chunk.y, chunk.z
            ));
            write_atomic(&path, bytes)?;
            // Only the newest snapshot is kept.
            for (upto, p) in self.snapshot_files(id, chunk)? {
                if upto != upto_seq {
                    fs::remove_file(p).map_err(io)?;
                }
            }
            Ok(())
        }

        fn snapshot(
            &mut self,
            id: &WorldId,
            chunk: ChunkKey,
        ) -> Result<Option<(u64, Vec<u8>)>, StoreError> {
            self.need(id)?;
            Ok(self.read_chunk(id, chunk)?.snapshot)
        }

        fn prune(
            &mut self,
            id: &WorldId,
            chunk: ChunkKey,
            upto_seq: u64,
        ) -> Result<(), StoreError> {
            self.need(id)?;
            let mut c = self.read_chunk(id, chunk)?;
            c.prune(upto_seq);
            self.write_log(id, chunk, &c)
        }
    }
}

/// A saved chunk as a persistent [`crate::WorldData`] builds it: its newest
/// snapshot (or the generator), then its edits since, then this session's.
#[derive(Clone, Debug, Default)]
pub struct SavedChunk {
    /// The snapshot, when there is one.
    pub base: Option<crate::voxel::Chunk>,
    /// Edits after the snapshot, in log order.
    pub edits: Vec<Edit>,
    /// The chunk's next seq in the store.
    pub next_seq: u64,
    /// Session edits (by index into `WorldData::edits`) already in `base`.
    pub folded_session: usize,
    /// Records waiting to be appended, in order.
    pub pending: Vec<EditRecord>,
}

/// A persistent world's save state, held by [`crate::WorldData`].
#[derive(Clone, Debug)]
pub struct SavedWorld {
    /// Its header.
    pub meta: WorldMeta,
    /// Chunks with saved data or pending records, by LOD 0 coordinate.
    pub chunks: BTreeMap<(i64, i64, i64), SavedChunk>,
    /// Ticks since the journal last flushed.
    pub since_flush_s: f32,
}

/// Why a saved world did not open.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum OpenError {
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Saved by a newer terrain generator than this build's.
    #[error(
        "world {id:?} was made with generator version {saved}, this build only has up to {current}: update the game"
    )]
    GenVersion {
        /// The world.
        id: WorldId,
        /// Its generator version.
        saved: u32,
        /// This build's.
        current: u32,
    },
    /// A snapshot or record that does not read back.
    #[error("corrupt save: {0}")]
    Corrupt(String),
}

impl SavedWorld {
    /// A new world's (empty) save state.
    pub fn new(meta: WorldMeta) -> Self {
        Self {
            meta,
            chunks: BTreeMap::new(),
            since_flush_s: 0.0,
        }
    }

    /// Reads world `id` from `store`: every saved chunk's snapshot and its
    /// edits since. A world from an older generator version opens (it keeps
    /// generating as that version); one from a newer version is refused.
    pub fn open(store: &mut dyn WorldStore, id: &WorldId) -> Result<Self, OpenError> {
        let meta = store
            .world(id)?
            .ok_or_else(|| StoreError::NoWorld(id.clone()))?;
        if meta.gen_version > GEN_VERSION {
            return Err(OpenError::GenVersion {
                id: id.clone(),
                saved: meta.gen_version,
                current: GEN_VERSION,
            });
        }
        let mut chunks = BTreeMap::new();
        for c in store.chunks(id)? {
            let snap = store.snapshot(id, c)?;
            let (from, base) = match snap {
                Some((upto, bytes)) => {
                    let (coord, chunk) = crate::serial::decode(&bytes)
                        .map_err(|e| OpenError::Corrupt(format!("{e:?}")))?;
                    if coord != ChunkCoord::new(c.x, c.y, c.z) {
                        return Err(OpenError::Corrupt(format!(
                            "snapshot of {coord:?} stored as {c:?}"
                        )));
                    }
                    (upto + 1, Some(chunk))
                }
                None => (0, None),
            };
            let recs = store.edits_since(id, c, from)?;
            let next_seq = recs.last().map_or(from, |(s, _)| s + 1);
            let edits = recs
                .iter()
                .map(|(_, r)| r.to_edit(c))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| OpenError::Corrupt(e.to_string()))?;
            chunks.insert(
                key(c),
                SavedChunk {
                    base,
                    edits,
                    next_seq,
                    folded_session: 0,
                    pending: Vec::new(),
                },
            );
        }
        Ok(Self {
            meta,
            chunks,
            since_flush_s: 0.0,
        })
    }

    /// Records waiting to be flushed, over every chunk.
    pub fn pending(&self) -> usize {
        self.chunks.values().map(|c| c.pending.len()).sum()
    }

    /// Whether the journal is due to flush (`data/world_saves.ron`).
    pub fn due(&self, rules: &SaveRules) -> bool {
        let n = self.pending();
        n > 0 && (n >= rules.flush_every_edits || self.since_flush_s >= rules.flush_every_s)
    }

    /// Appends every chunk's pending records to `store`. On a conflict it
    /// fetches the other edits, folds them in and tries again. A chunk whose
    /// store call fails keeps its records for the next flush (offline).
    /// Returns the chunks whose foreign edits were folded in (to rebuild),
    /// or the first error after trying every chunk.
    pub fn flush(&mut self, store: &mut dyn WorldStore) -> Result<Vec<ChunkKey>, StoreError> {
        let id = self.meta.id.clone();
        let mut refetched = Vec::new();
        let mut first_err = None;
        for (&(x, y, z), c) in self.chunks.iter_mut() {
            if c.pending.is_empty() {
                continue;
            }
            let k = I64Vec3::new(x, y, z);
            loop {
                match store.append_edits(&id, k, c.next_seq, &c.pending) {
                    Ok(Append::Ok { next_seq }) => {
                        c.next_seq = next_seq;
                        c.pending.clear();
                        break;
                    }
                    Ok(Append::Conflict { .. }) => match store.edits_since(&id, k, c.next_seq) {
                        Ok(others) => {
                            for (s, r) in others {
                                if let Ok(e) = r.to_edit(k) {
                                    c.edits.push(e);
                                }
                                c.next_seq = s + 1;
                            }
                            refetched.push(k);
                        }
                        Err(e) => {
                            first_err.get_or_insert(e);
                            break;
                        }
                    },
                    Err(e) => {
                        first_err.get_or_insert(e);
                        break;
                    }
                }
            }
        }
        if first_err.is_none() {
            self.since_flush_s = 0.0;
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(refetched),
        }
    }
}
