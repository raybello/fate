//! The authoritative tick.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use bevy_ecs::message::{MessageCursor, Messages};
use bevy_ecs::prelude::{Entity, World};
use fate_core::{InputFrame, TICK_HZ};
use fate_game::activity::{self, ActivityDef, MatchClock};
use fate_game::brawl::BrawlRun;
use fate_game::damage::VehicleWrecked;
use fate_game::garage::Loadout;
use fate_game::garage::store::Keys;
use fate_game::lag_comp::{LagHistory, apply_rewinds};
use fate_game::match_vehicle;
use fate_game::quarry::QuarryRun;
use fate_game::replicate::{NetIds, replica_hashes, replicas};
use fate_game::sim_host::SimHost;
use fate_game::vehicle::{BUTTON_HANDBRAKE, DriverInput, Vehicles};
use fate_game::weapons::{KILL_CREDIT_TICKS, LastHits, Team};
use fate_net::activity::{ActivityPhase, ActivityState, PlayerLine, TeamScore};
use fate_replay::{Checkpoint, HashLine, Header, Recorder, Replay, SessionEvent, SessionKind};

use crate::aim_watch::AimWatch;
use crate::clock::{TickTimer, TickTimes};
use crate::input_queue::{InputQueue, InputStats};
use crate::lagcomp::LagComp;
use crate::lifecycle::EndReason;
use crate::lifecycle::{Census, Lifecycle, Phase, ticks};
use crate::link::{Link, LinkEvent, Reply, SlotLoadout, Snapshot};
use crate::metrics::{Sample, Shared};
use crate::rules::{ActivityEvent, ActivityRules, MatchResults, Party, PlayerResult, rules_for};
use crate::session::{Pass, Refusal, Sessions, Slot, Token};

/// Players an instance holds at most (design plan).
pub const MAX_PLAYERS: usize = 30;
pub use fate_game::replicate::SNAPSHOT_EVERY;
/// Ticks between recorded state hashes (07b §9).
pub const HASH_EVERY: u32 = 60;
/// Ticks between metric samples.
const METRICS_EVERY: u32 = TICK_HZ;

/// The input of a vehicle nobody controls right now: before the match, after
/// it, and while its player is away.
pub const HOLD: InputFrame = InputFrame {
    throttle: 0,
    brake: 255,
    steer: 0,
    buttons: BUTTON_HANDBRAKE,
    aim_yaw: 0,
    aim_pitch: 0,
    aim_range: 0,
};

/// One activity instance.
pub struct ActivityServer {
    id: String,
    host: SimHost,
    lifecycle: Lifecycle,
    sessions: Sessions,
    rules: Box<dyn ActivityRules>,
    queues: Vec<InputQueue>,
    aims: AimWatch,
    lag: LagComp,
    aim_snaps: u64,
    wrecks: MessageCursor<VehicleWrecked>,
    net_wrecks: MessageCursor<VehicleWrecked>,
    hits: MessageCursor<fate_game::weapons::HitEvent>,
    pending_hits: Vec<(Entity, Entity, usize, f32)>,
    pending_wrecks: Vec<Entity>,
    late_join: bool,
    /// A player came in after the match started: the next snapshot carries
    /// the world for them (FATE-57).
    world_wanted: bool,
    events: Vec<LinkEvent>,
    recorder: Recorder,
    hashes: Vec<HashLine>,
    metrics: Option<Shared>,
    /// Slots whose vehicle was wrecked while the match ran (FATE-61).
    wrecked: BTreeSet<usize>,
    /// Ticks the match ran.
    played: u32,
    /// The replay is a match replay (FATE-64): joins, leaves and
    /// checkpoints go in its match log.
    match_replay: bool,
    /// The account last seated in each slot, for the match log.
    seated: Vec<u64>,
    /// Time spent on the match log's checkpoints, for the recording cost.
    pub checkpoint_time: std::time::Duration,
    activity: String,
    /// Who played each slot. They stay when their slot is given up during
    /// the match: leaving does not take anyone off the report.
    seats: Vec<Option<Pass>>,
    started: Option<u32>,
    ended: Option<(u32, EndReason)>,
    /// The vehicles players brought, in the order they were built.
    loadouts: Arc<Vec<SlotLoadout>>,
    /// The scene's vehicle of each slot whose vehicle was replaced, for the
    /// next player if that one leaves before the start.
    scene_vehicles: BTreeMap<usize, Loadout>,
    /// Slots whose player brought a vehicle and drives another: losing that
    /// one costs them nothing.
    stand_ins: BTreeSet<usize>,
    /// Only armed vehicles may enter.
    armed_only: bool,
    /// How long each tick took.
    pub times: TickTimes,
}

