//! What decides a match.

use std::collections::BTreeMap;

use bevy_ecs::prelude::World;
use fate_game::activity::MatchClock;
use fate_game::activity::{ActivityDef, ScoreDef};
use fate_game::ai::Drone;
use fate_game::brawl::{BrawlMetrics, BrawlRun};
use fate_game::quarry::{Outcome, QuarryDef, QuarryRun};
use fate_net::activity::{
    ActivityPhase, ActivityState, FEED_LINES, FeedLine, Quota, TeamScore, WaveClock,
};

/// Something the rules may score.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ActivityEvent {
    /// A vehicle was wrecked.
    Wrecked {
        /// Its player and team.
        victim: Party,
        /// Who gets the credit, if a recent hit earned it.
        by: Option<Party>,
    },
}

/// A vehicle's player slot and team.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Party {
    /// The player driving it.
    pub slot: Option<usize>,
    /// Its team.
    pub team: Option<u8>,
}

/// One player's line in [`MatchResults`].
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerResult {
    /// Their slot.
    pub slot: usize,
    /// The role they played, if the activity has roles.
    pub role: Option<&'static str>,
    /// Their score: the contribution loot is rolled from.
    pub contribution: f32,
    /// Still connected at the end.
    pub completed: bool,
    /// Their place, from 1, if the activity ranks (a team's players share
    /// it).
    pub placement: Option<u32>,
    /// Their own vehicle was wrecked and stays wrecked (FATE-46's rule, when
    /// the activity's wrecks persist).
    pub wrecked_for_good: bool,
}

/// What a match came to: the activity server's half of the match report
/// (FATE-61 signs it and rolls the loot).
#[derive(Clone, Debug, PartialEq)]
pub struct MatchResults {
    /// The activity's id.
    pub activity: String,
    /// Why it ended.
    pub reason: crate::lifecycle::EndReason,
    /// Time played, s.
    pub played_s: f32,
    /// The outcome's id, if the activity has outcomes.
    pub outcome: Option<&'static str>,
    /// Scale on the loot table's drop count.
    pub drop_scale: f32,
    /// Every slot a player took.
    pub players: Vec<PlayerResult>,
}

/// One activity's rules. The server calls them only while the match runs.
/// They must be deterministic: they see simulation state and nothing else.
pub trait ActivityRules: Send {
    /// Something happened this tick.
    fn on_event(&mut self, event: &ActivityEvent);
    /// After the tick's events.
    fn on_tick(&mut self, _tick: u32, _world: &World) {}
    /// The score of the player in `slot`.
    fn score(&self, slot: usize) -> f32;
    /// Whether the match is decided.
    fn is_over(&self) -> bool;
    /// Adds what the HUD shows to `state` (FATE-63). The server has filled
    /// the phase, and a line per player with their team, score and
    /// connection; the rules add team scores, roles, kills, the quota, the
    /// wave clock, the feed and their own fields. Called on snapshot ticks;
    /// it must not change the rules.
    fn hud_state(&self, _state: &mut ActivityState) {}
    /// The role the player in `slot` played, for the report, if the
    /// activity has roles.
    fn role(&self, _slot: usize) -> Option<&'static str> {
        None
    }
    /// The numbers behind the score of the player in `slot`, for the
    /// server's summary, if the activity keeps any.
    fn metrics(&self, _world: &World, _slot: usize) -> Option<serde_json::Value> {
        None
    }
    /// How the match came out for everyone, if the activity says: an id and
    /// the scale on the loot table's drop count (FATE-61 rolls it).
    fn outcome(&self) -> Option<(&'static str, f32)> {
        None
    }
    /// The place of the player in `slot`, from 1, if the activity ranks.
    fn placement(&self, _slot: usize) -> Option<u32> {
        None
    }
    /// Whether the player in `slot` loses their own vehicle for good.
    fn wrecked_for_good(&self, _slot: usize) -> bool {
        false
    }
}

