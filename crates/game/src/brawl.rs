//! Scrapyard Brawl (FATE-62, Plane spec 07b §10): six against six in a
//! junkyard arena, to 50 points or 10 minutes.
//!
//! The rules are `brawl:` in `data/activities/scrapyard_brawl.ron`
//! ([`BrawlDef`]). This module keeps the match's ledger ([`BrawlRun`]) the
//! same way offline and on the activity server, whose rules read it:
//!
//! - **damage**: every hit on an enemy vehicle counts for the shooter
//!   ([`crate::weapons::HitEvent`]); the last enemy to hit each part is
//!   remembered;
//! - **assists**: when a vital part breaks ([`crate::damage::PartBroken`],
//!   the kinds in `data/damage.ron` `vital`), its last enemy hitter is noted;
//!   when the vehicle is then wrecked by someone else within `assist_s`, each
//!   such player earns an assist, worth `assist` points to their team;
//! - **kills**: a wreck is credited to the last shooter within the weapons'
//!   kill-credit window ([`crate::weapons::LastHits`]), worth the activity's
//!   `score.wreck` to their team;
//! - **holds**: a team alone in the middle of the yard for `hold_s` earns a
//!   hold for each of its players there ([`HoldZone`], [`cue_targets`]);
//! - **respawn**: a wrecked player flies as a spark ([`crate::spark`]), then gets a fresh vehicle at their team's spawn
//!   `respawn_s` later ([`crate::activity::respawn_due`]);
//! - **wrecks for good**: a player whose own vehicle (the one they started
//!   in) was wrecked is listed, and with `persist_wrecks` the report marks it
//!   wrecked for good; otherwise it only costs condition.
//!
//! Nothing runs until the match does ([`crate::activity::MatchClock`]).

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use fate_core::{Tick, Vec3};
use fate_sim::PhysicsWorld;
use serde::{Deserialize, Serialize};

use crate::activity::MatchClock;
pub use crate::brawl_map::BrawlMap;
use crate::damage::{DamageRules, PartBroken, VehicleWrecked, Wrecked};
use crate::objective_cues::{CueTarget, CueTargetKind, vehicle_targets};
use crate::physics::Physics;
use crate::scavenge::Pickup;
use crate::vehicle::{DriverInput, Vehicles};
use crate::weapons::{HitEvent, KILL_CREDIT_TICKS, LastHits, Team};

/// Contribution weights.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrawlContribution {
    /// Per kill.
    pub per_kill: f32,
    /// Per assist.
    pub per_assist: f32,
    /// Damage dealt per point.
    pub damage_per_point: f32,
    /// Per objective hold.
    pub per_hold: f32,
}

/// The zone to hold.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldZone {
    /// Its centre, m.
    pub x: f32,
    /// See `x`.
    pub z: f32,
    /// Its radius, m.
    pub radius_m: f32,
    /// How long a team must have it to itself for one hold, s.
    pub hold_s: f32,
}

impl HoldZone {
    /// Whether `p` is in it.
    pub fn contains(&self, p: Vec3) -> bool {
        let (dx, dz) = (p.x - self.x, p.z - self.z);
        dx * dx + dz * dz <= self.radius_m * self.radius_m
    }
}

/// What a bot plays for.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BrawlRole {
    /// Takes the hold zone and stays in it.
    Holder,
    /// Chases one enemy at a time until it is wrecked.
    Hunter,
    /// Stays by a holder and shoots whoever comes nearest to them.
    Escort,
}

impl BrawlRole {
    /// Every role, in report order.
    pub const ALL: [BrawlRole; 3] = [BrawlRole::Holder, BrawlRole::Hunter, BrawlRole::Escort];

    /// Its name in reports.
    pub fn name(self) -> &'static str {
        match self {
            BrawlRole::Holder => "holder",
            BrawlRole::Hunter => "hunter",
            BrawlRole::Escort => "escort",
        }
    }
}

