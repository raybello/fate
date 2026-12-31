//! A client in a networked match (FATE-57 part 3): the glue between the
//! protocol and a client's own game world. It predicts the client's vehicle
//! in that world, rewinds and re-runs it when the server disagrees, poses
//! the other vehicles from interpolated snapshots, and keeps the numbers for
//! the debug overlay.
//!
//! It does no I/O: [`NetPlay::on_datagram`] and [`NetPlay::on_event`] take
//! what the transport delivered, and [`NetPlay::frame`] returns the
//! datagrams to send. The world is the client's `App`, built from the same
//! scene as the server's, so stable ids match: they are given in spawn
//! order on both.
//!
//! Joining is supported before or at the start of a match (free runs and
//! lobbies). The client fast-forwards its world on hold inputs to the
//! server's tick; joining a match under way needs a world snapshot, which
//! is not in the protocol yet.

use std::collections::BTreeMap;

use bevy_ecs::prelude::Entity;
use fate_core::{App, InputFrame, Quat, Vec3, WorldOrigin, WorldPos};
use fate_game::activity::MatchClock;
use fate_game::physics::Physics;
use fate_game::replicate::NetIds;
use fate_game::rewind::{self, RemotePartOffset, RewindState};
use fate_game::vehicle::Vehicles;
use fate_sim::{BodyState, PhysicsWorld};

use crate::activity::ActivityView;
use crate::config::NetConfig;
use crate::entity::NetId;
use crate::events::{Event, build_hash};
use crate::interp::{InterpConfig, RemoteVehicles};
use crate::messages::{Input, OwnVehicleState, PROTOCOL_VERSION, Ping};
use crate::predict::{
    Chassis, ClockSync, PredictionConfig, PredictionRing, Slot, Smoother, TICK_US,
};
use crate::session::{ClientConn, ClientIncoming};

/// An absolute position in metres as chunk and offset.
fn world_pos(p: [f64; 3]) -> WorldPos {
    let c = f64::from(fate_core::CHUNK_SIZE);
    let chunk = glam::I64Vec3::new(
        (p[0] / c).floor() as i64,
        (p[1] / c).floor() as i64,
        (p[2] / c).floor() as i64,
    );
    let local = Vec3::new(
        (p[0] - chunk.x as f64 * c) as f32,
        (p[1] - chunk.y as f64 * c) as f32,
        (p[2] - chunk.z as f64 * c) as f32,
    );
    WorldPos { chunk, local }
}

/// What the debug overlay shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overlay {
    /// The client's player slot, once joined.
    pub slot: Option<u8>,
    /// The client's predicted tick.
    pub tick: u32,
    /// The server's tick, estimated.
    pub server_tick: f64,
    /// Round-trip time, ms (from pings).
    pub rtt_ms: f64,
    /// Corrections so far.
    pub corrections: u32,
    /// Corrections in the last minute.
    pub corrections_per_min: u32,
    /// The last correction's size, m.
    pub last_error_m: f32,
    /// Remote snapshots buffered, mean per vehicle.
    pub buffer_depth: f32,
    /// The interpolation delay, snapshot intervals.
    pub interp_delay: f64,
    /// The last snapshot's bytes on the wire.
    pub snapshot_bytes: usize,
    /// Snapshots received.
    pub snapshots: u32,
    /// Remote vehicles drawn.
    pub remotes: usize,
    /// Hits the server confirmed for this client's rounds.
    pub hits_confirmed: u32,
    /// Part changes (damage, parts off) taken from the server.
    pub damage_events: u32,
    /// Wrecks the server reported.
    pub wrecks: u32,
    /// Nearby vehicles posed at each predicted tick.
    pub near: usize,
}

impl Overlay {
    /// The overlay as text lines.
    pub fn lines(&self) -> String {
        format!(
            "net: slot {} | tick {} (server {:.0}) | RTT {:.0} ms\ncorrections {} ({}/min, last {:.3} m)\nnear {}\nremotes {} | buffer {:.1} | delay {:.2} intervals\nsnapshot {} B | {} received\nhits {} | damage {} | wrecks {}",
            self.slot.map_or("-".to_string(), |s| s.to_string()),
            self.tick,
            self.server_tick,
            self.rtt_ms,
            self.corrections,
            self.corrections_per_min,
            self.last_error_m,
            self.near,
            self.remotes,
            self.buffer_depth,
            self.interp_delay,
            self.snapshot_bytes,
            self.snapshots,
            self.hits_confirmed,
            self.damage_events,
            self.wrecks,
        )
    }
}

/// Save a full rewind snapshot every N ticks (ADR 0013): ticks between
/// snapshots replay from the nearest older snapshot in under 0.2 ms.
const REWIND_SNAPSHOT_STRIDE: u32 = 4;

/// A nearby stand-in closing on the own vehicle faster than this, m/s, is
/// the one pushing (see `NetPlay::pose_near`).
const PUSHING_MPS: f32 = 0.05;

/// How much of a stand-in's velocity miss one tick's drive update makes up
/// (see `NetPlay::pose_near`).
const DRIVE_GAIN: f32 = 0.5;

/// The most a stand-in's drive may accelerate it, m/s²: tyres and
/// suspension, not an impact.
const DRIVE_MAX_ACCEL: f32 = 40.0;