/// The rules `def` plays by: Quarry Rush's if it has them, otherwise points
/// for wrecks.
pub fn rules_for(def: &ActivityDef) -> Box<dyn ActivityRules> {
    if let Some(q) = &def.quarry {
        Box::new(QuarryRules::new(q.clone()))
    } else if def.brawl.is_some() {
        Box::new(BrawlRules::new(def.score.to_win))
    } else {
        Box::new(WreckRules::new(def.score))
    }
}

/// Scrapyard Brawl (FATE-62): the simulation keeps the ledger
/// ([`BrawlRun`]: kills, assists, damage, team points); these rules read it
/// after every tick. A player's score is their contribution, the match is
/// decided when a team reaches `to_win`, the winning team places 1 and the
/// other 2 (both 1 on a draw), and with `persist_wrecks` a player whose own
/// vehicle was wrecked loses it for good.
#[derive(Clone, Debug, Default)]
pub struct BrawlRules {
    to_win: Option<f32>,
    scores: BTreeMap<usize, f32>,
    points: [f32; 2],
    teams: BTreeMap<usize, u8>,
    lost: Vec<usize>,
    /// What the HUD shows beyond that.
    hud: BrawlHud,
}

/// The Scrapyard Brawl HUD's numbers, read from the ledger in `on_tick`.
#[derive(Clone, Debug, Default)]
struct BrawlHud {
    metrics: BTreeMap<usize, BrawlMetrics>,
    /// Contributions as shown. Every hit moves the real ones, and the record
    /// is sent whenever it changes, so these follow once a second, and at
    /// once when somebody earns a kill, an assist or a hold.
    shown: BTreeMap<usize, i32>,
    leader: Option<u8>,
    /// The team alone in the hold zone, and the tick it earns the hold.
    holding: Option<(u8, u32)>,
    /// Both teams are in the hold zone.
    contested: bool,
    /// Wrecks of players this tick, stamped in `on_tick`: (by, victim).
    pending: Vec<(Option<u8>, u8)>,
    feed: Vec<FeedLine>,
}

impl BrawlRules {
    /// No points yet.
    pub fn new(to_win: Option<f32>) -> Self {
        Self {
            to_win,
            ..Self::default()
        }
    }

    /// Team points.
    pub fn points(&self) -> [f32; 2] {
        self.points
    }
}

impl ActivityRules for BrawlRules {
    fn on_event(&mut self, event: &ActivityEvent) {
        let ActivityEvent::Wrecked { victim, by } = event;
        if let Some(v) = victim.slot {
            let by = by.and_then(|b| b.slot).map(|s| s as u8);
            self.hud.pending.push((by, v as u8));
        }
    }

    fn metrics(&self, world: &World, slot: usize) -> Option<serde_json::Value> {
        serde_json::to_value(world.get_resource::<BrawlRun>()?.metrics.get(&slot)?).ok()
    }

    fn on_tick(&mut self, tick: u32, world: &World) {
        for (by, victim) in self.hud.pending.drain(..) {
            self.hud.feed.push(FeedLine { tick, by, victim });
        }
        let over = self.hud.feed.len().saturating_sub(FEED_LINES);
        self.hud.feed.drain(..over);
        let Some(run) = world.get_resource::<BrawlRun>() else {
            return;
        };
        self.points = run.points;
        let slots = run
            .own
            .keys()
            .chain(run.metrics.keys())
            .copied()
            .collect::<Vec<_>>();
        for s in slots {
            self.scores.insert(s, run.contribution(s));
            self.teams.insert(s, run.def.team(s));
        }
        self.lost = if run.def.persist_wrecks {
            run.own_wrecked.iter().copied().collect()
        } else {
            Vec::new()
        };
        let earned = |m: &BTreeMap<usize, BrawlMetrics>| {
            m.values().fold(0, |n, m| n + m.kills + m.assists + m.holds)
        };
        if tick.is_multiple_of(fate_core::TICK_HZ)
            || earned(&run.metrics) != earned(&self.hud.metrics)
        {
            self.hud.shown = self
                .scores
                .iter()
                .map(|(s, c)| (*s, c.round() as i32))
                .collect();
        }
        self.hud.metrics.clone_from(&run.metrics);
        self.hud.leader = run.leader();
        self.hud.contested = run.contested;
        self.hud.holding = run.def.hold.zip(run.holding).map(|(zone, (team, held))| {
            let left = fate_game::ai::ticks(zone.hold_s).saturating_sub(held);
            (team, tick + left)
        });
    }