/// How the bots play.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrawlBotsDef {
    /// A team's roles, repeated if the team is larger. The match's seed picks
    /// which of its players gets the first ([`BrawlDef::bot_role`]).
    pub team: Vec<BrawlRole>,
    /// They fire inside this range, m.
    pub fire_m: f32,
    /// A hunter stops closing this far from its target, m.
    pub stand_off_m: f32,
    /// A hunter changes to a nearer enemy once its target is this much
    /// farther off, m.
    pub switch_m: f32,
    /// A holder parks this share of the zone's radius from its centre.
    pub hold_at: f32,
    /// An escort parks this far from its holder, toward the enemy, m.
    pub escort_m: f32,
}

/// Scrapyard Brawl's rules (`brawl:` in an activity file).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrawlDef {
    /// Players a side.
    pub team_size: usize,
    /// Team points per assist.
    pub assist: f32,
    /// How long a vital-part break counts toward an assist, s.
    pub assist_s: f32,
    /// Respawn delay, s.
    pub respawn_s: f32,
    /// A respawn needs this much room round its spawn point, m: no vehicle
    /// and no husk nearer.
    pub respawn_clear_m: f32,
    /// A player's own vehicle wrecked in the match is wrecked for good.
    pub persist_wrecks: bool,
    /// Only armed vehicles may enter.
    pub armed_only: bool,
    /// Contribution weights.
    pub contribution: BrawlContribution,
    /// The yard.
    pub map: BrawlMap,
    /// The objective, if the yard has one.
    pub hold: Option<HoldZone>,
    /// How long a wreck stays, s.
    pub wreck_life_s: f32,
    /// How long a salvage pickup stays, s.
    pub pickup_life_s: f32,
    /// How its bots play.
    pub bots: BrawlBotsDef,
}

impl BrawlDef {
    /// Checks the numbers.
    pub fn check(&self) -> Result<(), String> {
        if self.team_size == 0 {
            return Err("brawl: team_size must be 1 or more".into());
        }
        let c = self.contribution;
        if c.damage_per_point <= 0.0 || self.respawn_s < 0.0 || self.assist_s < 0.0 {
            return Err("brawl: damage_per_point must be above 0, times 0 or more".into());
        }
        if self.respawn_clear_m < 0.0 {
            return Err("brawl: respawn_clear_m must be 0 or more".into());
        }
        self.map.check()?;
        if self
            .hold
            .is_some_and(|h| h.radius_m <= 0.0 || h.hold_s <= 0.0)
        {
            return Err("brawl: the hold zone needs a radius and a time".into());
        }
        if self.wreck_life_s < self.respawn_s || self.pickup_life_s < 0.0 {
            return Err("brawl: a wreck must last until its player respawns".into());
        }
        let b = &self.bots;
        if b.team.is_empty() || b.fire_m <= 0.0 || !(0.0..1.0).contains(&b.hold_at) {
            return Err("brawl: bots need roles, a range, and hold_at from 0 to below 1".into());
        }
        Ok(())
    }

    /// The team of `slot`: the first `team_size` slots are team 0.
    pub fn team(&self, slot: usize) -> u8 {
        u8::from(slot >= self.team_size)
    }

    /// The role of the bot in `slot` in a match with `seed`: the team's list,
    /// started at a player the seed picks, for each team on its own.
    pub fn bot_role(&self, seed: u64, slot: usize) -> BrawlRole {
        use fate_core::rng::{self, Rng as _};
        let list = &self.bots.team;
        let mut draws = rng::stream(seed, rng::SCENARIO);
        let mut turn = draws.next_u32();
        if self.team(slot) == 1 {
            turn = draws.next_u32();
        }
        list[(slot % self.team_size + turn as usize % list.len()) % list.len()]
    }
}

/// What one player did.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize)]
pub struct BrawlMetrics {
    /// Enemy vehicles wrecked.
    pub kills: u32,
    /// Assists.
    pub assists: u32,
    /// Damage done to enemy vehicles.
    pub damage: f32,
    /// Objective holds ([`HoldZone`]).
    pub holds: u32,
    /// Times wrecked.
    pub deaths: u32,
}

