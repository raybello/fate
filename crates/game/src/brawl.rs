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
//! - **respawn**: a wrecked player gets a fresh vehicle at their team's spawn
//!   `respawn_s` later ([`crate::activity::respawn_due`]);
//! - **wrecks for good**: a player whose own vehicle (the one they started
//!   in) was wrecked is listed, and with `persist_wrecks` the report marks it
//!   wrecked for good; otherwise it only costs condition.
//!
//! Nothing runs until the match does ([`crate::activity::MatchClock`]).

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use fate_core::{Tick, Vec3};
use serde::Deserialize;

use crate::activity::MatchClock;
use crate::damage::{DamageRules, PartBroken, VehicleWrecked};
use crate::vehicle::{DriverInput, Vehicles};
use crate::weapons::{HitEvent, KILL_CREDIT_TICKS, LastHits};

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

/// The yard.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrawlMap {
    /// The square's side, m.
    pub size_m: f32,
    /// The wreck lines' distance from the centre, m.
    pub lines_z: f32,
    /// The gaps' centres along the lines, m.
    pub gaps_x: Vec<f32>,
    /// The gaps' width, m.
    pub gap_m: f32,
    /// A wreck every this many m along a line.
    pub stack_every_m: f32,
    /// Ramp centres (x, z), m.
    pub ramps: Vec<(f32, f32)>,
    /// The spawn rows' distance from the centre, m.
    pub spawn_z: f32,
}

/// The loot the result rolls (FATE-61).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrawlLoot {
    /// The loot table's source id.
    pub table: String,
    /// The origin trait.
    pub origin: String,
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
    /// A player's own vehicle wrecked in the match is wrecked for good.
    pub persist_wrecks: bool,
    /// Only armed vehicles may enter.
    pub armed_only: bool,
    /// Contribution weights.
    pub contribution: BrawlContribution,
    /// The yard.
    pub map: BrawlMap,
    /// Rewards.
    pub loot: BrawlLoot,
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
        let m = &self.map;
        if m.size_m <= 0.0 || m.lines_z * 2.0 >= m.spawn_z * 2.0 || m.spawn_z * 2.0 >= m.size_m {
            return Err("brawl: the lines must lie between the spawns, inside the yard".into());
        }
        if m.gaps_x.is_empty() || m.gap_m <= 0.0 || m.stack_every_m <= 0.0 {
            return Err("brawl: the lines need gaps and a spacing".into());
        }
        Ok(())
    }

    /// The team of `slot`: the first `team_size` slots are team 0.
    pub fn team(&self, slot: usize) -> u8 {
        u8::from(slot >= self.team_size)
    }
}

/// What one player did.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct BrawlMetrics {
    /// Enemy vehicles wrecked.
    pub kills: u32,
    /// Assists.
    pub assists: u32,
    /// Damage done to enemy vehicles.
    pub damage: f32,
    /// Objective holds (none in the MVP yard).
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
    let live = clock.running_from.is_some_and(|f| now >= f) && !clock.over;
    if !live {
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

/// The team spawn point of `slot`: rows abreast at `spawn_z`, team 0 on +Z
/// facing −Z, team 1 on −Z facing +Z.
pub fn spawn_pose(def: &BrawlDef, slot: usize) -> fate_sim::Isometry {
    let team = def.team(slot);
    let k = slot % def.team_size;
    let x = (k as f32 - (def.team_size as f32 - 1.0) * 0.5) * 9.0;
    let z = if team == 0 {
        def.map.spawn_z
    } else {
        -def.map.spawn_z
    };
    let rot = if team == 0 {
        fate_core::Quat::IDENTITY
    } else {
        // Half a turn about +Y, exactly.
        fate_core::Quat::from_xyzw(0.0, 1.0, 0.0, 0.0)
    };
    fate_sim::Isometry {
        pos: Vec3::new(x, 0.05, z),
        rot,
    }
}

/// What a wrecked player gets next.
#[derive(Resource, Clone, Debug)]
pub struct BrawlRespawn(pub fate_sim::vehicle::VehicleDef);

/// Gives every wrecked player a fresh vehicle at their team's spawn.
pub fn brawl_respawn(world: &mut World) {
    let now = world.resource::<Tick>().0;
    let clock = *world.resource::<MatchClock>();
    if !(clock.running_from.is_some_and(|f| now >= f) && !clock.over) {
        return;
    }
    let Some(vehicle) = world.get_resource::<BrawlRespawn>().map(|r| r.0.clone()) else {
        return;
    };
    let def = world.resource::<BrawlRun>().def.clone();
    for (wreck, driver) in crate::activity::respawn_due(world, crate::ai::ticks(def.respawn_s)) {
        let at = spawn_pose(&def, driver.0);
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
        (brawl_post, brawl_respawn)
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
            damage: 1250.0,
            holds: 1,
            deaths: 4,
        };
        // 100 × 3 + 25 × 2 + 1250 / 10 + 50 × 1.
        assert_eq!(contribution(&c, &m), 525.0);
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