/// A client's half of a networked match.
pub struct NetPlay {
    cfg: NetConfig,
    pcfg: PredictionConfig,
    conn: ClientConn,
    clock: ClockSync,
    /// The other vehicles, from snapshots.
    pub remote: RemoteVehicles,
    hold: InputFrame,
    players: usize,
    slot: Option<usize>,
    own: Option<NetId>,
    ids: BTreeMap<NetId, Entity>,
    remote_parts: BTreeMap<Entity, Vec<RemotePartOffset>>,
    /// Each nearby dynamic stand-in's drive: the force that stands in for
    /// what its tyres and the ground give it on the server, and the tick it
    /// was last applied for.
    drive: BTreeMap<NetId, (Vec3, u32)>,
    playing_from: Option<u32>,
    playing_until: Option<u32>,
    ring: PredictionRing<Option<RewindState>>,
    sent: Vec<InputFrame>,
    tick_f: f64,
    synced: bool,
    last_ping_us: Option<u64>,
    corrections_at: Vec<u64>,
    /// The drawn-pose offset after a correction.
    pub smoother: Smoother,
    overlay: Overlay,
    pending_own: Option<OwnVehicleState>,
    kicked: Option<String>,
    join_tick: Option<u32>,
    near: std::collections::BTreeSet<NetId>,
    world_pieces: Vec<Option<Vec<u8>>>,
    world_loaded: Option<u32>,
    notices: Vec<String>,
    activity: ActivityView,
}

impl NetPlay {
    /// A client for a scene with `players` slots, whose server holds still
    /// vehicles with `hold`.
    pub fn new(players: usize, hold: InputFrame) -> Self {
        let cfg = NetConfig::builtin();
        let pcfg = PredictionConfig::builtin();
        let icfg = InterpConfig::builtin();
        Self {
            conn: ClientConn::new(&cfg),
            clock: ClockSync::new(&pcfg),
            remote: RemoteVehicles::new(&icfg, cfg.snapshot_every_ticks),
            ring: PredictionRing::new(pcfg.ring_ticks),
            cfg,
            pcfg,
            hold,
            players,
            slot: None,
            own: None,
            ids: BTreeMap::new(),
            remote_parts: BTreeMap::new(),
            drive: BTreeMap::new(),
            playing_from: None,
            playing_until: None,
            sent: Vec::new(),
            tick_f: 0.0,
            synced: false,
            last_ping_us: None,
            corrections_at: Vec::new(),
            smoother: Smoother::default(),
            overlay: Overlay::default(),
            pending_own: None,
            kicked: None,
            join_tick: None,
            near: Default::default(),
            world_pieces: Vec::new(),
            world_loaded: None,
            notices: Vec::new(),
            activity: ActivityView::default(),
        }
    }

    /// The `Join` to send first on the control stream.
    pub fn join(token: &[u8]) -> Event {
        Event::Join {
            protocol_version: PROTOCOL_VERSION,
            build_hash: build_hash(&NetConfig::builtin()),
            token: token.to_vec(),
        }
    }

    /// The overlay's numbers.
    pub fn overlay(&self) -> &Overlay {
        &self.overlay
    }

    /// The server's tick at local `now_us`, estimated, once a `TimeSync` has
    /// arrived; `None` before (the overlay shows 0 then). The match's time
    /// of day comes from it (FATE-128).
    pub fn server_tick(&self, now_us: u64) -> Option<f64> {
        self.clock.server_tick(now_us)
    }

    /// The vehicle this client drives, once joined.
    pub fn own_entity(&self) -> Option<Entity> {
        self.own.and_then(|id| self.ids.get(&id).copied())
    }

    /// Joined after the match started, so the world must come from the
    /// server before predicting: is it still on its way?
    pub fn awaiting_world(&self) -> bool {
        let late = matches!((self.playing_from, self.join_tick), (Some(f), Some(j)) if f <= j);
        late && self.world_loaded.is_none()
    }

    /// The tick the server's world was loaded at, for a late joiner.
    pub fn world_loaded(&self) -> Option<u32> {
        self.world_loaded
    }

    /// One piece of the world, for a player in after the start. With the
    /// last piece in, the world takes the server's: the vehicles there are
    /// now and their ids, bodies, parts, terrain edits and tick, and
    /// prediction runs on from there.
    fn on_world_piece(&mut self, app: &mut App, part: usize, parts: usize, bytes: &[u8]) {
        if self.world_pieces.len() != parts {
            self.world_pieces = vec![None; parts];
        }
        if let Some(p) = self.world_pieces.get_mut(part) {
            *p = Some(bytes.to_vec());
        }
        if !self.world_pieces.iter().all(Option::is_some) {
            return;
        }
        let all: Vec<u8> = self.world_pieces.drain(..).flatten().flatten().collect();
        match fate_game::rewind::load_world(&mut app.world, &all) {
            Ok(w) => {
                self.ids
                    .retain(|_, e| app.world.get::<fate_game::vehicle::Vehicle>(*e).is_none());
                self.ids.retain(|_, e| app.world.get_entity(*e).is_ok());
                self.ids
                    .extend(w.vehicles.iter().map(|(id, e)| (NetId(id.0), *e)));
                self.near.retain(|id| self.ids.contains_key(id));
                // The one this player drives now: they may have been given
                // a fresh one since they were let in.
                let mine = w.vehicles.iter().find(|(_, e)| {
                    let d = app.world.get::<fate_game::vehicle::DriverInput>(*e);
                    d.map(|d| d.0) == self.slot
                });
                if let Some((id, _)) = mine {
                    self.own = Some(NetId(id.0));
                    self.remote.forget(NetId(id.0));
                }
                self.pending_own = None;
                if let Some(own) = self.own_entity() {
                    self.remote_parts = rewind::freeze_remote_vehicles(&mut app.world, own);
                    for id in &self.near {
                        if let Some(&e) = self.ids.get(id) {
                            rewind::set_vehicle_proxy_enabled(&mut app.world, e, true);
                        }
                    }
                }
                self.world_loaded = Some(w.tick);
                self.ring = PredictionRing::new(self.pcfg.ring_ticks);
                self.synced = false;
            }
            Err(e) => self.kicked = Some(format!("bad world state: {e}")),
        }
    }