/// One seated player at the end, for the match report (FATE-61).
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    /// The slot.
    pub slot: usize,
    /// Who sat there: the account in their join token.
    pub token: Token,
    /// Their team, if the activity has teams.
    pub team: Option<u8>,
    /// Their score from the activity's rules.
    pub score: f32,
    /// Still connected at the end.
    pub connected: bool,
    /// The vehicle they brought was wrecked during the match. (It is their
    /// first; every later one is a stand-in, and so is the first when the
    /// one they brought could not play.)
    pub wrecked: bool,
    /// The vehicle they brought, by its id in the meta store.
    pub vehicle: Option<u64>,
    /// The role they played, if the activity has roles.
    pub role: Option<&'static str>,
    /// Their place, if the activity's rules rank them.
    pub placement: Option<u32>,
}

impl ActivityServer {
    /// Hosts activity `id` (`data/activities`), or scenario `id` as a free
    /// run with no match around it.
    pub fn new(id: &str, seed: u64) -> Result<Self, String> {
        let def = activity::find(id).ok_or_else(|| format!("no activity {id:?}"))?;
        let mut server = Self::with_rules(&def, rules_for(&def), seed)?;
        // A Quarry Rush scene hosted as a free run plays its own rules.
        if def.quarry.is_none()
            && let Some(run) = server.host.app.world.get_resource::<QuarryRun>()
        {
            server.rules = Box::new(crate::rules::QuarryRules::new(run.def.clone()));
        }
        Ok(server)
    }

    /// Hosts `def` under `rules`.
    pub fn with_rules(
        def: &ActivityDef,
        rules: Box<dyn ActivityRules>,
        seed: u64,
    ) -> Result<Self, String> {
        let mut host = SimHost::headless(&def.scenario, seed)
            .ok_or_else(|| format!("{}: no scenario {:?}", def.id, def.scenario))?;
        // The server drives the scene's match clock, and the scene plays the
        // rules of the activity it hosts.
        let world = &mut host.app.world;
        if let Some(mut clock) = world.get_resource_mut::<MatchClock>() {
            clock.server = true;
        }
        if let (Some(q), Some(mut run)) = (&def.quarry, world.get_resource_mut::<QuarryRun>()) {
            run.def = q.clone();
        }
        if let (Some(b), Some(mut run)) = (&def.brawl, world.get_resource_mut::<BrawlRun>()) {
            run.def = b.clone();
            run.per_wreck = def.score.wreck;
        }
        let players = usize::from(host.players());
        if players > MAX_PLAYERS {
            return Err(format!(
                "{} has {players} players; an instance holds {MAX_PLAYERS}",
                def.scenario
            ));
        }
        let recorder = Recorder::new(Header {
            build_hash: [0; 20],
            seed,
            scenario: def.scenario.clone(),
            tick_rate: TICK_HZ as u16,
            start_tick: 0,
            player_count: host.players(),
        });
        let sessions = Sessions::new(slot_teams(&host, players), ticks(def.reconnect_s));
        Ok(Self {
            id: def.id.clone(),
            host,
            lifecycle: Lifecycle::new(def),
            sessions,
            rules,
            queues: vec![InputQueue::default(); players],
            aims: AimWatch::new(def.aim_snap, players),
            lag: LagComp::new(players),
            aim_snaps: 0,
            wrecks: MessageCursor::default(),
            net_wrecks: MessageCursor::default(),
            hits: MessageCursor::default(),
            pending_hits: Vec::new(),
            pending_wrecks: Vec::new(),
            late_join: def.late_join,
            world_wanted: false,
            events: Vec::new(),
            recorder,
            hashes: Vec::new(),
            metrics: None,
            wrecked: BTreeSet::new(),
            played: 0,
            match_replay: false,
            seated: vec![0; players],
            checkpoint_time: std::time::Duration::ZERO,
            activity: def.id.clone(),
            seats: vec![None; players],
            started: None,
            ended: None,
            loadouts: Arc::default(),
            scene_vehicles: BTreeMap::new(),
            stand_ins: BTreeSet::new(),
            armed_only: def.brawl.as_ref().is_some_and(|b| b.armed_only),
            times: TickTimes::default(),
        })
    }

