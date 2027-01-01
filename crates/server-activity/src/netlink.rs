//! The activity server's link over the real network (FATE-55, FATE-57): a
//! [`Link`] on `fate_transport::native::Server` (WebTransport, with the
//! WebSocket fallback) that speaks the fate-net protocol.
//!
//! - **Joins**: the client's first control event is `Join`, and only the
//!   first counts. A version or build mismatch is kicked here, and so is a
//!   join token the [`Door`] turns away (FATE-60); otherwise the server hears
//!   [`LinkEvent::Join`]. With no door, for development, any bytes are good
//!   and name the player.
//! - **Vehicles**: the vehicles players brought go to every client in order,
//!   before anything else about them ([`Event::Loadout`]).
//! - **Inputs**: each `Input` datagram becomes an [`InputPacket`] with the
//!   client's view tick and the link's RTT (lag compensation, FATE-59).
//!   Pings are answered with `TimeSync` at once.
//! - **Snapshots**: the simulation thread only hands a [`Snapshot`] to the
//!   job pool. There it is quantised once, then each player's `ServerConn`
//!   writes theirs in a job of its own (priority, detail by distance, deltas
//!   against what it acked). Every fourth tick each player also gets its own
//!   vehicle's chassis, exact (`OwnVehicleState`), and the match phase goes
//!   reliably when it changes (`MatchPhase`), as does the activity's HUD
//!   record (`ActivityState`, FATE-63), which also goes again to a client
//!   that falls back to a full snapshot.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fate_core::WorldPos;
use fate_core::jobs::JobPool;
use fate_game::replicate::{Detail, Replica};
use fate_net::NetConfig;
use fate_net::activity::ActivityState;
use fate_net::entity::{EntityKind, EntityState, NetEntity, NetId, WheelState};
use fate_net::events::{Event, KickReason, check_join};
use fate_net::messages::{BodyState, OwnVehicleState, TimeSync};
use fate_net::session::{Observer, ServerConn, ServerIncoming};
use fate_transport::Incoming;
use fate_transport::native::{Outbox, Server, ServerEvent, ServerOptions};

use crate::door::Door;
use crate::link::{ConnId, InputPacket, Link, LinkEvent, Reply, SlotLoadout, Snapshot, Traffic};
use crate::session::{Pass, Refusal};

/// Datagrams kept for a connection whose snapshot is still being written.
/// More are lost, as on the network.
const MAX_WAITING: usize = 64;

struct Conn {
    /// Shared with its snapshot job while that runs. The simulation thread
    /// uses it only when it is the sole owner, so it never waits for a job.
    net: Arc<Mutex<ServerConn>>,
    outbox: Outbox,
    /// What arrived while a job had `net`.
    waiting: Vec<Vec<u8>>,
    /// It has sent its `Join`.
    asked: bool,
    slot: Option<usize>,
    /// Accepted, waiting for a snapshot to name its vehicle.
    pending: Option<crate::session::Joined>,
    phase_sent: Option<(u32, Option<u32>)>,
    /// The own chassis's velocity in the last snapshot, to spot a hit
    /// from outside (`NetConfig::own_state_due`).
    own_vel: Option<fate_core::Vec3>,
    /// Joined after the match started, and still waiting for the world.
    needs_world: bool,
    /// How many of the snapshot's loadouts it has been sent.
    loadouts: usize,
    /// For its player, once it is in.
    notice: Option<String>,
    /// The activity record generation this client holds (0: none).
    activity_sent: u64,
    /// The last snapshot this client got was full.
    was_full: Arc<AtomicBool>,
    /// A snapshot job has just sent a full snapshot after a delta one.
    full_sent: Arc<AtomicBool>,
}

impl Conn {
    /// Its protocol state, unless a snapshot job has it.
    fn net(&mut self) -> Option<&mut ServerConn> {
        let net = Arc::get_mut(&mut self.net)?;
        Some(net.get_mut().unwrap_or_else(PoisonError::into_inner))
    }
}

/// One player's part of a snapshot.
struct SnapshotJob {
    net: Arc<Mutex<ServerConn>>,
    outbox: Outbox,
    slot: usize,
    was_full: Arc<AtomicBool>,
    full_sent: Arc<AtomicBool>,
    /// Their own vehicle's state goes with this snapshot.
    own_due: bool,
}