/// A player's contribution: `per_kill·k + per_assist·a + damage/damage_per_point + per_hold·h`.
pub fn contribution(c: &BrawlContribution, m: &BrawlMetrics) -> f32 {
    c.per_kill * m.kills as f32
        + c.per_assist * m.assists as f32
        + m.damage / c.damage_per_point
        + c.per_hold * m.holds as f32
}

/// The match's ledger.
#[derive(Resource, Clone, Debug)]
pub struct BrawlRun {
    /// The rules.
    pub def: BrawlDef,
    /// Points for a wreck kill (the activity's `score.wreck`).
    pub per_wreck: f32,
    /// Team points.
    pub points: [f32; 2],
    /// Each player's metrics, by slot.
    pub metrics: BTreeMap<usize, BrawlMetrics>,
    /// The vehicle each player started in.
    pub own: BTreeMap<usize, Entity>,
    /// Players whose own vehicle was wrecked.
    pub own_wrecked: BTreeSet<usize>,
    /// The team that has the hold zone to itself, and for how many ticks.
    pub holding: Option<(u8, u32)>,
    /// Both teams are in the hold zone, so nobody earns it.
    pub contested: bool,
    /// When each salvage pickup lying in the yard was first seen.
    pickups: BTreeMap<Entity, u32>,
    /// Respawns given.
    pub respawns: u32,
    /// The last enemy hit on each part: (vehicle, part index) → (slot, tick).
    last_part_hit: BTreeMap<(Entity, usize), (usize, u32)>,
    /// Vital parts broken: (vehicle, by slot, tick).
    vital_breaks: Vec<(Entity, usize, u32)>,
}

impl BrawlRun {
    /// No points yet.
    pub fn new(def: BrawlDef, per_wreck: f32) -> Self {
        Self {
            def,
            per_wreck,
            points: [0.0; 2],
            metrics: BTreeMap::new(),
            own: BTreeMap::new(),
            own_wrecked: BTreeSet::new(),
            holding: None,
            contested: false,
            pickups: BTreeMap::new(),
            respawns: 0,
            last_part_hit: BTreeMap::new(),
            vital_breaks: Vec::new(),
        }
    }

    /// The contribution of `slot`.
    pub fn contribution(&self, slot: usize) -> f32 {
        self.metrics
            .get(&slot)
            .map_or(0.0, |m| contribution(&self.def.contribution, m))
    }

    /// The leading team, `None` on a tie.
    pub fn leader(&self) -> Option<u8> {
        let [a, b] = self.points;
        if a > b {
            Some(0)
        } else if b > a {
            Some(1)
        } else {
            None
        }
    }

    /// One tick of the hold zone with the players in `inside` in it. Both
    /// teams there, or nobody: the count starts again.
    pub fn hold(&mut self, inside: &[usize]) {
        let Some(zone) = self.def.hold else { return };
        let teams: BTreeSet<u8> = inside.iter().map(|s| self.def.team(*s)).collect();
        self.contested = teams.len() > 1;
        let (Some(team), 1) = (teams.first().copied(), teams.len()) else {
            self.holding = None;
            return;
        };
        let held = match self.holding {
            Some((t, n)) if t == team => n + 1,
            _ => 1,
        };
        self.holding = Some((team, held));
        if held >= crate::ai::ticks(zone.hold_s) {
            for s in inside {
                self.metrics.entry(*s).or_default().holds += 1;
            }
            self.holding = Some((team, 0));
        }
    }