    /// Starts as soon as `players` have joined, and waits for no more than
    /// that: matchmaking knows who is coming (FATE-60).
    pub fn expect_players(&mut self, players: usize) {
        self.lifecycle.expect_players(players);
    }

    /// Records a match replay (format version 4, or 6 when the scene has a
    /// match clock, FATE-64): `match_id` of
    /// activity `id`, whose settings hash to `config_hash`. Joins, leaves and
    /// a checkpoint every [`HASH_EVERY`] ticks go in its match log, so
    /// `fate-tools replay verify` can check it with no `.hashes` file.
    pub fn record_match(&mut self, match_id: u64, id: &str, config_hash: u64) {
        self.recorder.start_match(match_id, id, config_hash);
        // Where the clock starts, so a replay that ends before the match
        // runs holds one too.
        if let Some(clock) = self.host.app.world.get_resource::<MatchClock>() {
            self.recorder.record_clock(self.host.tick().0, clock);
        }
        self.match_replay = true;
    }

    fn log_session(&mut self, tick: u32, slot: usize, kind: SessionKind) {
        if self.match_replay {
            self.recorder.record_session(SessionEvent {
                tick,
                slot: slot as u8,
                account: self.seated[slot],
                kind,
            });
        }
    }

    /// Publishes metrics to `shared` once a second.
    pub fn publish_to(&mut self, shared: Shared) {
        self.metrics = Some(shared);
    }

    /// Player slots.
    pub fn players(&self) -> usize {
        self.queues.len()
    }

    /// Who sits where.
    pub fn sessions(&self) -> &Sessions {
        &self.sessions
    }

    /// Where the match is.
    pub fn phase(&self) -> Phase {
        self.lifecycle.phase()
    }

    /// Whether the instance is done.
    pub fn closed(&self) -> bool {
        matches!(self.phase(), Phase::Closed { .. })
    }

    /// Scores by player slot.
    pub fn scores(&self) -> Vec<f32> {
        (0..self.players()).map(|s| self.rules.score(s)).collect()
    }

    /// Seconds the match ran (the Running phase).
    pub fn played_s(&self) -> u32 {
        self.played / TICK_HZ
    }

    /// Everyone who had a slot, with their score: the match report's lines.
    pub fn standings(&self) -> Vec<Standing> {
        self.seats
            .iter()
            .zip(self.sessions.slots())
            .enumerate()
            .filter_map(|(slot, (seat, s))| {
                let pass = seat.as_ref()?;
                let connected = matches!(s, Slot::Connected { .. });
                Some(Standing {
                    slot,
                    token: pass.token,
                    vehicle: pass.vehicle,
                    role: self.rules.role(slot),
                    placement: self.rules.placement(slot),
                    team: self.sessions.team(slot),
                    score: self.rules.score(slot),
                    connected,
                    wrecked: self.wrecked.contains(&slot),
                })
            })
            .collect()
    }

    /// The numbers behind the score of the player in `slot`, if the
    /// activity keeps any.
    pub fn metrics(&self, slot: usize) -> Option<serde_json::Value> {
        self.rules.metrics(&self.host.app.world, slot)
    }