impl SnapshotJob {
    /// Writes and sends the snapshot, and their own vehicle's state when it
    /// is due. `world` is `snap` as protocol records, in the same order.
    fn run(self, snap: &Snapshot, world: &[NetEntity], cfg: &NetConfig) {
        let mut net = self.net.lock().unwrap_or_else(PoisonError::into_inner);
        let own = snap
            .replicas
            .iter()
            .position(|r| driver(r) == Some(self.slot));
        let obs = own.map_or_else(Observer::default, |i| Observer {
            pos_mm: world[i].pos_mm,
            own: Some(world[i].id),
            target: None,
        });
        let mut out = Vec::new();
        let built = net.write_snapshot(snap.tick, world, &obs, cfg, &mut out);
        let full = built.baseline_tick.is_none();
        if full && !self.was_full.swap(full, Ordering::Relaxed) {
            self.full_sent.store(true, Ordering::Relaxed);
        } else if !full {
            self.was_full.store(false, Ordering::Relaxed);
        }
        if let Some(i) = own
            && self.own_due
        {
            out.push(net.write_own_state(&own_state(snap.tick, &snap.replicas[i]), cfg));
        }
        for d in out {
            self.outbox.send_datagram(d);
        }
    }
}

/// The chunk an object is in, as the protocol has it.
fn chunk(m: &fate_game::replicate::Motion) -> [i16; 3] {
    let c = m.pos.chunk;
    [c.x as i16, c.y as i16, c.z as i16]
}

/// The exact chassis of the vehicle `r`.
fn own_state(tick: u32, r: &Replica) -> OwnVehicleState {
    let m = &r.motion;
    OwnVehicleState {
        tick,
        id: NetId(r.id.0),
        chunk: chunk(m),
        bodies: vec![BodyState {
            local: m.pos.local.to_array(),
            rot: m.rot.to_array(),
            lin_vel: m.lin_vel.to_array(),
            ang_vel: m.ang_vel.to_array(),
        }],
        aux: Vec::new(),
    }
}

/// The largest piece of a world capture in one reliable event.
const WORLD_PIECE: usize = 48 * 1024;

/// The server's end of the network.
pub struct NetLink {
    server: Server,
    cfg: Arc<NetConfig>,
    door: Option<Door>,
    conns: BTreeMap<u64, Conn>,
    tick: u32,
    started: std::time::Instant,
    skipped: u64,
    /// A test clock, µs: when set, the server's time in `TimeSync` comes
    /// from it rather than the wall, so a test can run in simulated time.
    pub clock: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    /// The latest activity record and its generation.
    activity_state: (Arc<ActivityState>, u64),
    /// The activity's config id, for `JoinAccepted`.
    pub activity: String,
    /// The world seed, for `JoinAccepted`.
    pub seed: u64,
    /// Each vehicle's parts as last sent: (attached, health share).
    parts: BTreeMap<u32, Vec<(bool, f32)>>,
    /// How many of the snapshot's loadouts `parts` knows of.
    loadouts: usize,
}

impl NetLink {
    /// Listens for WebTransport on `wt` and the WebSocket fallback on `ws`.
    /// Anyone may join until [`Self::set_door`].
    pub fn listen(
        wt: SocketAddr,
        ws: Option<SocketAddr>,
        identity: Option<fate_transport::native::Identity>,
    ) -> std::io::Result<Self> {
        let server = Server::start(ServerOptions {
            wt_addr: wt,
            ws_addr: ws,
            identity,
        })?;
        Ok(Self {
            server,
            cfg: Arc::new(NetConfig::builtin()),
            door: None,
            conns: BTreeMap::new(),
            tick: 0,
            started: std::time::Instant::now(),
            skipped: 0,
            clock: None,
            activity_state: (Arc::default(), 0),
            activity: String::new(),
            seed: 0,
            parts: BTreeMap::new(),
            loadouts: 0,
        })
    }

    /// Lets in only players whose join token `door` accepts.
    pub fn set_door(&mut self, door: Door) {
        self.door = Some(door);
    }

    /// Says goodbye to every client and stops, so that they need not wait for
    /// a timeout. Blocks for at most a second.
    pub fn close(self, reason: &str) {
        for id in self.conns.keys() {
            self.server.kick(*id, reason);
        }
        let start = std::time::Instant::now();
        while self.server.connections() > 0 && start.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.server.shutdown();
    }

    /// Drops client `id`, and tells it why.
    fn turn_away(&mut self, id: u64, reason: KickReason) {
        self.server.send_reliable(id, &Event::Kick { reason });
        self.server.kick(id, "refused");
        self.conns.remove(&id);
    }