    /// The first tick the match plays, once the server has said.
    pub fn playing_from(&self) -> Option<u32> {
        self.playing_from
    }

    /// The match clock at `tick`, from the phase the server sent: not running
    /// before it says when play starts, and over from the tick play ends.
    pub fn match_clock(&self, tick: u32) -> MatchClock {
        MatchClock {
            running_from: self.playing_from,
            players: self.players,
            over: self.playing_until.is_some_and(|u| tick >= u),
            server: true,
        }
    }

    /// The activity's state, read-only: what its HUD shows (FATE-63).
    pub fn activity(&self) -> &ActivityView {
        &self.activity
    }

    /// Why the server dropped this client, if it did.
    pub fn kicked(&self) -> Option<&str> {
        self.kicked.as_deref()
    }

    /// The own vehicle's predicted chassis at completed tick `tick`, if the
    /// ring still holds it (tests compare it with the server's).
    pub fn predicted(&self, tick: u32) -> Option<Chassis> {
        self.ring.get(tick).map(|s| s.chassis)
    }

    /// What the server has told this player since the last call.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// Puts the vehicle a player brought in their slot, as the server did.
    fn on_loadout(&mut self, app: &mut App, slot: usize, loadout: &[u8]) {
        let world = &mut app.world;
        let old = fate_game::match_vehicle::vehicle_of(world, slot)
            .map(|v| world.resource::<Vehicles>().0[v].entity);
        let new = fate_game::match_vehicle::decode(loadout).and_then(|l| {
            fate_game::match_vehicle::bring(world, slot, &l).map_err(|e| e.to_string())
        });
        let new = match new {
            Ok(e) => e,
            Err(e) => {
                self.kicked = Some(format!("cannot build the vehicle of slot {slot}: {e}"));
                return;
            }
        };
        // Before JoinAccepted nothing refers to the vehicles yet.
        let Some((&id, _)) = self.ids.iter().find(|(_, e)| Some(**e) == old) else {
            return;
        };
        self.ids.insert(id, new);
        if self.own != Some(id) {
            if let Some(old) = old {
                self.remote_parts.remove(&old);
            }
            let parts = rewind::freeze_vehicle(world, new);
            self.remote_parts.insert(new, parts);
            if self.near.contains(&id) {
                rewind::set_vehicle_proxy_enabled(world, new, true);
            }
        }
        // The saved states hold the vehicle that is gone.
        self.ring = PredictionRing::new(self.pcfg.ring_ticks);
    }

    /// A reliable event from the server.
    pub fn on_event(&mut self, app: &mut App, e: &Event) {
        match e {
            Event::JoinAccepted {
                player_id,
                own_net_id,
                tick,
                ..
            } => {
                self.join_tick = Some(*tick);
                self.slot = Some(usize::from(*player_id));
                self.own = Some(*own_net_id);
                self.overlay.slot = Some(*player_id);
                // Never drawn as somebody else's.
                self.remote.forget(*own_net_id);
                // Damage comes from the server only (FATE-57).
                app.world
                    .insert_resource(fate_game::damage::ServerAuthority);
                NetIds::update(&mut app.world);
                if let Some(ids) = app.world.get_resource::<NetIds>() {
                    self.ids = ids.iter().map(|(id, e, _)| (NetId(id.0), e)).collect();
                }
                if let Some(own) = self.own_entity() {
                    self.remote_parts = rewind::freeze_remote_vehicles(&mut app.world, own);
                }
            }
            Event::MatchPhase {
                playing_from,
                playing_until,
            } => {
                self.playing_from = Some(*playing_from);
                self.playing_until = *playing_until;
            }
            Event::ActivityState(state) => {
                let at = self.overlay.server_tick.max(0.0) as u32;
                self.activity.receive((**state).clone(), at);
            }
            Event::Kick { reason } => self.kicked = Some(format!("{reason:?}")),
            Event::Damage {
                target,
                part,
                health,
            } => {
                if let Some(&e) = self.ids.get(target) {
                    let attached = Self::part_attached(app, e, usize::from(*part));
                    self.apply_part(app, e, usize::from(*part), *health, attached);
                }
            }
            Event::PartDetached { vehicle, part, .. } => {
                if let Some(&e) = self.ids.get(vehicle) {
                    let health = Self::part_health(app, e, usize::from(*part));
                    self.apply_part(app, e, usize::from(*part), health, false);
                }
            }
            Event::Wreck { .. } => self.overlay.wrecks += 1,
            Event::Spawn {
                id,
                driver: Some(slot),
                chunk,
                local,
                rot,
                ..
            } => {
                let origin = app
                    .world
                    .get_resource::<WorldOrigin>()
                    .copied()
                    .unwrap_or_default();
                let chunk = glam::I64Vec3::from_array(chunk.map(i64::from));
                let at = fate_sim::Isometry {
                    pos: origin.to_local(WorldPos::new(chunk, Vec3::from_array(*local))),
                    rot: Quat::from_array(*rot),
                };
                self.on_respawn(app, *id, usize::from(*slot), at);
            }
            Event::Despawn { id } => {
                if let Some(e) = self.ids.remove(id) {
                    self.remote_parts.remove(&e);
                    self.near.remove(id);
                    self.remote.forget(*id);
                    fate_game::vehicle::despawn_vehicle(&mut app.world, e);
                    self.ring = PredictionRing::new(self.pcfg.ring_ticks);
                }
            }
            Event::WorldState {
                part, parts, bytes, ..
            } => self.on_world_piece(app, usize::from(*part), usize::from(*parts), bytes),
            Event::Loadout { slot, loadout } => self.on_loadout(app, usize::from(*slot), loadout),
            Event::Notice { text } => self.notices.push(text.clone()),
            Event::HitConfirm { .. } => self.overlay.hits_confirmed += 1,
            _ => {}
        }
    }

