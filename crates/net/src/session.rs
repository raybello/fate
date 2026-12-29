//! Both ends of one connection, without I/O: datagram bytes in, datagram
//! bytes out. The transport (FATE-55) moves the bytes; the activity server
//! (FATE-56) and the client (FATE-57) call these.
//!
//! - [`ServerConn`]: one per client on the server. Builds that client's
//!   snapshots with the priority accumulator, keeps the last
//!   `baseline_ring` it sent, learns from acks which the client holds, and
//!   queues the client's inputs by tick.
//! - [`ClientConn`]: the client's end. Decodes snapshot parts against the
//!   baselines it holds, and sends inputs whose headers ack what arrived.

use fate_core::InputFrame;

use crate::DecodeError;
use crate::ack::AckTracker;
use crate::bits::{BitReader, BitWriter, golomb_bits};
use crate::config::NetConfig;
use crate::entity::{NetEntity, NetId, write_record};
use crate::messages::{
    DatagramHeader, DatagramKind, Input, NetMessage, OwnVehicleState, Ping, TimeSync,
};
use crate::snapshot::{HEAD_BITS, ID_K, Snapshot, View, find};

/// Seqs remembered for mapping an ack back to a snapshot part.
const SEQ_SLOTS: usize = 256;

/// Who a snapshot is for: where they are and what must always be sent.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Observer {
    /// The client's position (its vehicle's), mm.
    pub pos_mm: [i64; 3],
    /// Its own vehicle: always in the snapshot, at full detail.
    pub own: Option<NetId>,
    /// Its current target: always in the snapshot.
    pub target: Option<NetId>,
}

#[derive(Clone, Debug, Default)]
struct SentView {
    tick: u32,
    view: View,
    parts: u8,
    acked: u8,
}

/// What a snapshot build sent, for stats and tests.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildStats {
    /// Datagrams written.
    pub datagrams: usize,
    /// Bytes written, headers included.
    pub bytes: usize,
    /// Records sent.
    pub sent: usize,
    /// Changed records that did not fit and wait for the next snapshot.
    pub deferred: usize,
    /// Ids removed.
    pub removed: usize,
    /// The baseline used, if any.
    pub baseline_tick: Option<u32>,
}

/// A client's inputs by tick, on the server.
#[derive(Clone, Debug)]
pub struct InputQueue {
    slots: Vec<Option<(u32, InputFrame)>>,
    last: InputFrame,
    started: bool,
    /// Ticks, after the first input arrived, for which none had (the last
    /// one was repeated).
    pub missing: u32,
}

impl Default for InputQueue {
    fn default() -> Self {
        Self {
            slots: vec![None; 128],
            last: InputFrame::default(),
            started: false,
            missing: 0,
        }
    }
}

impl InputQueue {
    /// Stores the frames of one input packet (duplicates are harmless).
    pub fn push(&mut self, m: &Input) {
        self.started |= !m.frames.is_empty();
        for (i, f) in m.frames.iter().enumerate() {
            let t = m.first_tick.wrapping_add(i as u32);
            let n = self.slots.len();
            self.slots[t as usize % n] = Some((t, *f));
        }
    }

    /// The input for `tick`: the client's, or its last one repeated when it
    /// has not arrived (spec 07b §3).
    pub fn take(&mut self, tick: u32) -> InputFrame {
        let n = self.slots.len();
        match self.slots[tick as usize % n] {
            Some((t, f)) if t == tick => {
                self.last = f;
                f
            }
            _ => {
                self.missing += u32::from(self.started);
                self.last
            }
        }
    }
}

/// What a client datagram held.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerIncoming {
    /// Inputs (already queued in [`ServerConn::inputs`]).
    Input(Input),
    /// A clock probe: answer with [`ServerConn::write_time_sync`].
    Ping(Ping),
}

/// The server's end of one client connection.
#[derive(Clone, Debug)]
pub struct ServerConn {
    ack: AckTracker,
    sent: Vec<Option<(u16, u32, u8)>>,
    views: Vec<SentView>,
    prio: Vec<(NetId, f32)>,
    prio_next: Vec<(NetId, f32)>,
    last_build: Option<u32>,
    cand: Vec<(f32, NetEntity, bool)>,
    part_of: Vec<u8>,
    order: Vec<usize>,
    removed: Vec<NetId>,
    spare: View,
    /// The client's inputs.
    pub inputs: InputQueue,
}