    /// Credits a wreck of `victim` (driven by `victim_slot`) at `tick`,
    /// to `killer` if a recent enemy hit earned it.
    pub fn wreck(
        &mut self,
        victim: Entity,
        victim_slot: Option<usize>,
        killer: Option<usize>,
        tick: u32,
    ) {
        let vt = victim_slot.map(|s| self.def.team(s));
        if let Some(s) = victim_slot {
            self.metrics.entry(s).or_default().deaths += 1;
            if self.own.get(&s) == Some(&victim) {
                self.own_wrecked.insert(s);
            }
        }
        let killer = killer.filter(|k| Some(self.def.team(*k)) != vt);
        if let Some(k) = killer {
            self.metrics.entry(k).or_default().kills += 1;
            self.points[usize::from(self.def.team(k))] += self.per_wreck;
        }
        let window = crate::ai::ticks(self.def.assist_s);
        let mut assisted = BTreeSet::new();
        for (v, by, at) in &self.vital_breaks {
            if *v == victim
                && tick.saturating_sub(*at) <= window
                && Some(*by) != killer
                && Some(self.def.team(*by)) != vt
            {
                assisted.insert(*by);
            }
        }
        for a in assisted {
            self.metrics.entry(a).or_default().assists += 1;
            self.points[usize::from(self.def.team(a))] += self.def.assist;
        }
        self.vital_breaks.retain(|(v, _, _)| *v != victim);
        self.last_part_hit.retain(|(v, _), _| *v != victim);
    }
}

/// Damage, vital parts, kills and assists (see the module docs).
#[allow(clippy::too_many_arguments)]
pub fn brawl_post(
    tick: Res<Tick>,
    clock: Res<MatchClock>,
    v: Res<Vehicles>,
    rules: Res<DamageRules>,
    last: Option<Res<LastHits>>,
    drivers: Query<&DriverInput>,
    mut hits: MessageReader<HitEvent>,
    mut broken: MessageReader<PartBroken>,
    mut wrecks: MessageReader<VehicleWrecked>,
    mut run: ResMut<BrawlRun>,
) {
    let now = tick.0;
    if !clock.live(now) {
        hits.clear();
        broken.clear();
        wrecks.clear();
        return;
    }
    let slot = |e: Entity| drivers.get(e).ok().map(|d| d.0);
    for h in hits.read() {
        let (Some(by), victim) = (slot(h.shooter), slot(h.target_vehicle)) else {
            continue;
        };
        if victim.is_some_and(|s| run.def.team(s) == run.def.team(by)) {
            continue;
        }
        run.metrics.entry(by).or_default().damage += h.damage;
        run.last_part_hit
            .insert((h.target_vehicle, h.part), (by, now));
    }
    for b in broken.read() {
        if !rules.vital.contains(&b.kind) {
            continue;
        }
        let Some(index) =
            v.0.iter()
                .find(|e| e.entity == b.vehicle)
                .and_then(|e| e.parts.iter().position(|p| *p == b.part))
        else {
            continue;
        };
        if let Some((by, _)) = run.last_part_hit.get(&(b.vehicle, index)).copied() {
            run.vital_breaks.push((b.vehicle, by, now));
        }
    }
    for w in wrecks.read() {
        let killer = last
            .as_ref()
            .and_then(|l| l.0.get(&w.vehicle))
            .filter(|(_, at)| now.saturating_sub(*at) <= KILL_CREDIT_TICKS)
            .and_then(|(shooter, _)| slot(*shooter));
        run.wreck(w.vehicle, slot(w.vehicle), killer, now);
    }
}

/// Counts the hold zone ([`BrawlRun::hold`]).
pub fn brawl_hold(
    tick: Res<Tick>,
    clock: Res<MatchClock>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    drivers: Query<&DriverInput, Without<Wrecked>>,
    mut run: ResMut<BrawlRun>,
) {
    if !clock.live(tick.0) {
        return;
    }
    let Some(zone) = run.def.hold else { return };
    let mut inside: Vec<usize> =
        v.0.iter()
            .filter(|e| p.world.body_exists(e.assembly.root))
            .filter(|e| zone.contains(p.world.body_state(e.assembly.root).pos))
            .filter_map(|e| drivers.get(e.entity).ok().map(|d| d.0))
            .collect();
    inside.sort_unstable();
    run.hold(&inside);
}

