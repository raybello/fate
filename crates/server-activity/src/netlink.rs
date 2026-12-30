//! The activity server's link over the real network (FATE-55, FATE-57): a
//! [`Link`] on `fate_transport::native::Server` (WebTransport, with the
//! WebSocket fallback) that speaks the fate-net protocol.
//!
//! - **Joins**: the client's first control event is `Join`, and only the
//!   first counts. A version or build mismatch is kicked here, and so is a
//!   join token the [`Door`] turns away (FATE-60); otherwise the server hears
//!   [`LinkEvent::Join`]. With no door, for development, any bytes are good
//!   and name the player.
//! - **Inputs**: each `Input` datagram becomes an [`InputPacket`] with the
//!   client's view tick and the link's RTT (lag compensation, FATE-59).
//!   Pings are answered with `TimeSync` at once.
//! - **Snapshots**: every [`Snapshot`] is quantised once and written per
//!   player by its `ServerConn` (priority, detail by distance, deltas
//!   against what it acked). Every fourth tick each player also gets its own
//!   vehicle's chassis, exact (`OwnVehicleState`), and the match phase goes
//!   reliably when it changes (`MatchPhase`).

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fate_core::WorldPos;
use fate_game::replicate::{Detail, Replica};
use fate_net::NetConfig;
use fate_net::entity::{EntityKind, EntityState, NetEntity, NetId, WheelState};
use fate_net::events::{Event, KickReason, check_join};
use fate_net::messages::{BodyState, OwnVehicleState, TimeSync};
use fate_net::session::{Observer, ServerConn, ServerIncoming};
use fate_transport::Incoming;
use fate_transport::native::{Server, ServerEvent, ServerOptions};

use crate::door::Door;
use crate::link::{ConnId, InputPacket, Link, LinkEvent, Reply, Snapshot, Traffic};
use crate::session::{Pass, Refusal};

struct Conn {
    net: ServerConn,
    /// It has sent its `Join`.
    asked: bool,
    slot: Option<usize>,
    /// Accepted, waiting for a snapshot to name its vehicle.
    pending: Option<crate::session::Joined>,
    phase_sent: Option<(u32, Option<u32>)>,
    /// Joined after the match started, and still waiting for the world.
    needs_world: bool,
}

/// The largest piece of a world capture in one reliable event.
const WORLD_PIECE: usize = 48 * 1024;

/// The server's end of the network.
pub struct NetLink {
    server: Server,
    cfg: NetConfig,
    door: Option<Door>,
    conns: BTreeMap<u64, Conn>,
    tick: u32,
    started: std::time::Instant,
    /// A test clock, µs: when set, the server's time in `TimeSync` comes
    /// from it rather than the wall, so a test can run in simulated time.
    pub clock: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    out: Vec<Vec<u8>>,
    /// The activity's config id, for `JoinAccepted`.
    pub activity: String,
    /// The world seed, for `JoinAccepted`.
    pub seed: u64,
    /// Each vehicle's parts as last sent: (attached, health share).
    parts: BTreeMap<u32, Vec<(bool, f32)>>,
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
            cfg: NetConfig::builtin(),
            door: None,
            conns: BTreeMap::new(),
            tick: 0,
            started: std::time::Instant::now(),
            clock: None,
            out: Vec::new(),
            activity: String::new(),
            seed: 0,
            parts: BTreeMap::new(),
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
        for e in self.server.poll() {
            match e {
                ServerEvent::Connected { id, .. } => {
                    self.conns.insert(
                        id,
                        Conn {
                            net: ServerConn::new(&self.cfg),
                            asked: false,
                            slot: None,
                            pending: None,
                            phase_sent: None,
                            needs_world: false,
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
                ServerEvent::Incoming(id, Incoming::Datagram(d)) => {
                    let rtt = self.server.stats(id).map(|s| s.rtt_ms);
                    let Some(c) = self.conns.get_mut(&id) else {
                        continue;
                    };
                    match c.net.receive(&d, &self.cfg) {
                        Ok(ServerIncoming::Input(m)) => {
                            if c.slot.is_some() {
                                out.push(LinkEvent::Input(
                                    ConnId(id),
                                    InputPacket {
                                        first_tick: m.first_tick,
                                        frames: m.frames,
                                        view_tick: m.view_tick,
                                        rtt_ms: rtt,
                                    },
                                ));
                            }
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
                            let b = c.net.write_time_sync(&ts, &self.cfg);
                            self.server.send_datagram(id, &b);
                        }
                        Err(_) => {}
                    }
                }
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
        // Accept the joins waiting for their vehicle's id.
        let pending: Vec<(u64, crate::session::Joined)> = self
            .conns
            .iter()
            .filter_map(|(id, c)| c.pending.map(|j| (*id, j)))
            .collect();
        for (id, j) in pending {
            if let Some(r) = snap.replicas.iter().find(|r| driver(r) == Some(j.slot)) {
                self.accept(id, j, NetId(r.id.0));
                if snap.phase.playing()
                    && let Some(c) = self.conns.get_mut(&id)
                {
                    c.needs_world = true;
                }
            }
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
        let world: Vec<NetEntity> = snap
            .replicas
            .iter()
            .map(|r| NetEntity::quantise(&entity_state(r), &self.cfg))
            .collect();
        let ids: Vec<u64> = self.conns.keys().copied().collect();
        for id in ids {
            let Some(c) = self.conns.get_mut(&id) else {
                continue;
            };
            let Some(slot) = c.slot else { continue };
            let own = snap.replicas.iter().position(|r| driver(r) == Some(slot));
            if let Some((from, until)) = snap.playing
                && c.phase_sent != snap.playing
            {
                c.phase_sent = snap.playing;
                self.server.send_reliable(
                    id,
                    &Event::MatchPhase {
                        playing_from: from,
                        playing_until: until,
                    },
                );
            }
            let obs = match own {
                Some(i) => Observer {
                    pos_mm: world[i].pos_mm,
                    own: Some(world[i].id),
                    target: None,
                },
                None => Observer::default(),
            };
            self.out.clear();
            c.net
                .write_snapshot(snap.tick, &world, &obs, &self.cfg, &mut self.out);
            for d in &self.out {
                self.server.send_datagram(id, d);
            }
            if let Some(i) = own
                && snap.tick.is_multiple_of(self.cfg.own_state_every_ticks)
            {
                let r = &snap.replicas[i];
                let m = &r.motion;
                let own = OwnVehicleState {
                    tick: snap.tick,
                    id: NetId(r.id.0),
                    chunk: [
                        m.pos.chunk.x as i16,
                        m.pos.chunk.y as i16,
                        m.pos.chunk.z as i16,
                    ],
                    bodies: vec![BodyState {
                        local: m.pos.local.to_array(),
                        rot: m.rot.to_array(),
                        lin_vel: m.lin_vel.to_array(),
                        ang_vel: m.ang_vel.to_array(),
                    }],
                    aux: Vec::new(),
                };
                let b = c.net.write_own_state(&own, &self.cfg);
                self.server.send_datagram(id, &b);
            }
        }
    }

    fn traffic(&self) -> Traffic {
        let mut t = Traffic::default();
        for id in self.conns.keys() {
            if let Some(s) = self.server.stats(*id) {
                t.bytes_in += s.bytes_in;
                t.bytes_out += s.bytes_out;
            }
        }
        t
    }
}