    /// Team points are rounded down, so a team shows 50 when it has them.
    /// `hold_team` and `hold_at` are there while a team has the zone to
    /// itself.
    fn hud_state(&self, state: &mut ActivityState) {
        for (team, points) in self.points.iter().enumerate() {
            state.teams.push(TeamScore {
                team: team as u8,
                score: points.floor() as i32,
            });
        }
        let over = matches!(state.phase, ActivityPhase::Ended | ActivityPhase::Closed);
        for p in &mut state.players {
            let slot = usize::from(p.slot);
            if !over {
                p.contribution = self.hud.shown.get(&slot).copied().unwrap_or(0);
            }
            // Their half of the slots, also while they have no vehicle.
            p.team = p.team.or(self.teams.get(&slot).copied());
            if let Some(m) = self.hud.metrics.get(&slot) {
                p.kills = m.kills.min(u32::from(u16::MAX)) as u16;
                p.deaths = m.deaths.min(u32::from(u16::MAX)) as u16;
            }
        }
        state.feed.clone_from(&self.hud.feed);
        if let Some(w) = self.to_win {
            state.set_field("to_win", w.round() as i32);
        }
        if let Some((team, at)) = self.hud.holding {
            state.set_field("hold_team", i32::from(team));
            state.set_field("hold_at", at as i32);
        }
        if self.hud.contested {
            state.set_field("hold_contested", 1);
        }
        // By the exact points: 35.75 beats 35.5, though both show 35.
        if over {
            state.winner_team = self.hud.leader;
        }
    }

    fn score(&self, slot: usize) -> f32 {
        self.scores.get(&slot).copied().unwrap_or(0.0)
    }

    fn is_over(&self) -> bool {
        self.to_win
            .is_some_and(|w| self.points.iter().any(|p| *p >= w))
    }

    fn placement(&self, slot: usize) -> Option<u32> {
        let team = usize::from(*self.teams.get(&slot)?);
        let other = self.points[1 - team];
        Some(if self.points[team] >= other { 1 } else { 2 })
    }

    fn wrecked_for_good(&self, slot: usize) -> bool {
        self.lost.contains(&slot)
    }
}

/// Quarry Rush (FATE-63): the simulation keeps the ledger
/// ([`QuarryRun`]); these rules read it after every tick. A player's score
/// is their contribution, the match is decided when the quota is met, and
/// the outcome follows the share of the quota delivered.
#[derive(Clone, Debug)]
pub struct QuarryRules {
    def: QuarryDef,
    scores: Vec<(f32, Option<&'static str>)>,
    delivered: f32,
    quota: f32,
    /// What the HUD shows beyond the ledger's totals.
    hud: QuarryHud,
}

/// The Quarry Rush HUD's numbers, read from the world in `on_tick`.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
struct QuarryHud {
    running_from: Option<u32>,
    waves: u32,
    alive: u16,
    piles: u16,
}

impl QuarryRules {
    /// Nothing delivered yet.
    pub fn new(def: QuarryDef) -> Self {
        Self {
            def,
            scores: Vec::new(),
            delivered: 0.0,
            quota: 0.0,
            hud: QuarryHud::default(),
        }
    }