/// Where the player in `slot` should go: the hold zone, for the client's
/// objective cues (FATE-158). Empty before the match runs and after it.
pub fn cue_targets(world: &World, slot: usize) -> Vec<CueTarget> {
    let (Some(run), Some(clock), Some(tick)) = (
        world.get_resource::<BrawlRun>(),
        world.get_resource::<MatchClock>(),
        world.get_resource::<Tick>(),
    ) else {
        return Vec::new();
    };
    let Some(zone) = run.def.hold.filter(|_| clock.live(tick.0)) else {
        return Vec::new();
    };
    let me = world
        .iter_entities()
        .find(|e| e.get::<DriverInput>().is_some_and(|d| d.0 == slot) && !e.contains::<Wrecked>())
        .map(|e| e.id());
    let inside = world.get_resource::<Vehicles>().is_some_and(|v| {
        let p = world.resource::<Physics>();
        v.0.iter()
            .filter(|e| Some(e.entity) == me && p.world.body_exists(e.assembly.root))
            .any(|e| zone.contains(p.world.body_state(e.assembly.root).pos))
    });
    vec![CueTarget {
        kind: CueTargetKind::Defend,
        pos: Vec3::new(zone.x, run.def.map.height(zone.x, zone.z), zone.z),
        radius: zone.radius_m,
        inside,
        label: "Hold the yard".into(),
        path: None,
    }]
}

/// What the player driving `own` sees in an online match: the hold zone, and
/// every vehicle of the other team that still runs. Empty before the match
/// runs and after it.
pub fn match_targets(world: &World, own: Entity) -> Vec<CueTarget> {
    let live = world
        .get_resource::<MatchClock>()
        .zip(world.get_resource::<Tick>())
        .is_some_and(|(c, t)| c.live(t.0));
    let (Some(slot), true) = (world.get::<DriverInput>(own), live) else {
        return Vec::new();
    };
    let mut out = cue_targets(world, slot.0);
    let Some(team) = world.get::<Team>(own) else {
        return out;
    };
    out.extend(vehicle_targets(world, CueTargetKind::Enemy, "Enemy", |e| {
        world.get::<Team>(e).is_some_and(|t| t != team) && world.get::<Wrecked>(e).is_none()
    }));
    out
}

/// Clears away old wrecks and salvage pickups ([`BrawlDef::wreck_life_s`]),
/// so a long match costs no more per tick than a short one.
pub fn brawl_tidy(world: &mut World) {
    let now = world.resource::<Tick>().0;
    let (wreck, pickup) = {
        let d = &world.resource::<BrawlRun>().def;
        (
            crate::ai::ticks(d.wreck_life_s),
            crate::ai::ticks(d.pickup_life_s),
        )
    };
    crate::activity::clear_wrecks(world, wreck);
    // The yard has no scavenging, which is what would age a pickup.
    let lying: BTreeMap<Entity, fate_sim::BodyHandle> = world
        .query::<(Entity, &Pickup)>()
        .iter(world)
        .map(|(e, p)| (e, p.body))
        .collect();
    let mut run = world.resource_mut::<BrawlRun>();
    run.pickups.retain(|e, _| lying.contains_key(e));
    let mut stale = Vec::new();
    for (e, body) in lying {
        let since = *run.pickups.entry(e).or_insert(now);
        if now >= since.saturating_add(pickup) {
            stale.push((e, body));
        }
    }
    for (e, body) in stale {
        let mut p = world.resource_mut::<Physics>();
        if p.world.body_exists(body) {
            p.world.remove_body(body);
        }
        world.despawn(e);
    }
}

/// The team spawn point of `slot` ([`BrawlMap::spawn`]).
pub fn spawn_pose(def: &BrawlDef, slot: usize) -> fate_sim::Isometry {
    def.map.spawn(def.team(slot), slot % def.team_size)
}