impl ServerConn {
    /// A fresh connection.
    pub fn new(cfg: &NetConfig) -> Self {
        Self {
            ack: AckTracker::default(),
            sent: vec![None; SEQ_SLOTS],
            views: Vec::with_capacity(cfg.baseline_ring + 1),
            prio: Vec::new(),
            prio_next: Vec::new(),
            last_build: None,
            cand: Vec::new(),
            part_of: Vec::new(),
            order: Vec::new(),
            removed: Vec::new(),
            spare: Vec::new(),
            inputs: InputQueue::default(),
        }
    }

    fn header(&mut self, kind: DatagramKind) -> DatagramHeader {
        next_header(&mut self.ack, kind)
    }

    /// The newest snapshot the client is known to hold whole, if recent.
    fn baseline(&self, tick: u32, cfg: &NetConfig) -> Option<usize> {
        self.views
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                v.acked.count_ones() == u32::from(v.parts)
                    && tick.wrapping_sub(v.tick) <= cfg.full_after_ticks
                    && v.tick != tick
            })
            .max_by_key(|(_, v)| v.tick)
            .map(|(i, _)| i)
    }

    /// Builds this client's snapshot for `tick` from the server's records
    /// (`world`, ascending by id, quantised at full detail) and appends its
    /// datagrams to `out`.
    pub fn write_snapshot(
        &mut self,
        tick: u32,
        world: &[NetEntity],
        obs: &Observer,
        cfg: &NetConfig,
        out: &mut Vec<Vec<u8>>,
    ) -> BuildStats {
        let base_i = self.baseline(tick, cfg);
        let base_tick = base_i.map(|i| self.views[i].tick);
        let dt = self.last_build.map_or(cfg.snapshot_every_ticks, |t| {
            tick.wrapping_sub(t).clamp(1, 600)
        }) as f32;
        self.last_build = Some(tick);
        let views = &self.views;
        let base: &[NetEntity] = base_i.map_or(&[], |i| &views[i].view);

        // Interest, detail and priority.
        self.cand.clear();
        self.prio_next.clear();
        let mut pi = 0;
        let pr = &cfg.priority;
        for e in world {
            let forced = obs.own == Some(e.id) || obs.target == Some(e.id);
            let d = e.distance_m(obs.pos_mm);
            if d > cfg.interest_m && !forced {
                continue;
            }
            while pi < self.prio.len() && self.prio[pi].0 < e.id {
                pi += 1;
            }
            let acc = match self.prio.get(pi) {
                Some(&(id, a)) if id == e.id => a,
                _ => 0.0,
            };
            let detail = if obs.own == Some(e.id) {
                NetConfig::FULL
            } else {
                cfg.detail_for(d)
            };
            let b = find(base, e.id);
            let p = e.prepare(cfg, detail, b);
            // A low-rate level (tier 3) sends a known entity on one snapshot
            // in `every`, staggered by id; its priority keeps growing.
            let every = cfg.detail[usize::from(detail)].every_snapshots.max(1);
            if every > 1
                && b.is_some()
                && !forced
                && !(tick / cfg.snapshot_every_ticks.max(1) + e.id.0).is_multiple_of(every)
            {
                self.prio_next.push((e.id, acc));
                continue;
            }
            if b == Some(&p) {
                // Nothing to send: the client holds it already.
                self.prio_next.push((e.id, 0.0));
                continue;
            }
            let acc = acc
                + e.kind.weight(cfg) / (1.0 + d / pr.distance_m)
                    * (1.0 + e.speed(cfg) / pr.speed_ms)
                    * dt;
            self.prio_next.push((e.id, acc));
            let key = if forced { f32::INFINITY } else { acc };
            self.cand.push((key, p, false));
        }

        let max_parts = if base_tick.is_some() {
            1
        } else {
            cfg.burst_datagrams.min(4) as usize
        };
        let part_bits = cfg.datagram_bytes * 8 - DatagramHeader::BYTES * 8 - HEAD_BITS - 1;

        // Removed: in the baseline, out of interest now. At most half of the
        // first part; the rest wait.
        self.removed.clear();
        let mut removed_bits = 0usize;
        {
            let mut wi = 0;
            let kept = &self.prio_next;
            let mut prev: Option<u32> = None;
            for b in base {
                while wi < kept.len() && kept[wi].0 < b.id {
                    wi += 1;
                }
                if kept.get(wi).is_some_and(|k| k.0 == b.id) {
                    continue;
                }
                let cost = golomb_bits(prev.map_or(b.id.0, |p| b.id.0 - p - 1), ID_K) as usize;
                if removed_bits + cost + 64 > part_bits / 2 {
                    break;
                }
                removed_bits += cost;
                self.removed.push(b.id);
                prev = Some(b.id.0);
            }
            removed_bits += golomb_bits(self.removed.len() as u32, 0) as usize;
        }

        // Pack by priority: fill the open part, then open the next.
        self.cand
            .sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
        let mut left = [part_bits; 4];
        left[0] -= removed_bits;
        self.part_of.clear();
        let mut scratch = [0u8; 512];
        let mut stats = BuildStats {
            removed: self.removed.len(),
            baseline_tick: base_tick,
            ..Default::default()
        };
        let mut open = 0usize;
        for (_, p, sent) in self.cand.iter_mut() {
            let mut w = BitWriter::new(&mut scratch);
            let b = find(base, p.id);
            let blank = NetEntity {
                id: p.id,
                kind: p.kind,
                ..Default::default()
            };
            write_record(&mut w, p, b.unwrap_or(&blank), b.is_none(), cfg);
            // An id gap is never more than the id itself.
            let cost = w.bits() + 1 + golomb_bits(p.id.0, ID_K) as usize;
            let placed = if cost <= left[open] {
                Some(open)
            } else if open + 1 < max_parts && cost <= left[open + 1] {
                open += 1;
                Some(open)
            } else {
                None
            };
            match placed {
                Some(k) => {
                    left[k] -= cost;
                    *sent = true;
                    self.part_of.push(k as u8);
                    stats.sent += 1;
                }
                None => {
                    self.part_of.push(u8::MAX);
                    stats.deferred += 1;
                }
            }
        }
        let parts = open + 1;

        // Write each part, ascending by id.
        self.order.clear();
        self.order
            .extend((0..self.cand.len()).filter(|&i| self.cand[i].2));
        let cand = &self.cand;
        self.order.sort_by_key(|&i| cand[i].1.id);
        for part in 0..parts {
            let mut buf = vec![0u8; cfg.datagram_bytes];
            let h = next_header(&mut self.ack, DatagramKind::Snapshot);
            h.write(&mut buf);
            let snap = Snapshot {
                tick,
                baseline_tick: base_tick,
                part: part as u8,
                parts: parts as u8,
                ..Default::default()
            };
            let n = {
                let mut w = BitWriter::new(&mut buf[DatagramHeader::BYTES..]);
                snap.write_head(&mut w);
                Snapshot::write_removed(if part == 0 { &self.removed } else { &[] }, &mut w);
                let mut prev = None;
                for &i in &self.order {
                    if usize::from(self.part_of[i]) != part {
                        continue;
                    }
                    let e = &self.cand[i].1;
                    Snapshot::write_entity(&mut w, prev, e, base, cfg);
                    prev = Some(e.id);
                }
                w.write_bool(false);
                w.finish()
                    .expect("the packer keeps each part within the datagram")
            };
            buf.truncate(DatagramHeader::BYTES + n);
            self.sent[usize::from(h.seq) % SEQ_SLOTS] = Some((h.seq, tick, part as u8));
            stats.bytes += buf.len();
            out.push(buf);
        }
        stats.datagrams = parts;

        // The view the client will hold once every part arrives: the
        // baseline less the removed, plus what was sent.
        let mut view = std::mem::take(&mut self.spare);
        view.clear();
        let removed = &self.removed;
        view.extend(
            base.iter()
                .filter(|e| removed.binary_search(&e.id).is_err()),
        );
        for &i in &self.order {
            let e = self.cand[i].1;
            match view.binary_search_by_key(&e.id, |x| x.id) {
                Ok(j) => view[j] = e,
                Err(j) => view.insert(j, e),
            }
            // A sent record starts its accumulator again.
            if let Ok(j) = self.prio_next.binary_search_by_key(&e.id, |x| x.0) {
                self.prio_next[j].1 = 0.0;
            }
        }
        std::mem::swap(&mut self.prio, &mut self.prio_next);
        self.views.push(SentView {
            tick,
            view,
            parts: parts as u8,
            acked: 0,
        });
        if self.views.len() > cfg.baseline_ring {
            let oldest = (0..self.views.len())
                .min_by_key(|&i| self.views[i].tick)
                .expect("ring is not empty");
            self.spare = self.views.swap_remove(oldest).view;
        }
        stats
    }

    /// Writes the own-vehicle state datagram.
    pub fn write_own_state(&mut self, m: &OwnVehicleState, cfg: &NetConfig) -> Vec<u8> {
        let h = self.header(DatagramKind::OwnVehicleState);
        write_datagram(h, m, cfg)
    }

    /// Writes a TimeSync datagram.
    pub fn write_time_sync(&mut self, m: &TimeSync, cfg: &NetConfig) -> Vec<u8> {
        let h = self.header(DatagramKind::TimeSync);
        write_datagram(h, m, cfg)
    }

    /// Takes in one datagram from the client.
    pub fn receive(
        &mut self,
        bytes: &[u8],
        cfg: &NetConfig,
    ) -> Result<ServerIncoming, DecodeError> {
        let h = DatagramHeader::read(bytes)?;
        let mut r = BitReader::new(&bytes[DatagramHeader::BYTES..]);
        let msg = match h.kind {
            DatagramKind::Input => {
                let m = Input::read(&mut r, None, cfg)?;
                self.inputs.push(&m);
                ServerIncoming::Input(m)
            }
            DatagramKind::Ping => ServerIncoming::Ping(Ping::read(&mut r, None, cfg)?),
            _ => return Err(DecodeError::Invalid("server-bound kind")),
        };
        self.ack.on_receive(h.seq);
        let (sent, views) = (&mut self.sent, &mut self.views);
        self.ack.on_acks(h.ack, h.ack_bits, |seq| {
            if let Some((s, tick, part)) = sent[usize::from(seq) % SEQ_SLOTS]
                && s == seq
            {
                sent[usize::from(seq) % SEQ_SLOTS] = None;
                if let Some(v) = views.iter_mut().find(|v| v.tick == tick) {
                    v.acked |= 1 << part;
                }
            }
        });
        Ok(msg)
    }

    /// The tick of the newest snapshot the client holds whole.
    pub fn acked_tick(&self) -> Option<u32> {
        self.views
            .iter()
            .filter(|v| v.acked.count_ones() == u32::from(v.parts))
            .map(|v| v.tick)
            .max()
    }

    /// What this end sent at `tick` as the client will hold it (tests).
    pub fn sent_view(&self, tick: u32) -> Option<&View> {
        self.views.iter().find(|v| v.tick == tick).map(|v| &v.view)
    }
}