    /// The tick wave `n` (from 0) starts, once the match runs.
    fn wave_at(&self, n: u32) -> Option<u32> {
        let w = self.def.waves;
        let every = fate_game::ai::ticks(w.every_s).max(1);
        self.hud
            .running_from
            .map(|from| from + fate_game::ai::ticks(w.first_s) + n * every)
    }

    /// Ore delivered and the quota, units.
    pub fn progress(&self) -> (f32, f32) {
        (self.delivered, self.quota)
    }
}

impl ActivityRules for QuarryRules {
    fn on_event(&mut self, _event: &ActivityEvent) {}

    fn metrics(&self, world: &World, slot: usize) -> Option<serde_json::Value> {
        serde_json::to_value(world.get_resource::<QuarryRun>()?.metrics.get(&slot)?).ok()
    }

    fn on_tick(&mut self, _tick: u32, world: &World) {
        let Some(run) = world.get_resource::<QuarryRun>() else {
            return;
        };
        let slots = run.metrics.keys().next_back().map_or(0, |s| s + 1);
        self.scores = run
            .contributions(slots.max(run.players))
            .into_iter()
            .map(|(c, r)| (c, r.map(|r| r.id())))
            .collect();
        self.delivered = run.delivered;
        self.quota = run.quota;
        let alive = world.try_query::<&Drone>().map_or(0, |mut q| {
            q.iter(world)
                .filter(|d| d.nest.is_none() && d.hp > 0.0)
                .count()
        });
        self.hud = QuarryHud {
            running_from: world
                .get_resource::<MatchClock>()
                .and_then(|c| c.running_from),
            waves: run.waves,
            alive: alive.min(usize::from(u16::MAX)) as u16,
            piles: run.piles.len().min(usize::from(u16::MAX)) as u16,
        };
    }

    fn hud_state(&self, state: &mut ActivityState) {
        for p in &mut state.players {
            p.role = self.role(usize::from(p.slot)).map(str::to_string);
        }
        // The quota and the waves start with the match.
        if self.hud.running_from.is_none() || self.quota <= 0.0 {
            return;
        }
        state.quota = Some(Quota {
            done: self.delivered.max(0.0) as u32,
            target: self.quota.max(0.0) as u32,
        });
        let next_at = self.wave_at(self.hud.waves);
        let warn = fate_game::ai::ticks(self.def.waves.warn_s);
        state.wave = Some(WaveClock {
            started: self.hud.waves.min(u32::from(u16::MAX)) as u16,
            next_at,
            warn_from: next_at.map(|n| n.saturating_sub(warn)),
            alive: self.hud.alive,
        });
        state.set_field("piles", i32::from(self.hud.piles));
        if self.is_over() || state.phase == ActivityPhase::Ended {
            state.outcome = self.outcome().map(|(id, _)| id.to_string());
        }
    }

    fn score(&self, slot: usize) -> f32 {
        self.scores.get(slot).map_or(0.0, |s| s.0)
    }

    fn is_over(&self) -> bool {
        self.quota > 0.0 && self.delivered >= self.quota
    }

    fn role(&self, slot: usize) -> Option<&'static str> {
        self.scores.get(slot).and_then(|s| s.1)
    }

    fn outcome(&self) -> Option<(&'static str, f32)> {
        let o = Outcome::of(&self.def.outcome, self.delivered, self.quota);
        Some((o.id(), o.drop_scale(&self.def.outcome)))
    }
}

/// Points for wrecking enemies, by player and by team ([`ScoreDef`]).
#[derive(Clone, Debug)]
pub struct WreckRules {
    def: ScoreDef,
    players: BTreeMap<usize, f32>,
    teams: BTreeMap<u8, f32>,
    kills: BTreeMap<usize, u16>,
    deaths: BTreeMap<usize, u16>,
    /// Wrecks of players this tick, stamped in `on_tick`: (by, victim).
    pending: Vec<(Option<u8>, u8)>,
    feed: Vec<FeedLine>,
}