    /// Checks the `Join` of client `id`.
    fn check(&self, join: &Event) -> Result<Pass, KickReason> {
        if let Err(Event::Kick { reason }) = check_join(join, &self.cfg) {
            return Err(reason);
        }
        let Event::Join { token, .. } = join else {
            return Err(KickReason::BadToken);
        };
        let Some(door) = &self.door else {
            return Ok(Pass::local(xxhash_rust::xxh3::xxh3_64(token)));
        };
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(u64::MAX, |d| d.as_millis() as u64);
        door.check(token, now_ms).map_err(|why| {
            tracing::warn!(%why, "join token refused");
            KickReason::BadToken
        })
    }

    /// The transport, for its addresses and certificate hash.
    pub fn transport(&self) -> &Server {
        &self.server
    }

    /// Takes in datagram `d` of client `id`.
    fn datagram(&mut self, id: u64, d: Vec<u8>, out: &mut Vec<LinkEvent>) {
        let Some(c) = self.conns.get_mut(&id) else {
            return;
        };
        let playing = c.slot.is_some();
        let Some(net) = c.net() else {
            if c.waiting.len() < MAX_WAITING {
                c.waiting.push(d);
            }
            return;
        };
        match net.receive(&d, &self.cfg) {
            Ok(ServerIncoming::Input(m)) if playing => {
                let rtt_ms = self.server.stats(id).map(|s| s.rtt_ms);
                out.push(LinkEvent::Input(
                    ConnId(id),
                    InputPacket {
                        first_tick: m.first_tick,
                        frames: m.frames,
                        view_tick: m.view_tick,
                        rtt_ms,
                    },
                ));
            }
            Ok(ServerIncoming::Ping(p)) => {
                let ts = TimeSync {
                    server_tick: self.tick,
                    server_time_us: self.clock.as_ref().map_or_else(
                        || self.started.elapsed().as_micros() as u64,
                        |c| c.load(std::sync::atomic::Ordering::Relaxed),
                    ),
                    echo_client_time_us: p.client_time_us,
                };
                let b = net.write_time_sync(&ts, &self.cfg);
                c.outbox.send_datagram(b);
            }
            Ok(_) | Err(_) => {}
        }
    }

    /// Sends client `id` the players' vehicles it has not been told of. They
    /// go before anything about those vehicles, `JoinAccepted` included.
    fn send_loadouts(&mut self, id: u64, all: &[SlotLoadout]) {
        let Some(c) = self.conns.get_mut(&id) else {
            return;
        };
        for l in all.iter().skip(c.loadouts) {
            self.server.send_reliable(
                id,
                &Event::Loadout {
                    slot: l.slot as u8,
                    loadout: fate_game::match_vehicle::encode(&l.loadout),
                },
            );
        }
        c.loadouts = all.len();
    }

    fn accept(&mut self, id: u64, joined: crate::session::Joined, own: NetId) {
        if let Some(c) = self.conns.get_mut(&id) {
            c.slot = Some(joined.slot);
            c.pending = None;
        }
        self.server.send_reliable(
            id,
            &Event::JoinAccepted {
                player_id: joined.slot as u8,
                own_net_id: own,
                tick: joined.tick,
                world_seed: self.seed,
                activity_cfg: self.activity.clone(),
            },
        );
        if let Some(text) = self.conns.get_mut(&id).and_then(|c| c.notice.take()) {
            self.server.send_reliable(id, &Event::Notice { text });
        }
    }
}

/// A replica as a protocol record.
pub fn entity_state(r: &Replica) -> EntityState {
    let m = &r.motion;
    let mut s = EntityState {
        id: NetId(r.id.0),
        kind: match r.detail {
            Detail::Vehicle(_) => EntityKind::Vehicle,
            Detail::Drone { .. } => EntityKind::Drone,
            Detail::Cargo { .. } => EntityKind::Cargo,
        },
        pos: WorldPos::new(m.pos.chunk, m.pos.local),
        rot: m.rot,
        lin_vel: m.lin_vel,
        ang_vel: m.ang_vel,
        ..Default::default()
    };
    if let Detail::Vehicle(v) = &r.detail {
        s.wheel_count = v.wheels.len().min(s.wheels.len()) as u8;
        for (o, w) in s.wheels.iter_mut().zip(&v.wheels) {
            *o = WheelState {
                spin: w.spin,
                steer: w.steer,
                compression_m: w.compression_m,
            };
        }
        s.rpm = v.rpm;
        s.gear = v.gear;
        for (i, p) in v.parts.iter().enumerate().take(32) {
            if !p.attached {
                s.detached |= 1 << i;
            }
        }
        s.vital_count = v.parts.len().min(s.vital_health.len()) as u8;
        for (h, p) in s.vital_health.iter_mut().zip(&v.parts) {
            *h = p.health;
        }
    }
    s
}

