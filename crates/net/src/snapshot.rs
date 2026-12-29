//! `S2C::Snapshot` (spec 07b §1): one datagram's group of entity records,
//! delta-encoded against a snapshot the client has acked.
//!
//! A big snapshot is split into up to `burst_datagrams` parts. Each part is
//! decodable on its own: it names the tick, the baseline and which part it
//! is, and carries a disjoint group of entities.
//!
//! Layout after the 9-byte header:
//!
//! | Field | Bits |
//! | --- | --- |
//! | tick | 32 |
//! | has baseline | 1 |
//! | baseline age (tick − baseline tick), if any | 16 |
//! | part, parts − 1 | 2 + 2 |
//! | removed count | Exp-Golomb k=0 |
//! | removed ids, ascending: first id, then gap − 1 | Exp-Golomb k=2 each |
//! | per entity: 1, then id gap − 1, then the record | 1 + Exp-Golomb k=2 + record |
//! | end | 1 (a 0) |

use crate::DecodeError;
use crate::bits::{BitReader, BitWriter};
use crate::config::NetConfig;
use crate::entity::{NetEntity, NetId, read_record, write_record};
use crate::messages::NetMessage;

/// Golomb order of entity id gaps.
pub const ID_K: u32 = 2;

/// One part of a snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Server tick.
    pub tick: u32,
    /// The acked snapshot this one is a delta against (`None`: full).
    pub baseline_tick: Option<u32>,
    /// Which part this is.
    pub part: u8,
    /// How many parts the snapshot has (1 to 4).
    pub parts: u8,
    /// Entities the client should drop, ascending.
    pub removed: Vec<NetId>,
    /// This part's records, ascending by id, each as the client will hold
    /// it after decoding.
    pub entities: Vec<NetEntity>,
}

/// A client's copy of the world at one tick: every record it holds,
/// ascending by id. Both ends keep these as baselines.
pub type View = Vec<NetEntity>;

/// The record for `id` in a view.
pub fn find(view: &[NetEntity], id: NetId) -> Option<&NetEntity> {
    view.binary_search_by_key(&id, |e| e.id)
        .ok()
        .map(|i| &view[i])
}

/// Bits of the snapshot fields before the removed list.
pub const HEAD_BITS: usize = 32 + 1 + 16 + 4;

impl Snapshot {
    /// Writes the fixed head.
    pub(crate) fn write_head(&self, w: &mut BitWriter) {
        w.write_bits(self.tick, 32);
        w.write_bool(self.baseline_tick.is_some());
        if let Some(b) = self.baseline_tick {
            w.write_bits(self.tick.wrapping_sub(b).min(0xFFFF), 16);
        }
        w.write_bits(u32::from(self.part), 2);
        w.write_bits(u32::from(self.parts.max(1)) - 1, 2);
    }

    /// Writes the removed list.
    pub(crate) fn write_removed(removed: &[NetId], w: &mut BitWriter) {
        w.write_golomb(removed.len() as u32, 0);
        let mut prev: Option<u32> = None;
        for id in removed {
            let gap = match prev {
                None => id.0,
                Some(p) => id.0 - p - 1,
            };
            w.write_golomb(gap, ID_K);
            prev = Some(id.0);
        }
    }

    /// Writes one record with its continuation bit and id gap.
    pub(crate) fn write_entity(
        w: &mut BitWriter,
        prev: Option<NetId>,
        e: &NetEntity,
        base: &[NetEntity],
        cfg: &NetConfig,
    ) {
        w.write_bool(true);
        let gap = match prev {
            None => e.id.0,
            Some(p) => e.id.0 - p.0 - 1,
        };
        w.write_golomb(gap, ID_K);
        match find(base, e.id) {
            Some(b) => write_record(w, e, b, false, cfg),
            None => {
                let blank = NetEntity {
                    id: e.id,
                    kind: e.kind,
                    ..Default::default()
                };
                write_record(w, e, &blank, true, cfg);
            }
        }
    }

    /// Reads a part. `base` must be the view at `baseline_tick` (the
    /// caller looks it up from the head, see [`Snapshot::read_head`]).
    pub fn read_with_view(
        r: &mut BitReader,
        base: &[NetEntity],
        cfg: &NetConfig,
    ) -> Result<Self, DecodeError> {
        let mut s = Self::read_head(r)?;
        let n = r.read_golomb(0)?;
        if n as usize > r.bits_left() / 3 {
            return Err(DecodeError::Invalid("removed count"));
        }
        let mut prev: Option<u32> = None;
        for _ in 0..n {
            let gap = r.read_golomb(ID_K)?;
            let id = match prev {
                None => gap,
                Some(p) => p
                    .checked_add(gap)
                    .and_then(|v| v.checked_add(1))
                    .ok_or(DecodeError::Invalid("id overflow"))?,
            };
            s.removed.push(NetId(id));
            prev = Some(id);
        }
        let mut prev: Option<u32> = None;
        while r.read_bool()? {
            let gap = r.read_golomb(ID_K)?;
            let id = match prev {
                None => gap,
                Some(p) => p
                    .checked_add(gap)
                    .and_then(|v| v.checked_add(1))
                    .ok_or(DecodeError::Invalid("id overflow"))?,
            };
            let e = read_record(r, NetId(id), find(base, NetId(id)), cfg)?;
            s.entities.push(e);
            prev = Some(id);
        }
        Ok(s)
    }

    /// Reads only the head: the tick, the baseline and the part. Use it to
    /// find the baseline view, then read the whole part from the start
    /// with [`Snapshot::read_with_view`].
    pub fn read_head(r: &mut BitReader) -> Result<Self, DecodeError> {
        let tick = r.read_bits(32)?;
        let baseline_tick = if r.read_bool()? {
            let age = r.read_bits(16)?;
            if age == 0 {
                return Err(DecodeError::Invalid("baseline age 0"));
            }
            Some(tick.wrapping_sub(age))
        } else {
            None
        };
        let part = r.read_bits(2)? as u8;
        let parts = r.read_bits(2)? as u8 + 1;
        if part >= parts {
            return Err(DecodeError::Invalid("part index"));
        }
        Ok(Self {
            tick,
            baseline_tick,
            part,
            parts,
            ..Default::default()
        })
    }

    /// Applies this part to a view: drops the removed ids and puts in the
    /// records.
    pub fn apply(&self, view: &mut View) {
        view.retain(|e| self.removed.binary_search(&e.id).is_err());
        for e in &self.entities {
            match view.binary_search_by_key(&e.id, |x| x.id) {
                Ok(i) => view[i] = *e,
                Err(i) => view.insert(i, *e),
            }
        }
    }
}

impl NetMessage for Snapshot {
    /// `base` is the baseline view, as a snapshot whose `entities` are the
    /// whole view.
    fn write(&self, w: &mut BitWriter, base: Option<&Self>, cfg: &NetConfig) {
        let view: &[NetEntity] = base.map_or(&[], |b| &b.entities);
        self.write_head(w);
        Self::write_removed(&self.removed, w);
        let mut prev = None;
        for e in &self.entities {
            Self::write_entity(w, prev, e, view, cfg);
            prev = Some(e.id);
        }
        w.write_bool(false);
    }

    fn read(r: &mut BitReader, base: Option<&Self>, cfg: &NetConfig) -> Result<Self, DecodeError> {
        let view: &[NetEntity] = base.map_or(&[], |b| &b.entities);
        Self::read_with_view(r, view, cfg)
    }
}