    /// The role the player in `slot` played, if the activity has roles.
    pub fn role(&self, slot: usize) -> Option<&'static str> {
        self.rules.role(slot)
    }

    /// Aim snaps logged.
    pub fn aim_snaps(&self) -> u64 {
        self.aim_snaps
    }

    /// The next tick to run, which is also how many have run.
    pub fn next_tick(&self) -> u32 {
        self.host.tick().0
    }

    /// The simulation, to read.
    pub fn host(&self) -> &SimHost {
        &self.host
    }

    /// The simulation, to set a scene up in tests and benchmarks. A match
    /// changed through it no longer replays from its recorded inputs.
    pub fn host_mut(&mut self) -> &mut SimHost {
        &mut self.host
    }

    /// Input counters by player slot.
    pub fn input_stats(&self) -> Vec<InputStats> {
        self.queues.iter().map(|q| q.stats).collect()
    }

    /// Runs one tick: take in what arrived, move the match on, step on each
    /// player's input for this tick, log it, score it, and send a snapshot
    /// on even ticks. Does nothing once closed.
    pub fn tick(&mut self, link: &mut impl Link) {
        self.step(link, false);
    }

    /// Run one server interval. Before the first join only the lobby
    /// clock runs. Replays start with the first simulated input at tick 0.
    pub fn poll_tick(&mut self, link: &mut impl Link) {
        self.step(link, true);
    }

    fn step(&mut self, link: &mut impl Link, park_empty: bool) {
        let timer = TickTimer::start();
        let t = self.next_tick();
        self.take_in(t, link);
        if park_empty
            && t == 0
            && self.players() > 0
            && self.sessions.occupied() == 0
            && self.lifecycle.wait_for_first_join()
        {
            self.times.record(timer.stop());
            if self.times.count().is_multiple_of(u64::from(METRICS_EVERY)) {
                self.publish(link);
            }
            return;
        }
        self.move_on(t);
        if self.closed() {
            self.publish(link);
            return;
        }
        let playing = self.phase().playing();
        let inputs = self.inputs(t, playing);
        self.recorder.record(t, &inputs);
        self.set_rewind(t);
        self.host.step(inputs);
        let done = t + 1;
        let world = &mut self.host.app.world;
        if let Some(terrain) = world.get_resource::<fate_game::terrain::Terrain>() {
            self.recorder.record_events(t, terrain.events_at(t));
        }
        LagHistory::record(world, done);
        for e in wrecks(world, &mut self.wrecks, t) {
            if playing {
                let ActivityEvent::Wrecked { victim, .. } = &e;
                self.wrecked
                    .extend(victim.slot.filter(|s| !self.stand_ins.contains(s)));
                self.rules.on_event(&e);
            }
        }
        if playing {
            self.played += 1;
        }
        if playing {
            self.rules.on_tick(t, world);
        }
        // Hits and wrecks for the players' worlds (FATE-57).
        if let Some(m) = world.get_resource::<Messages<fate_game::weapons::HitEvent>>() {
            for h in self.hits.read(m) {
                self.pending_hits
                    .push((h.shooter, h.target_vehicle, h.part, h.damage));
            }
        }
        if let Some(m) = world.get_resource::<Messages<VehicleWrecked>>() {
            for w in self.net_wrecks.read(m) {
                self.pending_wrecks.push(w.vehicle);
            }
        }
        if done.is_multiple_of(SNAPSHOT_EVERY) {
            let changes = NetIds::update(world);
            let (hits, wrecked) = {
                let ids = world.resource::<NetIds>();
                let hits = self
                    .pending_hits
                    .drain(..)
                    .filter_map(|(s, t, part, damage)| {
                        Some(crate::link::NetHit {
                            shooter: ids.id(s)?,
                            target: ids.id(t)?,
                            part,
                            damage,
                        })
                    })
                    .collect();
                let wrecked = self
                    .pending_wrecks
                    .drain(..)
                    .filter_map(|e| ids.id(e))
                    .collect();
                (hits, wrecked)
            };
            let replicas = replicas(world);
            let activity = Arc::new(self.activity_state());
            link.send(&Arc::new(Snapshot {
                tick: done,
                phase: self.lifecycle.phase(),
                playing: self.lifecycle.playing(),
                changes,
                replicas,
                hits,
                wrecked,
                world: std::mem::take(&mut self.world_wanted)
                    .then(|| Arc::new(fate_game::rewind::capture_world(&self.host.app.world))),
                loadouts: self.loadouts.clone(),
                activity,
            }));
        }
        if done.is_multiple_of(HASH_EVERY) {
            let hash = self.host.hash();
            self.hashes.push(HashLine { tick: done, hash });
            if self.match_replay {
                let t0 = Instant::now();
                self.recorder.record_checkpoint(Checkpoint {
                    tick: done,
                    hash,
                    objects: replica_hashes(&self.host.app.world),
                });
                self.checkpoint_time += t0.elapsed();
            }
        }
        let mut cost = timer.stop();
        cost.boosted = self
            .host
            .app
            .world
            .get_resource::<Vehicles>()
            .map_or(0, |v| {
                v.0.iter().filter(|v| v.boost_left > 0).count() as u32
            });
        self.times.record(cost);
        if done.is_multiple_of(METRICS_EVERY) {
            self.publish(link);
        }
    }

    /// Joins, losses and inputs since the last tick.
    fn take_in(&mut self, t: u32, link: &mut impl Link) {
        link.receive(&mut self.events);
        for e in std::mem::take(&mut self.events) {
            match e {
                LinkEvent::Join { conn, pass } => {
                    let phase = self.phase();
                    let open = phase.open() || (self.late_join && phase.playing());
                    let account = pass.token.0;
                    match self.sessions.join(conn, &pass, t, open) {
                        Ok((joined, replaced)) => {
                            // Not when they come back: that could go on.
                            if !joined.rejoined {
                                self.lifecycle.joined(t);
                            }
                            self.seated[joined.slot] = account;
                            self.log_session(t, joined.slot, SessionKind::Join);
                            let notice = if joined.rejoined {
                                None
                            } else {
                                let n = self.seat_vehicle(t, joined.slot, &pass);
                                self.seats[joined.slot] = Some(pass);
                                n
                            };
                            // In after the start (late, or back within the
                            // grace window): they need the world as it is.
                            if phase.playing() {
                                self.world_wanted = true;
                            }
                            self.queues[joined.slot].clear();
                            self.aims.reset(joined.slot);
                            self.lag.reset(joined.slot);
                            if let Some(old) = replaced {
                                link.reply(old, Reply::Refused(Refusal::Replaced));
                            }
                            tracing::info!(
                                tick = t,
                                slot = joined.slot,
                                rejoined = joined.rejoined,
                                "player joined"
                            );
                            link.reply(conn, Reply::Accepted(joined));
                            if let Some(text) = notice {
                                link.reply(conn, Reply::Notice(text));
                            }
                        }
                        Err(why) => {
                            tracing::info!(tick = t, ?why, "join refused");
                            link.reply(conn, Reply::Refused(why));
                        }
                    }
                }
                LinkEvent::Lost(conn) => {
                    if let Some(slot) = self.sessions.lost(conn, t) {
                        self.log_session(t, slot, SessionKind::Lost);
                        tracing::info!(tick = t, slot, "player dropped");
                    }
                }
                LinkEvent::Input(conn, p) => {
                    let Some(slot) = self.sessions.slot_of(conn) else {
                        continue;
                    };
                    self.lag
                        .note(slot, p.first_tick, p.frames.len(), p.view_tick, p.rtt_ms);
                    for (k, f) in (0u32..).zip(p.frames) {
                        let Some(tick) = p.first_tick.checked_add(k) else {
                            break;
                        };
                        self.queues[slot].push(tick, f, t);
                    }
                }
            }
        }
    }

    /// Gives a player who takes `slot` on tick `t` the vehicle in their join
    /// token, or the scene's own when they brought none or it cannot play.
    /// The same before the start and after it, for a late joiner: the
    /// vehicle is built before tick `t` in every world and the replay.
    /// Returns what to tell them.
    fn seat_vehicle(&mut self, t: u32, slot: usize, pass: &Pass) -> Option<String> {
        self.stand_ins.remove(&slot);
        let refused = match (&pass.brought, pass.vehicle) {
            (Some(b), _) => {
                let name = b.vehicle.name.clone();
                match match_vehicle::loadout_for(Keys::solo(), b, self.armed_only)
                    .map_err(|e| e.to_string())
                    .and_then(|l| self.bring(t, slot, l))
                {
                    Ok(()) => return None,
                    Err(why) => format!("{name} cannot play: {why}"),
                }
            }
            (None, Some(_)) => "Your vehicle is not in your garage in working order".into(),
            (None, None) => {
                self.scene_vehicle(t, slot);
                let world = &mut self.host.app.world;
                let e = match_vehicle::vehicle_of(world, slot)
                    .map(|v| world.resource::<Vehicles>().0[v].entity);
                if let (Some(e), Some(mut run)) = (e, world.get_resource_mut::<BrawlRun>()) {
                    run.own.insert(slot, e);
                }
                return None;
            }
        };
        tracing::warn!(tick = t, slot, why = %refused, "the player's vehicle is not used");
        self.scene_vehicle(t, slot);
        // Not theirs, so no wreck of it is theirs for good.
        self.stand_ins.insert(slot);
        if let Some(mut run) = self.host.app.world.get_resource_mut::<BrawlRun>() {
            run.own.remove(&slot);
        }
        Some(format!("{refused}. You drive a stock vehicle."))
    }

    /// Puts the scene's vehicle back in `slot` if a player who left had
    /// brought theirs, so the next player of the slot never inherits it.
    fn scene_vehicle(&mut self, t: u32, slot: usize) {
        if let Some(l) = self.scene_vehicles.get(&slot).cloned()
            && let Err(why) = self.bring(t, slot, l)
        {
            tracing::error!(slot, why, "the scene's vehicle did not come back");
        }
    }

    /// Builds `loadout` for `slot` and records it for the clients and the
    /// replay.
    fn bring(&mut self, t: u32, slot: usize, loadout: Loadout) -> Result<(), String> {
        let world = &mut self.host.app.world;
        if let Entry::Vacant(e) = self.scene_vehicles.entry(slot)
            && let Some(l) = match_vehicle::vehicle_of(world, slot)
                .and_then(|v| fate_game::garage::loadout_from_world(world, v))
        {
            e.insert(l);
        }
        match_vehicle::bring(world, slot, &loadout).map_err(|e| e.to_string())?;
        tracing::info!(tick = t, slot, vehicle = %loadout.vehicle, "the player's vehicle");
        self.recorder.record_loadout(t, slot as u8, &loadout);
        Arc::make_mut(&mut self.loadouts).push(SlotLoadout { slot, loadout });
        Ok(())
    }

    /// What the activity's HUD shows now (FATE-63): the phase, a line per
    /// player slot, and what the rules add. Every team a player is on has a
    /// score, zero until it scores.
    pub fn activity_state(&self) -> ActivityState {
        let world = &self.host.app.world;
        let (phase, until) = match self.phase() {
            Phase::Lobby { until } => (ActivityPhase::Lobby, Some(until)),
            Phase::Countdown { until } => (ActivityPhase::Countdown, Some(until)),
            Phase::Running { until } => (ActivityPhase::Running, until),
            Phase::Ended { until, .. } => (ActivityPhase::Ended, Some(until)),
            Phase::Closed { .. } => (ActivityPhase::Closed, None),
        };
        // Each player's team, from the replicated vehicles they drive.
        let mut teams = [None; MAX_PLAYERS];
        if let Some(ids) = world.get_resource::<NetIds>() {
            for (_, e, _) in ids.iter() {
                if let (Some(d), Some(t)) = (world.get::<DriverInput>(e), world.get::<Team>(e))
                    && let Some(slot) = teams.get_mut(d.0)
                {
                    *slot = Some(t.0);
                }
            }
        }
        let mut state = ActivityState {
            activity: self.id.clone(),
            phase,
            phase_until: until,
            players: self
                .sessions
                .slots()
                .iter()
                .enumerate()
                .map(|(slot, s)| PlayerLine {
                    slot: slot as u8,
                    team: teams[slot],
                    role: None,
                    contribution: self.rules.score(slot).round() as i32,
                    kills: 0,
                    deaths: 0,
                    connected: matches!(s, Slot::Connected { .. }),
                })
                .collect(),
            ..Default::default()
        };
        self.rules.hud_state(&mut state);
        let on_teams: Vec<u8> = state.players.iter().filter_map(|p| p.team).collect();
        for t in on_teams {
            if !state.teams.iter().any(|s| s.team == t) {
                state.teams.push(TeamScore { team: t, score: 0 });
            }
        }
        state.teams.sort_by_key(|t| t.team);
        if matches!(phase, ActivityPhase::Ended | ActivityPhase::Closed)
            && state.winner_team.is_none()
        {
            let best = state.teams.iter().map(|t| t.score).max();
            let top: Vec<u8> = state
                .teams
                .iter()
                .filter(|t| Some(t.score) == best)
                .map(|t| t.team)
                .collect();
            if let [only] = top[..] {
                state.winner_team = Some(only);
            }
        }
        state
    }

    /// Gives up slots past their grace and enters the phase of tick `t`.
    fn move_on(&mut self, t: u32) {
        for slot in self.sessions.expire(t) {
            self.log_session(t, slot, SessionKind::Left);
            tracing::info!(tick = t, slot, "player did not come back");
            if self.started.is_none() {
                self.seats[slot] = None;
            }
        }
        let census = Census {
            slots: self.sessions.slots().len(),
            connected: self.sessions.connected(),
            occupied: self.sessions.occupied(),
            decided: self.rules.is_over(),
        };
        for p in self.lifecycle.advance(t, census) {
            tracing::info!(tick = t, phase = ?p, "match phase");
            let world = &mut self.host.app.world;
            if let Some(mut clock) = world.get_resource_mut::<MatchClock>() {
                match p {
                    Phase::Running { .. } => {
                        clock.running_from = Some(t);
                        clock.players = census.connected;
                    }
                    Phase::Ended { .. } | Phase::Closed { .. } => clock.over = true,
                    _ => {}
                }
                self.recorder.record_clock(t, &clock);
            }
            if matches!(p, Phase::Running { .. }) {
                self.started = Some(t);
            }
            if let Phase::Ended { reason, .. } | Phase::Closed { reason } = p
                && self.ended.is_none()
            {
                self.ended = Some((t, reason));
            }
        }
    }

    /// What the match came to, for the report (FATE-61): every slot that
    /// was taken, with its score, role and whether its player was there at
    /// the end. `None` until the match has ended.
    pub fn results(&self) -> Option<MatchResults> {
        let (tick, reason) = self.ended?;
        let played = self.started.map_or(0, |s| tick.saturating_sub(s));
        let (outcome, drop_scale) = self
            .rules
            .outcome()
            .map_or((None, 1.0), |(o, s)| (Some(o), s));
        Some(MatchResults {
            activity: self.activity.clone(),
            reason,
            played_s: played as f32 / TICK_HZ as f32,
            outcome,
            drop_scale,
            players: self
                .standings()
                .into_iter()
                .map(|s| PlayerResult {
                    slot: s.slot,
                    role: s.role,
                    contribution: s.score,
                    completed: s.connected,
                    placement: s.placement,
                    wrecked_for_good: self.rules.wrecked_for_good(s.slot),
                })
                .collect(),
        })
    }

    /// What each slot does on tick `t`.
    fn inputs(&mut self, t: u32, playing: bool) -> Vec<InputFrame> {
        let mut out = Vec::with_capacity(self.queues.len());
        for (i, (q, s)) in self
            .queues
            .iter_mut()
            .zip(self.sessions.slots())
            .enumerate()
        {
            if !matches!(s, Slot::Connected { .. }) {
                out.push(HOLD);
                continue;
            }
            // Taken in every phase, so nothing queued early runs late.
            let f = q.take(t);
            if let Some(snap) = self.aims.note(i, t, &f) {
                self.aim_snaps += 1;
                tracing::warn!(
                    tick = snap.tick,
                    slot = snap.slot,
                    deg_per_s = snap.deg_per_s,
                    "aim snap"
                );
            }
            out.push(if playing { f } else { HOLD });
        }
        out
    }

    /// Lag compensation (FATE-59): each player's vehicle judges its new
    /// rounds against the history at that player's view tick. Without any
    /// view tick nothing is inserted, and rounds see the vehicles as they
    /// are.
    /// A match replay records the decisions (slot, view tick), so playback
    /// and `replay verify` judge the same rounds the same way (FATE-64).
    fn set_rewind(&mut self, t: u32) {
        let world = &mut self.host.app.world;
        let mut q = world.query::<&DriverInput>();
        let mut slots: Vec<usize> = q.iter(world).map(|d| d.0).collect();
        slots.sort_unstable();
        let rewinds: Vec<(usize, u32)> = slots
            .into_iter()
            .filter_map(|slot| self.lag.rewind_tick(slot, t).map(|r| (slot, r)))
            .collect();
        apply_rewinds(world, &rewinds);
        if self.match_replay && !rewinds.is_empty() {
            self.recorder
                .record_rewinds(t, rewinds.iter().map(|&(s, r)| (s as u8, r)).collect());
        }
    }

    /// The lag compensation state.
    pub fn lag(&self) -> &LagComp {
        &self.lag
    }

    fn publish(&self, link: &impl Link) {
        let Some(shared) = &self.metrics else { return };
        let connected = self.sessions.connected();
        shared.publish(Sample {
            phase: self.phase().name(),
            players: connected,
            held: self.sessions.occupied() - connected,
            times: self.times.clone(),
            traffic: link.traffic(),
            inputs_late: self.queues.iter().map(|q| q.stats.late).sum(),
            inputs_repeated: self.queues.iter().map(|q| q.stats.repeated).sum(),
            aim_snaps: self.aim_snaps,
        });
    }

    /// The match so far as a replay, with the state hash every
    /// [`HASH_EVERY`] ticks. `fate-sim-run --replay --check` re-simulates it.
    pub fn finish(self) -> (Replay, Vec<HashLine>) {
        (self.recorder.finish(), self.hashes)
    }
}