fn driver(r: &Replica) -> Option<usize> {
    match &r.detail {
        Detail::Vehicle(v) => v.driver,
        _ => None,
    }
}

impl Link for NetLink {
    fn receive(&mut self, out: &mut Vec<LinkEvent>) {
        let late: Vec<(u64, Vec<u8>)> = self
            .conns
            .iter_mut()
            .flat_map(|(id, c)| c.waiting.drain(..).map(|d| (*id, d)))
            .collect();
        for (id, d) in late {
            self.datagram(id, d, out);
        }
        for e in self.server.poll() {
            match e {
                ServerEvent::Connected { id, .. } => {
                    // Gone again already: nothing more to do for it.
                    let Some(outbox) = self.server.outbox(id) else {
                        continue;
                    };
                    self.conns.insert(
                        id,
                        Conn {
                            net: Arc::new(Mutex::new(ServerConn::new(&self.cfg))),
                            outbox,
                            waiting: Vec::new(),
                            asked: false,
                            slot: None,
                            pending: None,
                            phase_sent: None,
                            own_vel: None,
                            needs_world: false,
                            loadouts: 0,
                            notice: None,
                            activity_sent: 0,
                            was_full: Arc::default(),
                            full_sent: Arc::default(),
                        },
                    );
                }
                ServerEvent::Incoming(id, Incoming::Event(join @ Event::Join { .. })) => {
                    // One player per connection.
                    match self.conns.get_mut(&id) {
                        Some(c) if !c.asked => c.asked = true,
                        _ => continue,
                    }
                    match self.check(&join) {
                        Ok(pass) => out.push(LinkEvent::Join {
                            conn: ConnId(id),
                            pass,
                        }),
                        Err(why) => self.turn_away(id, why),
                    }
                }
                ServerEvent::Incoming(_, Incoming::Event(_)) => {}
                ServerEvent::Incoming(id, Incoming::Datagram(d)) => self.datagram(id, d, out),
                ServerEvent::Incoming(id, Incoming::Closed(_)) => {
                    if self.conns.remove(&id).is_some() {
                        out.push(LinkEvent::Lost(ConnId(id)));
                    }
                }
            }
        }
    }

    fn reply(&mut self, conn: ConnId, reply: Reply) {
        match reply {
            Reply::Accepted(j) => {
                if let Some(c) = self.conns.get_mut(&conn.0) {
                    c.pending = Some(j);
                }
            }
            Reply::Notice(text) => {
                if let Some(c) = self.conns.get_mut(&conn.0) {
                    c.notice = Some(text);
                }
            }
            Reply::Refused(r) => {
                let why = match r {
                    Refusal::Full => KickReason::Full,
                    Refusal::Expired => KickReason::BadToken,
                    other => KickReason::Other(format!("{other:?}")),
                };
                self.turn_away(conn.0, why);
            }
        }
    }