/// What a wrecked player gets next.
#[derive(Resource, Clone, Debug)]
pub struct BrawlRespawn(pub fate_sim::vehicle::VehicleDef);

/// The team's spawn points for a respawn of the player in `slot`: their own
/// first, then the others by distance from it, then by number.
pub fn respawn_spots(def: &BrawlDef, slot: usize) -> Vec<fate_sim::Isometry> {
    let own = spawn_pose(def, slot).pos;
    let first = usize::from(def.team(slot)) * def.team_size;
    let mut spots: Vec<fate_sim::Isometry> = (first..first + def.team_size)
        .map(|s| spawn_pose(def, s))
        .collect();
    let far = |s: &fate_sim::Isometry| libm::hypotf(s.pos.x - own.x, s.pos.z - own.z);
    spots.sort_by(|a, b| far(a).total_cmp(&far(b)));
    spots
}

/// Gives every wrecked player a fresh vehicle at the first of their
/// [`respawn_spots`] that is clear. With none clear they wait: a husk on
/// the spot would wreck them again. Their own husk stops counting at the end
/// of its time, since [`brawl_tidy`] clears it on the tick it is replaced.
pub fn brawl_respawn(world: &mut World) {
    let now = world.resource::<Tick>().0;
    let clock = *world.resource::<MatchClock>();
    if !crate::activity::respawns_run(world, clock.live(now)) {
        return;
    }
    let Some(vehicle) = world.get_resource::<BrawlRespawn>().map(|r| r.0.clone()) else {
        return;
    };
    let def = world.resource::<BrawlRun>().def.clone();
    for (wreck, driver) in crate::activity::respawn_due(world, crate::ai::ticks(def.respawn_s)) {
        let husk = world.get::<Wrecked>(wreck).map(|w| w.tick);
        let life = crate::ai::ticks(def.wreck_life_s);
        let leaving = husk.filter(|t| now >= t + life).map(|_| wreck);
        let at = crate::activity::server_spot(world).or_else(|| {
            let spots = respawn_spots(&def, driver.0);
            crate::activity::clear_spot(world, spots, def.respawn_clear_m, leaving)
        });
        let Some(at) = at else { continue };
        if crate::activity::respawn_at(world, wreck, driver, &vehicle, at).is_some() {
            world.resource_mut::<BrawlRun>().respawns += 1;
        }
    }
}