    /// The server gave the player in `slot` a fresh vehicle, `id`, at `at`. This world
    /// gives them one too, and `id` names it from now on. The one they had
    /// is a husk the server poses until its `Despawn`.
    fn on_respawn(&mut self, app: &mut App, id: NetId, slot: usize, at: fate_sim::Isometry) {
        // The scene's own vehicles were named at the join.
        if self.ids.contains_key(&id) {
            return;
        }
        let Some((old, fresh)) = fate_game::activity::follow_respawn(&mut app.world, slot, at)
        else {
            return;
        };
        self.ids.insert(id, fresh);
        // The player's own vehicle is simulated; every other one is posed.
        let mine = Some(slot) == self.slot;
        let posed = if mine { old } else { fresh };
        self.remote_parts
            .extend(rewind::freeze_vehicles(&mut app.world, |e| e == posed));
        if mine {
            self.own = Some(id);
            self.pending_own = None;
            self.smoother = Smoother::default();
            // Never drawn as somebody else's.
            self.remote.forget(id);
        }
        // The saved states have neither vehicle as it is now.
        self.ring = PredictionRing::new(self.pcfg.ring_ticks);
    }

    /// A datagram from the server, arrived at local `now_us`.
    pub fn on_datagram(&mut self, bytes: &[u8], now_us: u64) {
        match self.conn.receive(bytes, &self.cfg) {
            // Before JoinAccepted there is no telling the own vehicle from the
            // others: the snapshot only sets up the session (acks, baseline).
            Ok(ClientIncoming::Snapshot { .. }) if self.own.is_none() => {}
            Ok(ClientIncoming::Snapshot { tick, complete }) => {
                self.remote
                    .on_records(tick, self.conn.fresh(), self.own, &self.cfg);
                if complete {
                    if let Some(v) = self.conn.view(tick) {
                        self.remote.on_view(tick, v, now_us);
                    }
                    self.overlay.snapshots += 1;
                }
                self.overlay.snapshot_bytes = bytes.len();
            }
            Ok(ClientIncoming::TimeSync(ts)) => {
                self.clock.on_time_sync(&ts, now_us);
            }
            Ok(ClientIncoming::OwnVehicleState(own)) => {
                // Only the newest counts, once a frame: each correction runs
                // every tick since again, so doing it for all that queued up
                // in a slow frame would make the next one slower still.
                // One about a vehicle that is not this player's (yet, or any
                // more) is about a respawn whose event is still on its way.
                if self.own == Some(own.id)
                    && self.pending_own.as_ref().is_none_or(|p| own.tick >= p.tick)
                {
                    self.pending_own = Some(own);
                }
            }
            Err(_) => {}
        }
    }

    fn part_entry<R>(
        app: &App,
        e: Entity,
        f: impl FnOnce(&fate_game::vehicle::VehicleEntry) -> R,
    ) -> Option<R> {
        let vs = app.world.get_resource::<Vehicles>()?;
        vs.0.iter().find(|v| v.entity == e).map(f)
    }

    fn part_attached(app: &App, e: Entity, part: usize) -> bool {
        Self::part_entry(app, e, |v| {
            v.assembly.parts.get(part).is_some_and(|p| p.attached)
        })
        .unwrap_or(false)
    }

    fn part_health(app: &App, e: Entity, part: usize) -> f32 {
        Self::part_entry(app, e, |v| {
            v.assembly.parts.get(part).map_or(0.0, |p| {
                if p.max_health > 0.0 {
                    p.health / p.max_health
                } else {
                    0.0
                }
            })
        })
        .unwrap_or(0.0)
    }

    /// Takes a part's state from the server. A part coming off changes the
    /// vehicle's structure, which the saved rewind states do not have, so the
    /// ring starts again from now.
    fn apply_part(&mut self, app: &mut App, e: Entity, part: usize, health: f32, attached: bool) {
        self.overlay.damage_events += 1;
        if fate_game::damage::set_part_state(&mut app.world, e, part, health, attached) {
            self.ring = PredictionRing::new(self.pcfg.ring_ticks);
        }
    }

    fn playing(&self, tick: u32) -> bool {
        self.playing_from.is_some_and(|f| tick >= f) && self.playing_until.is_none_or(|u| tick < u)
    }

    fn inputs(&self, tick: u32, live: InputFrame) -> Vec<InputFrame> {
        if !self.playing(tick) {
            return vec![self.hold; self.players];
        }
        // In play the others' inputs are unknown: they coast, rather than
        // brake against whatever pushes them.
        let mut v = vec![self.hold; self.players];
        if let Some(s) = self.slot
            && s < v.len()
        {
            v[s] = live;
        }
        v
    }

    /// Steps one predicted tick, saving a rewind snapshot every
    /// [`REWIND_SNAPSHOT_STRIDE`] ticks (or when no prior slot exists).
    fn step(&mut self, app: &mut App, input: InputFrame) {
        let _sp = fate_core::prof::span("net predict step");
        let t = app.tick().0;
        {
            let _sp = fate_core::prof::span("net pose near");
            self.pose_near(app, t);
        }
        let need_snap = t.is_multiple_of(REWIND_SNAPSHOT_STRIDE)
            || self.ring.get(t.saturating_sub(1)).is_none();
        let state = if need_snap {
            let _sp = fate_core::prof::span("net rewind save");
            Some(rewind::save(&app.world))
        } else {
            None
        };
        let chassis = self.own_chassis(app).unwrap_or_default();
        self.ring.put(Slot {
            tick: t,
            input,
            state,
            chassis,
        });
        let inputs = self.inputs(t, input);
        app.world.insert_resource(fate_core::CurrentInputs(inputs));
        app.step_ticks(1);
    }