    fn send(&mut self, snap: &Arc<Snapshot>) {
        self.tick = snap.tick;
        // The vehicles players brought. Theirs start from their own parts.
        for l in snap.loadouts.iter().skip(self.loadouts) {
            if let Some(r) = snap.replicas.iter().find(|r| driver(r) == Some(l.slot)) {
                self.parts.remove(&r.id.0);
            }
        }
        self.loadouts = snap.loadouts.len();
        let playing: Vec<u64> = self
            .conns
            .iter()
            .filter(|(_, c)| c.slot.is_some() && c.loadouts < snap.loadouts.len())
            .map(|(id, _)| *id)
            .collect();
        for id in playing {
            self.send_loadouts(id, &snap.loadouts);
        }
        // Accept the joins waiting for their vehicle's id.
        let pending: Vec<(u64, crate::session::Joined)> = self
            .conns
            .iter()
            .filter_map(|(id, c)| c.pending.map(|j| (*id, j)))
            .collect();
        for (id, j) in pending {
            if let Some(r) = snap.replicas.iter().find(|r| driver(r) == Some(j.slot)) {
                self.send_loadouts(id, &snap.loadouts);
                self.accept(id, j, NetId(r.id.0));
                if snap.phase.playing()
                    && let Some(c) = self.conns.get_mut(&id)
                {
                    c.needs_world = true;
                }
            }
        }
        if self.activity_state.1 == 0 || *self.activity_state.0 != *snap.activity {
            self.activity_state = (snap.activity.clone(), self.activity_state.1 + 1);
        }
        // The world for those who joined after the start (FATE-57), in pieces.
        if let Some(w) = &snap.world {
            let pieces: Vec<&[u8]> = w.chunks(WORLD_PIECE).collect();
            let late: Vec<u64> = self
                .conns
                .iter()
                .filter(|(_, c)| c.needs_world)
                .map(|(id, _)| *id)
                .collect();
            for id in late {
                for (i, p) in pieces.iter().enumerate() {
                    self.server.send_reliable(
                        id,
                        &Event::WorldState {
                            tick: snap.tick,
                            part: i as u16,
                            parts: pieces.len() as u16,
                            bytes: p.to_vec(),
                        },
                    );
                }
                if let Some(c) = self.conns.get_mut(&id) {
                    c.needs_world = false;
                }
            }
        }
        // Damage (FATE-57): what changed on any vehicle's parts since the
        // last snapshot goes reliably to every player, so their worlds take
        // the server's damage and breakage.
        let mut changes: Vec<Event> = Vec::new();
        for r in &snap.replicas {
            let Detail::Vehicle(v) = &r.detail else {
                continue;
            };
            let now: Vec<(bool, f32)> = v.parts.iter().map(|p| (p.attached, p.health)).collect();
            let before = self
                .parts
                .entry(r.id.0)
                .or_insert_with(|| vec![(true, 1.0); now.len()]);
            for (i, (&(att, h), old)) in now.iter().zip(before.iter()).enumerate() {
                if (h - old.1).abs() > 1e-4 {
                    changes.push(Event::Damage {
                        target: NetId(r.id.0),
                        part: i as u16,
                        health: h,
                    });
                }
                if !att && old.0 {
                    changes.push(Event::PartDetached {
                        vehicle: NetId(r.id.0),
                        part: i as u16,
                        debris: None,
                    });
                }
            }
            *before = now;
        }
        for w in &snap.wrecked {
            changes.push(Event::Wreck {
                vehicle: NetId(w.0),
            });
        }
        // Vehicles that came or went: a respawn, a husk cleared away. After
        // the damage, so that clients have the wreck first.
        for r in &snap.replicas {
            if let Detail::Vehicle(v) = &r.detail
                && snap.changes.spawned.contains(&r.id)
            {
                changes.push(Event::Spawn {
                    id: NetId(r.id.0),
                    kind: EntityKind::Vehicle as u8,
                    def_id: v.def_id.clone(),
                    driver: v.driver.map(|d| d as u8),
                    chunk: chunk(&r.motion),
                    local: r.motion.pos.local.to_array(),
                    rot: r.motion.rot.to_array(),
                });
            }
        }
        for id in &snap.changes.despawned {
            if self.parts.remove(&id.0).is_some() {
                changes.push(Event::Despawn { id: NetId(id.0) });
            }
        }
        let slot_conns: BTreeMap<usize, u64> = self
            .conns
            .iter()
            .filter_map(|(id, c)| c.slot.map(|s| (s, *id)))
            .collect();
        for id in slot_conns.values() {
            for e in &changes {
                self.server.send_reliable(*id, e);
            }
        }
        // Hit markers go to the shooter only.
        for h in &snap.hits {
            let shooter_slot = snap
                .replicas
                .iter()
                .find(|r| r.id == h.shooter)
                .and_then(driver);
            if let Some(id) = shooter_slot.and_then(|s| slot_conns.get(&s)) {
                self.server.send_reliable(
                    *id,
                    &Event::HitConfirm {
                        shooter: NetId(h.shooter.0),
                        target: NetId(h.target.0),
                        part: h.part as u16,
                        damage: h.damage,
                    },
                );
            }
        }
        let mut jobs = Vec::with_capacity(self.conns.len());
        for (id, c) in &mut self.conns {
            let Some(slot) = c.slot else { continue };
            if let Some((from, until)) = snap.playing
                && c.phase_sent != snap.playing
            {
                c.phase_sent = snap.playing;
                self.server.send_reliable(
                    *id,
                    &Event::MatchPhase {
                        playing_from: from,
                        playing_until: until,
                    },
                );
            }
            // The activity record (FATE-63) goes reliably when it changes, and
            // again once this client has fallen back to a full snapshot. A
            // snapshot job says so, so that is one snapshot later.
            let full = c.full_sent.swap(false, Ordering::Relaxed);
            let (state, generation) = &self.activity_state;
            if c.activity_sent != *generation || full {
                c.activity_sent = *generation;
                self.server
                    .send_reliable(*id, &Event::ActivityState(Box::new((**state).clone())));
            }
            // Two ticks later its last one is still being written: this
            // machine is overloaded, and the next snapshot covers this one.
            if c.net().is_none() {
                self.skipped += 1;
                continue;
            }
            // Due on the regular stride, or at once after a hit from outside.
            let vel = snap
                .replicas
                .iter()
                .find(|r| driver(r) == Some(slot))
                .map(|r| r.motion.lin_vel);
            let before = std::mem::replace(&mut c.own_vel, vel);
            let own_due = vel.is_some_and(|v| self.cfg.own_state_due(snap.tick, before, v));
            jobs.push(SnapshotJob {
                net: c.net.clone(),
                outbox: c.outbox.clone(),
                slot,
                was_full: c.was_full.clone(),
                full_sent: c.full_sent.clone(),
                own_due,
            });
        }
        if jobs.is_empty() {
            return;
        }
        let (snap, cfg) = (snap.clone(), self.cfg.clone());
        JobPool::global().spawn(move || {
            let world: Arc<[NetEntity]> = snap
                .replicas
                .iter()
                .map(|r| NetEntity::quantise(&entity_state(r), &cfg))
                .collect();
            for job in jobs {
                let (snap, world, cfg) = (snap.clone(), world.clone(), cfg.clone());
                JobPool::global().spawn(move || job.run(&snap, &world, &cfg));
            }
        });
    }