impl WreckRules {
    /// No points yet.
    pub fn new(def: ScoreDef) -> Self {
        Self {
            def,
            players: BTreeMap::new(),
            teams: BTreeMap::new(),
            kills: BTreeMap::new(),
            deaths: BTreeMap::new(),
            pending: Vec::new(),
            feed: Vec::new(),
        }
    }
}

impl ActivityRules for WreckRules {
    fn on_event(&mut self, event: &ActivityEvent) {
        let ActivityEvent::Wrecked { victim, by } = event;
        if let Some(v) = victim.slot {
            *self.deaths.entry(v).or_default() += 1;
            self.pending
                .push((by.and_then(|b| b.slot).map(|s| s as u8), v as u8));
        }
        let Some(by) = by else { return };
        let friendly = by.team.is_some() && by.team == victim.team;
        let own = by.slot.is_some() && by.slot == victim.slot;
        if friendly || own {
            return;
        }
        if let Some(s) = by.slot {
            *self.players.entry(s).or_default() += self.def.wreck;
            *self.kills.entry(s).or_default() += 1;
        }
        if let Some(t) = by.team {
            *self.teams.entry(t).or_default() += self.def.wreck;
        }
    }

    fn on_tick(&mut self, tick: u32, _world: &World) {
        for (by, victim) in self.pending.drain(..) {
            self.feed.push(FeedLine { tick, by, victim });
        }
        let over = self.feed.len().saturating_sub(FEED_LINES);
        self.feed.drain(..over);
    }

    fn score(&self, slot: usize) -> f32 {
        self.players.get(&slot).copied().unwrap_or(0.0)
    }

    fn hud_state(&self, state: &mut ActivityState) {
        for (team, score) in &self.teams {
            state.teams.push(TeamScore {
                team: *team,
                score: score.round() as i32,
            });
        }
        for p in &mut state.players {
            let slot = usize::from(p.slot);
            p.kills = self.kills.get(&slot).copied().unwrap_or(0);
            p.deaths = self.deaths.get(&slot).copied().unwrap_or(0);
        }
        state.feed.clone_from(&self.feed);
        if let Some(w) = self.def.to_win {
            state.set_field("to_win", w.round() as i32);
        }
    }