/// The team of each player slot's vehicle.
fn slot_teams(host: &SimHost, players: usize) -> Vec<Option<u8>> {
    let mut teams = vec![None; players];
    for e in host.app.world.iter_entities() {
        if let (Some(slot), Some(team)) = (e.get::<DriverInput>(), e.get::<Team>())
            && let Some(t) = teams.get_mut(slot.0)
        {
            *t = Some(team.0);
        }
    }
    teams
}

/// The vehicles wrecked since the last call, with who earned each.
fn wrecks(
    world: &World,
    cursor: &mut MessageCursor<VehicleWrecked>,
    tick: u32,
) -> Vec<ActivityEvent> {
    let Some(m) = world.get_resource::<Messages<VehicleWrecked>>() else {
        return Vec::new();
    };
    let party = |e: Entity| Party {
        slot: world.get::<DriverInput>(e).map(|d| d.0),
        team: world.get::<Team>(e).map(|t| t.0),
    };
    cursor
        .read(m)
        .map(|w| ActivityEvent::Wrecked {
            victim: party(w.vehicle),
            by: world
                .get_resource::<LastHits>()
                .and_then(|l| l.0.get(&w.vehicle))
                .filter(|(_, at)| tick.saturating_sub(*at) <= KILL_CREDIT_TICKS)
                .map(|(shooter, _)| party(*shooter)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wreck_is_credited_to_the_last_shooter_for_five_seconds() {
        let mut w = World::new();
        w.init_resource::<Messages<VehicleWrecked>>();
        let shooter = w.spawn((DriverInput(0), Team(0))).id();
        let victim = w.spawn((DriverInput(4), Team(1))).id();
        let mut hits = LastHits::default();
        hits.0.insert(victim, (shooter, 100));
        w.insert_resource(hits);
        let mut cursor = MessageCursor::default();
        let party = |slot, team| Party {
            slot: Some(slot),
            team: Some(team),
        };
        for (tick, by) in [(400, Some(party(0, 0))), (401, None)] {
            w.write_message(VehicleWrecked {
                vehicle: victim,
                cause: fate_game::damage::WreckCause::Frame,
                tick,
            });
            let victim = party(4, 1);
            assert_eq!(
                wrecks(&w, &mut cursor, tick),
                [ActivityEvent::Wrecked { victim, by }]
            );
        }
        assert!(wrecks(&w, &mut cursor, 402).is_empty(), "each counts once");
    }
}