fn next_header(ack: &mut AckTracker, kind: DatagramKind) -> DatagramHeader {
    let (a, ack_bits) = ack.ack_fields();
    DatagramHeader {
        kind,
        seq: ack.next_seq(),
        ack: a,
        ack_bits,
    }
}

fn write_datagram<M: NetMessage>(h: DatagramHeader, m: &M, cfg: &NetConfig) -> Vec<u8> {
    let mut buf = vec![0u8; 64 * 1024];
    h.write(&mut buf);
    let n = {
        let mut w = BitWriter::new(&mut buf[DatagramHeader::BYTES..]);
        m.write(&mut w, None, cfg);
        w.bytes()
    };
    buf.truncate(DatagramHeader::BYTES + n);
    buf
}

#[derive(Clone, Debug, Default)]
struct HeldView {
    tick: u32,
    view: View,
    parts: u8,
    got: u8,
}

/// What a server datagram held.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientIncoming {
    /// A snapshot part for this tick was applied.
    Snapshot {
        /// Its tick.
        tick: u32,
        /// Every part of that tick has arrived.
        complete: bool,
    },
    /// Your own vehicle's state.
    OwnVehicleState(OwnVehicleState),
    /// The server clock.
    TimeSync(TimeSync),
}

/// The client's end of the connection.
#[derive(Clone, Debug)]
pub struct ClientConn {
    ack: AckTracker,
    views: Vec<HeldView>,
    ring: usize,
    fresh: Vec<NetEntity>,
}