    fn is_over(&self) -> bool {
        self.def
            .to_win
            .is_some_and(|w| self.teams.values().any(|t| *t >= w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_game::quarry::{QuarryLayout, RoleMetrics};

    #[test]
    fn brawl_rules_follow_the_persist_flag() {
        let def = fate_game::activity::find("activity.scrapyard_brawl").expect("brawl");
        let b = def.brawl.clone().expect("rules");
        for persist in [false, true] {
            let mut world = World::new();
            let own = world.spawn_empty().id();
            let mut run = BrawlRun::new(
                fate_game::brawl::BrawlDef {
                    persist_wrecks: persist,
                    ..b.clone()
                },
                1.0,
            );
            run.own.insert(0, own);
            run.own.insert(6, world.spawn_empty().id());
            // Slot 6 wrecks slot 0's own vehicle.
            run.wreck(own, Some(0), Some(6), 10);
            world.insert_resource(run);
            let mut rules = rules_for(&def);
            rules.on_tick(11, &world);
            assert_eq!(rules.score(6), b.contribution.per_kill);
            assert_eq!((rules.placement(0), rules.placement(6)), (Some(2), Some(1)));
            assert_eq!(
                rules.wrecked_for_good(0),
                persist,
                "persist_wrecks {persist}"
            );
            assert!(!rules.is_over());
        }
    }

    #[test]
    fn the_brawl_hud_shows_points_kills_the_zone_and_the_winner() {
        let def = fate_game::activity::find("activity.scrapyard_brawl").expect("brawl");
        let mut world = World::new();
        let mut run = BrawlRun::new(def.brawl.clone().expect("rules"), 1.0);
        for slot in [0, 6] {
            run.own.insert(slot, world.spawn_empty().id());
        }
        let victim = run.own[&6];
        run.wreck(victim, Some(6), Some(0), 10);
        // Both teams show 35; team 1 is ahead.
        run.points = [35.5, 35.75];
        run.hold(&[0]);
        world.insert_resource(run);
        let mut rules = rules_for(&def);
        rules.on_event(&ActivityEvent::Wrecked {
            victim: party(6, 1),
            by: Some(party(0, 0)),
        });
        rules.on_tick(11, &world);
        let show = |phase| {
            let mut s = ActivityState {
                phase,
                players: [0, 6]
                    .map(|slot| fate_net::activity::PlayerLine {
                        slot,
                        ..Default::default()
                    })
                    .to_vec(),
                ..Default::default()
            };
            rules.hud_state(&mut s);
            s
        };
        let s = show(ActivityPhase::Running);
        assert_eq!((s.team_score(0), s.team_score(1)), (35, 35));
        let (a, b) = (s.player(0).unwrap(), s.player(6).unwrap());
        assert_eq!((a.team, a.kills, a.deaths), (Some(0), 1, 0));
        assert_eq!((b.team, b.kills, b.deaths), (Some(1), 0, 1));
        let line = s.feed.last().unwrap();
        assert_eq!((line.tick, line.by, line.victim), (11, Some(0), 6));
        assert_eq!(s.field("to_win"), Some(50));
        // One tick of 15 s held: 899 to go.
        assert_eq!(s.field("hold_team"), Some(0));
        assert_eq!(s.field("hold_at"), Some(11 + 899));
        assert_eq!(s.winner_team, None);
        assert_eq!(s.field("hold_contested"), None);
        assert_eq!(show(ActivityPhase::Ended).winner_team, Some(1));
        assert_eq!(a.contribution, 30);
        // An enemy in the zone too: contested, and nobody holds it.
        world.resource_mut::<BrawlRun>().hold(&[0, 6]);
        rules.on_tick(11, &world);
        let mut c = ActivityState::default();
        rules.hud_state(&mut c);
        assert_eq!(c.field("hold_contested"), Some(1));
        assert_eq!(c.field("hold_team"), None);
        // A hit alone shows at the next whole second, not at once.
        let mut run = world.resource_mut::<BrawlRun>();
        run.metrics.entry(0).or_default().damage = 5000.0;
        let mut contribution = |tick| {
            rules.on_tick(tick, &world);
            let mut s = ActivityState {
                phase: ActivityPhase::Running,
                players: vec![fate_net::activity::PlayerLine::default()],
                ..Default::default()
            };
            rules.hud_state(&mut s);
            s.players[0].contribution
        };
        assert_eq!((contribution(12), contribution(60)), (30, 63));
    }

    #[test]
    fn quarry_rules_read_the_ledger() {
        let def = fate_game::activity::find("activity.quarry_rush").expect("quarry rush");
        let q = def.quarry.clone().expect("rules");
        let mut rules = rules_for(&def);
        let mut world = World::new();
        let mut run = QuarryRun::new(q.clone(), QuarryLayout::new(&q, 1, 4), 1);
        run.players = 4;
        run.quota = q.quota(4);
        run.metrics.insert(
            0,
            RoleMetrics {
                dug_m3: 10.0,
                ..Default::default()
            },
        );
        run.metrics.insert(
            1,
            RoleMetrics {
                delivered: 2000.0,
                ..Default::default()
            },
        );
        run.delivered = 2200.0;
        world.insert_resource(run);
        rules.on_tick(1, &world);
        // 2,200 of 3,600 is 61%: partial, at half the drops.
        assert_eq!(rules.outcome(), Some(("partial", 0.5)));
        assert!(!rules.is_over());
        assert_eq!(rules.role(0), Some("digger"));
        assert_eq!(rules.role(1), Some("hauler"));
        assert_eq!(rules.role(2), None);
        // Alone in a role of four: 4 × 300, capped at 1,000.
        assert_eq!(rules.score(0), 1000.0);
        world.resource_mut::<QuarryRun>().delivered = 3600.0;
        rules.on_tick(2, &world);
        assert!(rules.is_over());
        assert_eq!(rules.outcome(), Some(("win", 1.0)));
        // Before the match runs, the HUD has no quota or wave clock.
        let mut before = ActivityState::default();
        rules.hud_state(&mut before);
        assert!(before.quota.is_none() && before.wave.is_none());
        // The HUD: roles, the quota, the wave clock from the match start.
        world.insert_resource(MatchClock {
            running_from: Some(600),
            players: 4,
            ..Default::default()
        });
        rules.on_tick(3, &world);
        let mut s = ActivityState {
            players: (0..3)
                .map(|slot| fate_net::activity::PlayerLine {
                    slot,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        rules.hud_state(&mut s);
        assert_eq!(s.player(0).unwrap().role.as_deref(), Some("digger"));
        assert_eq!(s.player(1).unwrap().role.as_deref(), Some("hauler"));
        assert_eq!(s.player(2).unwrap().role, None);
        assert_eq!(
            s.quota,
            Some(Quota {
                done: 3600,
                target: 3600
            })
        );
        let w = s.wave.unwrap();
        let first = 600 + fate_game::ai::ticks(q.waves.first_s);
        assert_eq!(w.next_at, Some(first));
        assert_eq!(
            w.warn_from,
            Some(first - fate_game::ai::ticks(q.waves.warn_s))
        );
        assert_eq!(s.outcome.as_deref(), Some("win"));
        assert_eq!(s.field("piles"), Some(0));
    }

    fn party(slot: usize, team: u8) -> Party {
        Party {
            slot: Some(slot),
            team: Some(team),
        }
    }

    #[test]
    fn a_team_wins_on_its_players_wrecks_of_enemies() {
        let mut r = WreckRules::new(ScoreDef {
            wreck: 1.0,
            to_win: Some(2.0),
        });
        let mut wreck = |by: Option<Party>, victim: Party| {
            r.on_event(&ActivityEvent::Wrecked { victim, by });
            (r.score(0), r.is_over())
        };
        assert_eq!(wreck(None, party(3, 1)), (0.0, false), "nobody's kill");
        assert_eq!(wreck(Some(party(0, 0)), party(1, 0)), (0.0, false), "ally");
        assert_eq!(wreck(Some(party(0, 0)), party(3, 1)), (1.0, false));
        assert_eq!(wreck(Some(party(1, 0)), party(3, 1)), (1.0, true));
    }

    #[test]
    fn the_hud_gets_team_scores_kills_deaths_and_the_feed() {
        let mut r = WreckRules::new(ScoreDef {
            wreck: 1.0,
            to_win: Some(25.0),
        });
        for t in 0..8u32 {
            r.on_event(&ActivityEvent::Wrecked {
                victim: party(1, 1),
                by: Some(party(0, 0)),
            });
            r.on_tick(t, &World::new());
        }
        r.on_event(&ActivityEvent::Wrecked {
            victim: party(0, 0),
            by: None,
        });
        r.on_tick(9, &World::new());
        let mut s = ActivityState {
            players: (0..2)
                .map(|slot| fate_net::activity::PlayerLine {
                    slot,
                    team: Some(slot),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        r.hud_state(&mut s);
        assert_eq!(s.team_score(0), 8);
        assert_eq!(s.team_score(1), 0);
        let p0 = s.player(0).unwrap();
        assert_eq!((p0.kills, p0.deaths), (8, 1));
        assert_eq!(s.player(1).unwrap().deaths, 8);
        assert_eq!(s.feed.len(), FEED_LINES);
        let last = s.feed.last().unwrap();
        assert_eq!((last.tick, last.by, last.victim), (9, None, 0));
        assert_eq!(s.field("to_win"), Some(25));
    }
}