    fn traffic(&self) -> Traffic {
        let mut t = Traffic {
            snapshots_skipped: self.skipped,
            ..Traffic::default()
        };
        for id in self.conns.keys() {
            if let Some(s) = self.server.stats(*id) {
                t.bytes_in += s.bytes_in;
                t.bytes_out += s.bytes_out;
            }
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use fate_core::InputFrame;
    use fate_net::messages::{Input, PROTOCOL_VERSION};
    use fate_net::session::ClientConn;
    use fate_transport::native::{ClientOptions, NativeClient, PLAY_PATH};

    use super::*;

    /// While a job still writes a player's snapshot, the next one is skipped
    /// and their datagrams wait, and neither is waited for.
    #[test]
    fn a_busy_connection_never_holds_up_the_simulation() {
        let local = "127.0.0.1:0".parse().expect("an address");
        let mut link = NetLink::listen(local, None, None).expect("listens");
        let cfg = link.cfg.clone();
        let port = link.transport().wt_addr().port();
        let _client = NativeClient::connect(ClientOptions {
            wt_url: Some(format!("https://127.0.0.1:{port}{PLAY_PATH}")),
            cert_hashes: vec![link.transport().cert_hash()],
            ws_url: None,
            wt_timeout: Duration::from_secs(20),
            join: Event::Join {
                protocol_version: PROTOCOL_VERSION,
                build_hash: fate_net::events::build_hash(&cfg),
                token: vec![1],
            },
        })
        .expect("connects");
        let mut out = Vec::new();
        while link.conns.is_empty() {
            link.receive(&mut out);
            std::thread::sleep(Duration::from_millis(5));
        }
        let id = *link.conns.keys().next().expect("a connection");
        link.conns.get_mut(&id).expect("it").slot = Some(0);
        out.clear();

        let job = link.conns[&id].net.clone();
        let writing = job.lock().expect("free");
        link.send(&Arc::new(Snapshot {
            tick: 2,
            phase: crate::lifecycle::Phase::Lobby { until: 0 },
            playing: None,
            changes: Default::default(),
            replicas: Vec::new(),
            hits: Vec::new(),
            wrecked: Vec::new(),
            world: None,
            loadouts: Default::default(),
            activity: Arc::default(),
        }));
        assert_eq!(link.traffic().snapshots_skipped, 1);

        let input = Input {
            first_tick: 5,
            frames: vec![InputFrame::default()],
            view_tick: None,
        };
        let d = ClientConn::new(&cfg).write_input(&input, &cfg);
        link.datagram(id, d, &mut out);
        assert!(out.is_empty(), "it waits for the job");

        drop(writing);
        drop(job);
        link.receive(&mut out);
        assert!(
            out.iter()
                .any(|e| matches!(e, LinkEvent::Input(_, p) if p.first_tick == 5)),
            "and arrives on the next tick"
        );
    }
}