impl ClientConn {
    /// A fresh connection.
    pub fn new(cfg: &NetConfig) -> Self {
        Self {
            ack: AckTracker::default(),
            views: Vec::new(),
            fresh: Vec::new(),
            // Hold a little more than the server's ring, so its baseline is
            // always here.
            ring: cfg.baseline_ring + 4,
        }
    }

    fn header(&mut self, kind: DatagramKind) -> DatagramHeader {
        let (ack, ack_bits) = self.ack.ack_fields();
        DatagramHeader {
            kind,
            seq: self.ack.next_seq(),
            ack,
            ack_bits,
        }
    }

    /// Writes an input datagram; its header acks what has arrived.
    pub fn write_input(&mut self, m: &Input, cfg: &NetConfig) -> Vec<u8> {
        let h = self.header(DatagramKind::Input);
        write_datagram(h, m, cfg)
    }

    /// Writes a ping datagram.
    pub fn write_ping(&mut self, m: &Ping, cfg: &NetConfig) -> Vec<u8> {
        let h = self.header(DatagramKind::Ping);
        write_datagram(h, m, cfg)
    }

    /// Takes in one datagram from the server. A snapshot part whose
    /// baseline this end no longer holds is refused (and not acked, so the
    /// server stops using that baseline).
    pub fn receive(
        &mut self,
        bytes: &[u8],
        cfg: &NetConfig,
    ) -> Result<ClientIncoming, DecodeError> {
        let h = DatagramHeader::read(bytes)?;
        let body = &bytes[DatagramHeader::BYTES..];
        let msg = match h.kind {
            DatagramKind::Snapshot => {
                let head = Snapshot::read_head(&mut BitReader::new(body))?;
                let base: &[NetEntity] = match head.baseline_tick {
                    None => &[],
                    Some(bt) => self
                        .views
                        .iter()
                        .find(|v| v.tick == bt && v.got.count_ones() == u32::from(v.parts))
                        .map(|v| v.view.as_slice())
                        .ok_or(DecodeError::MissingBaseline(bt))?,
                };
                let snap = Snapshot::read_with_view(&mut BitReader::new(body), base, cfg)?;
                let base_copy: Option<View> = if self.views.iter().any(|v| v.tick == snap.tick) {
                    None
                } else {
                    Some(base.to_vec())
                };
                let held = match self.views.iter_mut().position(|v| v.tick == snap.tick) {
                    Some(i) => &mut self.views[i],
                    None => {
                        if self.views.len() >= self.ring {
                            let oldest = (0..self.views.len())
                                .min_by_key(|&i| self.views[i].tick)
                                .expect("ring is not empty");
                            self.views.swap_remove(oldest);
                        }
                        self.views.push(HeldView {
                            tick: snap.tick,
                            view: base_copy.unwrap_or_default(),
                            parts: snap.parts,
                            got: 0,
                        });
                        self.views.last_mut().expect("just pushed")
                    }
                };
                if held.parts != snap.parts {
                    return Err(DecodeError::Invalid("part count changed"));
                }
                self.fresh.clear();
                if held.got & (1 << snap.part) == 0 {
                    snap.apply(&mut held.view);
                    held.got |= 1 << snap.part;
                    self.fresh.extend_from_slice(&snap.entities);
                }
                ClientIncoming::Snapshot {
                    tick: snap.tick,
                    complete: held.got.count_ones() == u32::from(held.parts),
                }
            }
            DatagramKind::OwnVehicleState => ClientIncoming::OwnVehicleState(
                OwnVehicleState::read(&mut BitReader::new(body), None, cfg)?,
            ),
            DatagramKind::TimeSync => {
                ClientIncoming::TimeSync(TimeSync::read(&mut BitReader::new(body), None, cfg)?)
            }
            _ => return Err(DecodeError::Invalid("client-bound kind")),
        };
        self.ack.on_receive(h.seq);
        self.ack.on_acks(h.ack, h.ack_bits, |_| {});
        Ok(msg)
    }

    /// The newest view this end holds whole, and its tick.
    pub fn latest(&self) -> Option<(u32, &View)> {
        self.views
            .iter()
            .filter(|v| v.got.count_ones() == u32::from(v.parts))
            .max_by_key(|v| v.tick)
            .map(|v| (v.tick, &v.view))
    }

    /// The records the last snapshot part carried (empty for a duplicate).
    /// These are as new as its tick; a view also holds records copied from
    /// an older baseline, so interpolation samples only these (FATE-58).
    pub fn fresh(&self) -> &[NetEntity] {
        &self.fresh
    }

    /// The view at `tick`, whole or not.
    pub fn view(&self, tick: u32) -> Option<&View> {
        self.views.iter().find(|v| v.tick == tick).map(|v| &v.view)
    }
}