/// Adds Scrapyard Brawl's systems, with a [`BrawlRun`] and a
/// [`BrawlRespawn`] in the world. Call after the vehicles, damage and
/// weapons are installed.
pub fn install(app: &mut fate_core::App) {
    use fate_core::FixedUpdate;
    app.world.init_resource::<MatchClock>();
    app.fixed.add_systems(
        (brawl_post, brawl_hold, brawl_respawn, brawl_tidy)
            .chain()
            .in_set(crate::physics::PostStep::Mission)
            .in_set(FixedUpdate),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> BrawlDef {
        crate::activity::find("activity.scrapyard_brawl")
            .and_then(|d| d.brawl)
            .expect("brawl rules")
    }

    #[test]
    fn the_contribution_follows_the_spec() {
        let c = def().contribution;
        let m = BrawlMetrics {
            kills: 3,
            assists: 2,
            damage: 12_000.0,
            holds: 1,
            deaths: 4,
        };
        // 30 × 3 + 10 × 2 + 12,000 / 150 + 150 × 1.
        assert_eq!(contribution(&c, &m), 340.0);
    }

    /// The most the store takes for a match (`max_contribution` in `data/economy.ron`).
    const CAP: f32 = 1000.0;

    /// The most damage any bot dealt in six full matches (the numbers in
    /// docs/design/activities/scrapyard-brawl.md).
    const HARDEST_HITTER: f32 = 67_128.0;

    #[test]
    fn damage_alone_never_reaches_the_cap() {
        let m = BrawlMetrics {
            damage: HARDEST_HITTER * 2.0,
            ..Default::default()
        };
        let c = contribution(&def().contribution, &m);
        assert!(c < CAP, "twice the hardest hitter's damage earns {c}");
    }

    /// Spec 07b §10, as in Quarry Rush: a good match in any style of play
    /// lands within ±15% of the others, under the cap. These are round
    /// figures for the bots' means over full matches; `tests/brawl_roles.rs`
    /// plays the matches.
    #[test]
    fn every_style_of_play_earns_about_the_same() {
        let c = def().contribution;
        let style = |kills, damage, holds| BrawlMetrics {
            kills,
            damage,
            holds,
            ..Default::default()
        };
        let hunter = style(10, 57_000.0, 0);
        let holder = style(7, 46_000.0, 2);
        let escort = style(6, 42_000.0, 2);
        let scores = [hunter, holder, escort].map(|m| contribution(&c, &m));
        let mean = scores.iter().sum::<f32>() / scores.len() as f32;
        for s in scores {
            assert!((s - mean).abs() <= 0.15 * mean, "{scores:?}");
            assert!(s < CAP, "{scores:?}");
        }
    }

    #[test]
    fn kills_and_assists_score_for_the_team_and_friendly_wrecks_do_not() {
        let mut world = World::new();
        let (a, b, c) = (
            world.spawn_empty().id(),
            world.spawn_empty().id(),
            world.spawn_empty().id(),
        );
        let mut run = BrawlRun::new(def(), 1.0);
        run.own.insert(7, a);
        // Slot 1 broke a vital part of slot 7's vehicle; slot 0 wrecks it.
        run.vital_breaks.push((a, 1, 100));
        run.wreck(a, Some(7), Some(0), 400);
        assert_eq!(run.points, [1.25, 0.0]);
        assert_eq!(run.metrics[&0].kills, 1);
        assert_eq!(run.metrics[&1].assists, 1);
        assert_eq!(run.metrics[&7].deaths, 1);
        assert!(run.own_wrecked.contains(&7));
        // A break older than assist_s earns nothing.
        run.vital_breaks.push((b, 2, 0));
        run.wreck(b, Some(8), Some(0), 2000);
        assert_eq!(run.metrics.get(&2).map_or(0, |m| m.assists), 0);
        // Wrecking a team mate scores nothing.
        run.wreck(c, Some(3), Some(0), 2100);
        assert_eq!(run.points, [2.25, 0.0]);
        assert_eq!(run.metrics[&0].kills, 2);
        assert_eq!(run.leader(), Some(0));
    }

    #[test]
    fn a_team_alone_in_the_zone_earns_holds() {
        let mut run = BrawlRun::new(def(), 1.0);
        let n = crate::ai::ticks(run.def.hold.expect("a zone").hold_s);
        let holds = |r: &BrawlRun, s| r.metrics.get(&s).map_or(0, |m| m.holds);
        for _ in 0..n - 1 {
            run.hold(&[0, 1]);
        }
        assert_eq!(holds(&run, 0), 0);
        run.hold(&[0, 1]);
        assert_eq!((holds(&run, 0), holds(&run, 1)), (1, 1));
        // An enemy in the zone starts the count again.
        for _ in 0..n - 1 {
            run.hold(&[0]);
        }
        run.hold(&[0, 6]);
        run.hold(&[0]);
        assert_eq!(holds(&run, 0), 1);
        assert_eq!(run.points, [0.0; 2], "holds are no team points");
    }

    #[test]
    fn teams_and_spawns_face_each_other() {
        let d = def();
        assert_eq!((d.team(0), d.team(5), d.team(6), d.team(11)), (0, 0, 1, 1));
        let (a, b) = (spawn_pose(&d, 0), spawn_pose(&d, 6));
        assert!(a.pos.z > 0.0 && b.pos.z < 0.0);
        let fa = a.rot * Vec3::NEG_Z;
        let fb = b.rot * Vec3::NEG_Z;
        assert!(fa.z < -0.99 && fb.z > 0.99, "{fa} {fb}");
    }
}