    /// Advances to now: syncs the clock, predicts the ticks due with `live`
    /// as this client's input, poses the other vehicles, and returns the
    /// datagrams to send (inputs, pings).
    pub fn frame(&mut self, app: &mut App, now_us: u64, dt: f32, live: InputFrame) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if self
            .last_ping_us
            .is_none_or(|l| now_us.saturating_sub(l) >= 250_000)
        {
            self.last_ping_us = Some(now_us);
            out.push(self.conn.write_ping(
                &Ping {
                    client_time_us: now_us as u32,
                },
                &self.cfg,
            ));
        }
        let Some(target) = self.clock.target_tick(now_us) else {
            return out;
        };
        // Wait for the match's span, and for the world if in late.
        if self.slot.is_none() || self.playing_from.is_none() || self.awaiting_world() {
            return out;
        }
        if !self.synced {
            // Join: fast-forward on hold inputs to the clock's tick.
            self.tick_f = target;
            while f64::from(app.tick().0) < target.floor() {
                app.world
                    .insert_resource(fate_core::CurrentInputs(vec![self.hold; self.players]));
                app.step_ticks(1);
            }
            self.synced = true;
            if let Some(own) = self.pending_own.take() {
                self.reconcile(app, &own);
            }
        } else {
            if let Some(own) = self.pending_own.take() {
                self.reconcile(app, &own);
            }
            match self.clock.rate(self.tick_f, now_us) {
                Some(r) => self.tick_f += r * f64::from(dt) * 1e6 / TICK_US,
                None => self.tick_f = target,
            }
        }
        // Remote vehicles as drawn now.
        let mut poses: Vec<(NetId, crate::interp::RemotePose)> = Vec::new();
        {
            let _sp = fate_core::prof::span("net interp");
            self.remote
                .update(now_us, dt, |_, _| None, |id, p| poses.push((id, *p)));
        }
        let view_tick = self
            .remote
            .clock
            .render_tick(now_us)
            .map(|t| t.max(0.0) as u32);
        self.update_near(app);
        while f64::from(app.tick().0) <= self.tick_f.floor() {
            let t = app.tick().0;
            let input = if self.playing(t) { live } else { self.hold };
            self.step(app, input);
            self.sent.push(input);
            if self.sent.len() > 8 {
                self.sent.remove(0);
            }
            let first = t + 1 - self.sent.len() as u32;
            out.push(self.conn.write_input(
                &Input {
                    first_tick: first,
                    frames: self.sent.clone(),
                    view_tick,
                },
                &self.cfg,
            ));
        }
        {
            let _sp = fate_core::prof::span("net pose remotes");
            self.pose_remotes(app, &poses);
        }
        self.smoother.decay(dt, self.pcfg.smoothing_tau_s);
        let minute_ago = now_us.saturating_sub(60_000_000);
        self.corrections_at.retain(|t| *t >= minute_ago);
        self.overlay.tick = app.tick().0;
        self.overlay.server_tick = self.clock.server_tick(now_us).unwrap_or(0.0);
        self.overlay.rtt_ms = self.clock.rtt_ms().unwrap_or(0.0);
        self.overlay.corrections_per_min = self.corrections_at.len() as u32;
        self.overlay.interp_delay = self.remote.clock.delay_intervals();
        self.overlay.remotes = poses.len();
        self.overlay.near = self.near.len();
        let depth: usize = poses
            .iter()
            .filter_map(|(id, _)| self.remote.get(*id))
            .map(|v| v.buffer.len())
            .sum();
        self.overlay.buffer_depth = if poses.is_empty() {
            0.0
        } else {
            depth as f32 / poses.len() as f32
        };
        out
    }

    fn vehicle_bodies(
        app: &App,
        e: Entity,
    ) -> Option<(fate_sim::BodyHandle, Vec<fate_sim::BodyHandle>)> {
        let vs = app.world.get_resource::<Vehicles>()?;
        let v = vs.0.iter().find(|v| v.entity == e)?;
        Some((
            v.assembly.root,
            v.assembly.parts.iter().map(|p| p.body).collect(),
        ))
    }

    fn own_chassis(&self, app: &App) -> Option<Chassis> {
        let e = self.own_entity()?;
        let (root, _) = Self::vehicle_bodies(app, e)?;
        let p = app.world.get_resource::<Physics>()?;
        if !p.world.body_exists(root) {
            return None;
        }
        let s = p.world.body_state(root);
        let origin = app
            .world
            .get_resource::<WorldOrigin>()
            .copied()
            .unwrap_or_default();
        let w = origin.to_world(s.pos);
        let a =
            |k: usize| w.chunk[k] as f64 * f64::from(fate_core::CHUNK_SIZE) + f64::from(w.local[k]);
        Some(Chassis {
            pos: [a(0), a(1), a(2)],
            rot: s.rot,
            vel: Some(s.lin_vel),
            ..Default::default()
        })
    }

    /// Moves a whole vehicle so its root takes `target` (positions,
    /// rotation and velocities, sim-local), carrying every part body along
    /// and updating their ECS `Transform`s so rendering sees the new pose
    /// immediately.
    fn move_vehicle(app: &mut App, e: Entity, target: &BodyState) {
        let Some((root, parts)) = app
            .world
            .get_resource::<Vehicles>()
            .and_then(|vs| vs.0.iter().find(|v| v.entity == e))
            .map(|v| {
                let parts: Vec<(Option<Entity>, fate_sim::BodyHandle)> = v
                    .assembly
                    .parts
                    .iter()
                    .enumerate()
                    .map(|(i, pt)| (v.parts.get(i).copied(), pt.body))
                    .collect();
                (v.assembly.root, parts)
            })
        else {
            return;
        };
        let mut updates: Vec<(Entity, Vec3, Quat)> = Vec::with_capacity(parts.len());
        {
            let Some(mut p) = app.world.get_resource_mut::<Physics>() else {
                return;
            };
            if !p.world.body_exists(root) {
                return;
            }
            let r0 = p.world.body_state(root);
            let turn = (target.rot * r0.rot.inverse()).normalize();
            for &(part_ent, b) in &parts {
                if !p.world.body_exists(b) {
                    continue;
                }
                let next = if b == root {
                    *target
                } else {
                    let s = p.world.body_state(b);
                    BodyState {
                        pos: target.pos + turn * (s.pos - r0.pos),
                        rot: (turn * s.rot).normalize(),
                        lin_vel: target.lin_vel + turn * (s.lin_vel - r0.lin_vel),
                        ang_vel: target.ang_vel + turn * (s.ang_vel - r0.ang_vel),
                        sleeping: target.sleeping,
                    }
                };
                p.world.set_body_state(b, &next);
                if let Some(pe) = part_ent {
                    updates.push((pe, next.pos, next.rot));
                }
            }
        }
        for (pe, pos, rot) in updates {
            if let Some(mut t) = app.world.get_mut::<fate_core::Transform>(pe) {
                t.pos = pos;
                t.rot = rot;
            }
        }
    }

    /// Which other vehicles are near enough to touch the own one.
    fn update_near(&mut self, app: &mut App) {
        let Some(own) = self.own_chassis(app) else {
            for id in std::mem::take(&mut self.near) {
                if let Some(&e) = self.ids.get(&id) {
                    rewind::set_vehicle_proxy_enabled(&mut app.world, e, false);
                }
            }
            return;
        };
        let (r, release) = (self.pcfg.contact_radius_m, self.pcfg.contact_release);
        let mut to_enable = Vec::new();
        let mut to_disable = Vec::new();
        for (&id, &e) in &self.ids {
            if Some(id) == self.own {
                continue;
            }
            let Some(s) = self.remote.get(id).and_then(|v| v.buffer.newest()) else {
                continue;
            };
            let d = Chassis {
                pos: s.pos,
                ..Default::default()
            }
            .distance(&own);
            if d < r {
                if self.near.insert(id) {
                    to_enable.push(e);
                }
            } else if d > r * release && self.near.remove(&id) {
                to_disable.push(e);
            }
        }
        for e in to_enable {
            rewind::set_vehicle_proxy_enabled(&mut app.world, e, true);
        }
        for e in to_disable {
            rewind::set_vehicle_proxy_enabled(&mut app.world, e, false);
        }
    }

    /// Moves a remote vehicle using its cached chassis-relative part offsets:
    /// updates the single chassis body in `Physics` and writes every attached
    /// part's ECS `Transform` directly without touching child physics bodies.
    fn move_remote(&self, app: &mut App, e: Entity, target: &BodyState) {
        self.move_remote_to(app, e, target, target, false);
    }

    /// [`NetPlay::move_remote`]; with `kinematic`, the stand-in is kinematic
    /// and the next step moves it on to `next`.
    fn move_remote_to(
        &self,
        app: &mut App,
        e: Entity,
        target: &BodyState,
        next: &BodyState,
        kinematic: bool,
    ) {
        let Some(offsets) = self.remote_parts.get(&e) else {
            Self::move_vehicle(app, e, target);
            return;
        };
        let root = app
            .world
            .get_resource::<Vehicles>()
            .and_then(|vs| vs.0.iter().find(|v| v.entity == e))
            .map(|v| v.assembly.root);
        if let Some(root) = root
            && let Some(mut p) = app.world.get_resource_mut::<Physics>()
            && p.world.body_exists(root)
        {
            p.world.set_body_kinematic(root, kinematic);
            p.world.set_kinematic_pose(root, target, next);
        }
        for o in offsets {
            if let Some(mut t) = app.world.get_mut::<fate_core::Transform>(o.entity) {
                t.pos = target.pos + target.rot * o.pos;
                t.rot = (target.rot * o.rot).normalize();
            }
        }
    }

    /// Poses the nearby vehicles where the server has them at tick `t`.
    ///
    /// A stand-in is a chassis with no tyres. Driving into the own vehicle
    /// as a dynamic body, it slows in the contact and pushes less than the
    /// real vehicle does on the server, so while it closes on the own
    /// vehicle it is kinematic and the step moves it to where the server has
    /// it at `t + 1`, pushing as hard as it takes. Otherwise (pushed, standing
    /// or moving off) it stays dynamic, so the own vehicle meets its mass
    /// (FATE-57), and a drive force for what its tyres and the ground give
    /// it on the server, learned tick by tick from how far its velocity at
    /// the end of a step misses the server's.
    fn pose_near(&mut self, app: &mut App, t: u32) {
        let mut drive = std::mem::take(&mut self.drive);
        drive.retain(|id, _| self.near.contains(id));
        let origin = app
            .world
            .get_resource::<WorldOrigin>()
            .copied()
            .unwrap_or_default();
        let own = self.own_chassis(app);
        for id in &self.near {
            let Some(&e) = self.ids.get(id) else { continue };
            let Some(p) = self.remote.pose_at(*id, f64::from(t)) else {
                continue;
            };
            let state = |p: &crate::interp::Evaluated| BodyState {
                pos: origin.to_local(world_pos(p.pos)),
                rot: p.rot,
                lin_vel: p.vel,
                ang_vel: p.ang,
                sleeping: false,
            };
            let now = state(&p);
            let next = self
                .remote
                .pose_at(*id, f64::from(t + 1))
                .map_or(now, |n| state(&n));
            let closing = own.is_some_and(|o| {
                let to_own = Vec3::new(
                    (o.pos[0] - p.pos[0]) as f32,
                    0.0,
                    (o.pos[2] - p.pos[2]) as f32,
                )
                .normalize_or_zero();
                p.vel.dot(to_own) > PUSHING_MPS
            });
            let root = app
                .world
                .get_resource::<Vehicles>()
                .and_then(|vs| vs.0.iter().find(|v| v.entity == e))
                .map(|v| v.assembly.root);
            let d = drive.entry(*id).or_insert((Vec3::ZERO, u32::MAX));
            if let Some(root) = root
                && let Some(ph) = app.world.get_resource::<Physics>()
                && ph.world.body_exists(root)
                && !ph.world.is_kinematic(root)
                && d.1.wrapping_add(1) == t
            {
                let m = ph.world.body_mass_com(root).0.unwrap_or(0.0);
                let miss = p.vel - ph.world.body_state(root).lin_vel;
                d.0 += DRIVE_GAIN * m * miss / ph.cfg.dt;
                d.0 = d.0.clamp_length_max(m * DRIVE_MAX_ACCEL);
            }
            self.move_remote_to(app, e, &now, &next, closing);
            if !closing
                && let Some(root) = root
                && let Some(mut ph) = app.world.get_resource_mut::<Physics>()
                && ph.world.body_exists(root)
            {
                let at = ph.world.body_com(root);
                ph.world.apply_force_at(root, d.0, at);
                d.1 = t;
            }
        }
        self.drive = drive;
    }

    fn pose_remotes(&self, app: &mut App, poses: &[(NetId, crate::interp::RemotePose)]) {
        let origin = app
            .world
            .get_resource::<WorldOrigin>()
            .copied()
            .unwrap_or_default();
        for (id, pose) in poses {
            let Some(&e) = self.ids.get(id) else { continue };
            if Some(*id) == self.own || self.near.contains(id) {
                continue;
            }
            let local = origin.to_local(world_pos(pose.pos));
            let vel = self
                .remote
                .get(*id)
                .and_then(|v| v.buffer.newest())
                .map_or(Vec3::ZERO, |s| s.vel);
            self.move_remote(
                app,
                e,
                &BodyState {
                    pos: local,
                    rot: pose.chassis_rot,
                    lin_vel: vel,
                    ang_vel: Vec3::ZERO,
                    sleeping: true,
                },
            );
        }
    }

    /// The server's exact chassis at `own.tick`: corrects when the
    /// prediction is off by more than the thresholds.
    fn reconcile(&mut self, app: &mut App, own: &OwnVehicleState) {
        let _sp = fate_core::prof::span("net reconcile");
        let Some(e) = self.own_entity() else { return };
        let Some(b) = own.bodies.first() else { return };
        let s = own.tick;
        let now = app.tick().0;
        let server_world = WorldPos::new(
            glam::I64Vec3::new(
                i64::from(own.chunk[0]),
                i64::from(own.chunk[1]),
                i64::from(own.chunk[2]),
            ),
            Vec3::from_array(b.local),
        );
        let server = {
            let a = |k: usize| {
                server_world.chunk[k] as f64 * f64::from(fate_core::CHUNK_SIZE)
                    + f64::from(server_world.local[k])
            };
            Chassis {
                pos: [a(0), a(1), a(2)],
                rot: Quat::from_array(b.rot),
                vel: Some(Vec3::from_array(b.lin_vel)),
                ..Default::default()
            }
        };
        if s > now {
            return;
        }
        let Some(slot) = self.ring.get(s) else { return };
        let pcfg = if self.near.is_empty() {
            std::borrow::Cow::Borrowed(&self.pcfg)
        } else {
            std::borrow::Cow::Owned(self.pcfg.touching())
        };
        if !slot.chassis.needs_correction(&server, &pcfg) {
            return;
        }
        // Drawn pose before, for the smoothing offset.
        let before = self.own_chassis(app).unwrap_or_default();
        // Find the nearest stored snapshot at or before `s`.
        let mut snap_tick = s;
        let state = loop {
            if let Some(st) = self.ring.get(snap_tick).and_then(|sl| sl.state.clone()) {
                break st;
            }
            if snap_tick == 0 || s - snap_tick >= REWIND_SNAPSHOT_STRIDE {
                return;
            }
            snap_tick -= 1;
        };
        // A vehicle respawned or a pickup went since: the server's next state
        // corrects from a newer snapshot.
        if !state.fits(&app.world) {
            return;
        }
        rewind::load(&mut app.world, &state);
        for t in snap_tick..s {
            let input = self.ring.get(t).map_or(self.hold, |x| x.input);
            self.step(app, input);
        }
        let origin = app
            .world
            .get_resource::<WorldOrigin>()
            .copied()
            .unwrap_or_default();
        Self::move_vehicle(
            app,
            e,
            &BodyState {
                pos: origin.to_local(server_world),
                rot: Quat::from_array(b.rot),
                lin_vel: Vec3::from_array(b.lin_vel),
                ang_vel: Vec3::from_array(b.ang_vel),
                sleeping: false,
            },
        );
        let err = self.replay(app, s, now, &before);
        self.overlay.corrections += 1;
        self.overlay.last_error_m = err;
        self.corrections_at.push(self.last_ping_us.unwrap_or(0));
    }

    /// Steps again from `from` (its state loaded) to `now` on the inputs the
    /// ring holds, and smooths the drawn own vehicle from `before`; returns
    /// how far it moved, m.
    fn replay(&mut self, app: &mut App, from: u32, now: u32, before: &Chassis) -> f32 {
        for t in from..now {
            let input = self.ring.get(t).map_or(self.hold, |x| x.input);
            self.step(app, input);
        }
        let after = self.own_chassis(app).unwrap_or_default();
        let err = Vec3::new(
            (before.pos[0] - after.pos[0]) as f32,
            (before.pos[1] - after.pos[1]) as f32,
            (before.pos[2] - after.pos[2]) as f32,
        );
        // On top of what is still being smoothed away.
        let pos = self.smoother.pos + err;
        self.smoother = if pos.length() > self.pcfg.snap_m {
            Smoother::default()
        } else {
            Smoother {
                pos,
                rot: (self.smoother.rot * before.rot * after.rot.inverse()).normalize(),
            }
        };
        err.length()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{EntityKind, EntityState, NetEntity};
    use crate::session::{Observer, ServerConn};

    /// The match clock follows the server's phase, not the scene's own.
    #[test]
    fn the_match_clock_is_the_servers() {
        let mut host = fate_game::sim_host::SimHost::new("test.lagcomp.strafe", 1).expect("scene");
        let mut np = NetPlay::new(2, InputFrame::default());
        assert!(!np.match_clock(500).live(500), "nothing said yet");
        np.on_event(
            &mut host.app,
            &Event::MatchPhase {
                playing_from: 600,
                playing_until: Some(900),
            },
        );
        let live = |t| np.match_clock(t).live(t);
        assert_eq!([599, 600, 899, 900].map(live), [false, true, true, false]);
    }

    /// A snapshot that arrives before JoinAccepted does not make the own
    /// vehicle a remote one.
    #[test]
    fn a_snapshot_before_the_join_draws_no_own_vehicle() {
        let cfg = NetConfig::builtin();
        let mut host = fate_game::sim_host::SimHost::new("test.lagcomp.strafe", 1).expect("scene");
        let mut np = NetPlay::new(2, InputFrame::default());
        let mut server = ServerConn::new(&cfg);
        let world: Vec<NetEntity> = (0..2)
            .map(|i| {
                let s = EntityState {
                    id: NetId(i),
                    kind: EntityKind::Vehicle,
                    ..Default::default()
                };
                NetEntity::quantise(&s, &cfg)
            })
            .collect();
        let mut send = |np: &mut NetPlay, tick: u32| {
            let mut out = Vec::new();
            server.write_snapshot(tick, &world, &Observer::default(), &cfg, &mut out);
            for d in &out {
                np.on_datagram(d, u64::from(tick) * 16_667);
            }
        };
        send(&mut np, 2);
        assert_eq!(np.remote.len(), 0, "nothing before the join");
        np.on_event(
            &mut host.app,
            &Event::JoinAccepted {
                player_id: 0,
                own_net_id: NetId(0),
                tick: 2,
                world_seed: 1,
                activity_cfg: String::new(),
            },
        );
        send(&mut np, 4);
        assert_eq!(np.remote.len(), 1);
        assert!(
            np.remote.get(NetId(0)).is_none(),
            "the own vehicle is no remote"
        );
        assert!(np.remote.get(NetId(1)).is_some());
    }

    /// Every correction runs the ticks since the server's state again. When a
    /// slow frame lets several states queue up, only the newest corrects, or
    /// the next frame would be slower still, until the client stops drawing.
    #[test]
    fn queued_server_states_make_one_correction() {
        let cfg = NetConfig::builtin();
        let mut host = fate_game::sim_host::SimHost::new("test.lagcomp.strafe", 1).expect("scene");
        let mut np = NetPlay::new(2, InputFrame::default());
        let mut server = ServerConn::new(&cfg);
        np.on_event(
            &mut host.app,
            &Event::JoinAccepted {
                player_id: 0,
                own_net_id: NetId(0),
                tick: 0,
                world_seed: 1,
                activity_cfg: String::new(),
            },
        );
        np.on_event(
            &mut host.app,
            &Event::MatchPhase {
                playing_from: 5,
                playing_until: None,
            },
        );
        let us = |frame: u64| 1_000_000 + frame * 16_667;
        let sync = crate::messages::TimeSync {
            server_tick: 10,
            server_time_us: 0,
            echo_client_time_us: us(0) as u32,
        };
        np.on_datagram(&server.write_time_sync(&sync, &cfg), us(0));
        for f in 0..40 {
            np.frame(&mut host.app, us(f), 1.0 / 60.0, InputFrame::default());
        }
        assert_eq!(np.overlay.corrections, 0);
        let now = host.app.tick().0;
        // Five states, each 3 m from what was predicted; the last is late.
        for tick in [now - 12, now - 10, now - 8, now - 6, now - 9] {
            let p = np.predicted(tick).expect("in the ring");
            let size = f64::from(fate_core::CHUNK_SIZE);
            let at = [p.pos[0], p.pos[1] + 3.0, p.pos[2]];
            let chunk = at.map(|v| (v / size).floor());
            let own = OwnVehicleState {
                tick,
                chunk: chunk.map(|c| c as i16),
                bodies: vec![crate::messages::BodyState {
                    local: std::array::from_fn(|k| (at[k] - chunk[k] * size) as f32),
                    rot: p.rot.to_array(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            np.on_datagram(&server.write_own_state(&own, &cfg), us(40));
        }
        assert_eq!(np.pending_own.as_ref().map(|o| o.tick), Some(now - 6));
        np.frame(&mut host.app, us(40), 1.0 / 60.0, InputFrame::default());
        assert_eq!(np.overlay.corrections, 1);
        assert!(np.pending_own.is_none());
    }
}
