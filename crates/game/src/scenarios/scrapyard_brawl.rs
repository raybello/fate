//! Scrapyard Brawl scenes (FATE-62, [`crate::brawl`]):
//!
//! | Id | What happens |
//! | --- | --- |
//! | `activity.scrapyard_brawl` | The activity's scene: 12 armed pickups, six a side, in the yard. Offline, bots play every slot from tick 120; on the activity server, the players do |
//! | `test.brawl.bots12` | 12 bots for 90 s (golden) |
//! | `bench.brawl30` | 30 bots, 15 a side: the server tick cost run |
//!
//! The yard is a square of asphalt with a wall round it; two lines of wreck
//! stacks (`prop.wreck_shell`, breakable) cross it with three gaps each, the
//! choke points, and four ramps stand in the middle. Each team spawns in a
//! row behind its line.
//!
//! A bot ([`BrawlBot`]) plays the role its team's list and the seed give it
//! (`bots:` in the activity's file): a holder parks in the hold zone, a
//! hunter chases one enemy at a time, an escort stays by a holder. All of
//! them drive through the nearest gap when a line is in the way, and fire at
//! their target in range. A bot's input is a pure function of its memory and
//! what a client sees, like the Quarry Rush bots.

use std::sync::{Arc, Mutex};

use bevy_ecs::prelude::*;
use fate_core::rng::{self, Rng as _};
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::Scenario;
use super::first_host::{drive, hold};
use super::pickup_tests::fixed_box;
use super::weapons::armed_pickup;
use crate::activity::MatchClock;
use crate::aim::AimConfig;
use crate::brawl::{self, BrawlDef, BrawlRespawn, BrawlRole, BrawlRun};
use crate::damage::Wrecked;
use crate::physics::{self, Physics};
use crate::vehicle::{self, DriverInput, Vehicles};
use crate::weapons::{self, BUTTON_FIRE, Team, WeaponControl};
use crate::{content, damage, garage, lod};

/// The activity's id.
pub const SCRAPYARD_BRAWL: &str = "activity.scrapyard_brawl";
/// Offline, the match starts at this tick.
pub const BRAWL_START: u32 = 120;
/// Bots keep this far from the middle of a ramp, m: its corners are 6.7 m out,
/// and a truck that takes one crooked rolls over and stays there.
const RAMP_CLEAR_M: f32 = 9.0;
/// Each bot draws from random stream `BOT_STREAM + slot` of the seed.
const BOT_STREAM: u64 = 1 << 33;
/// Driving forward this long without moving a metre is stuck.
const STUCK_TICKS: u32 = 180;
const REVERSE_TICKS: u32 = 120;

/// The activity's rules from its file.
pub fn brawl_def() -> (BrawlDef, f32) {
    let a = crate::activity::find(SCRAPYARD_BRAWL).expect("data/activities/scrapyard_brawl.ron");
    (a.brawl.expect("brawl rules"), a.score.wreck)
}

/// What a bot sees.
#[derive(Clone, Debug, Default)]
pub struct BrawlView {
    /// The tick.
    pub tick: u32,
    /// Its frame.
    pub pos: Vec3,
    /// See `pos`.
    pub rot: Quat,
    /// See `pos`.
    pub vel: Vec3,
    /// The other team's frames, by slot.
    pub enemies: Vec<(usize, Vec3)>,
    /// Its team mates' frames, by slot.
    pub friends: Vec<(usize, Vec3)>,
}

/// A bot's memory.
#[derive(Clone, Debug)]
pub struct BrawlBot {
    /// Its slot.
    pub slot: usize,
    /// What it plays for.
    pub role: BrawlRole,
    /// The holders of its team, by slot.
    holders: Vec<usize>,
    /// Which way from the zone's centre a holder parks, from the seed.
    bearing: Vec3,
    /// The enemy a hunter chases.
    quarry: Option<usize>,
    anchor: (Vec3, u32),
    reverse_until: u32,
    /// Times it got stuck.
    pub stuck: u32,
}

/// The length of `v` along the ground.
fn flat(v: Vec3) -> f32 {
    Vec3::new(v.x, 0.0, v.z).length()
}

/// The one of `all` nearest to `at`; of two as near, the first.
fn nearest(all: &[(usize, Vec3)], at: Vec3) -> Option<(usize, Vec3)> {
    all.iter()
        .min_by(|a, b| flat(a.1 - at).total_cmp(&flat(b.1 - at)))
        .copied()
}

impl BrawlBot {
    /// The bot for `slot` in a match with `seed`.
    pub fn new(def: &BrawlDef, slot: usize, seed: u64) -> Self {
        let team = usize::from(def.team(slot)) * def.team_size;
        let turn = rng::stream(seed, BOT_STREAM + slot as u64).next_u32() as f32 / u32::MAX as f32;
        let a = turn * std::f32::consts::TAU;
        Self {
            slot,
            role: def.bot_role(seed, slot),
            holders: (team..team + def.team_size)
                .filter(|s| def.bot_role(seed, *s) == BrawlRole::Holder)
                .collect(),
            bearing: Vec3::new(libm::cosf(a), 0.0, libm::sinf(a)),
            quarry: None,
            anchor: (Vec3::ZERO, 0),
            reverse_until: 0,
            stuck: 0,
        }
    }

    /// The bots of every slot in a match with `seed`.
    pub fn team_sheet(def: &BrawlDef, slots: usize, seed: u64) -> Vec<Self> {
        (0..slots).map(|s| Self::new(def, s, seed)).collect()
    }

    /// Where it wants to be, whether it is near enough already, and whom it
    /// shoots at.
    fn plan(&mut self, def: &BrawlDef, v: &BrawlView) -> Option<(Vec3, bool, Option<Vec3>)> {
        let b = &def.bots;
        let hunt = |quarry: Option<usize>| {
            let near = nearest(&v.enemies, v.pos)?;
            let kept = v.enemies.iter().find(|e| Some(e.0) == quarry).copied();
            Some(kept.filter(|k| flat(k.1 - v.pos) < flat(near.1 - v.pos) + b.switch_m).unwrap_or(near))
        };
        // Without a zone, everybody hunts.
        let zone = def.hold.filter(|_| self.role != BrawlRole::Hunter);
        let Some(zone) = zone else {
            let target = hunt(self.quarry);
            self.quarry = target.map(|t| t.0);
            return target.map(|t| (t.1, flat(t.1 - v.pos) <= b.stand_off_m, Some(t.1)));
        };
        let centre = Vec3::new(zone.x, 0.0, zone.z);
        let post = centre + self.bearing * (zone.radius_m * b.hold_at);
        if self.role == BrawlRole::Holder {
            // Whoever contests the zone first, then whoever is nearest.
            let target = nearest(&v.enemies, centre)
                .filter(|e| zone.contains(e.1))
                .or_else(|| nearest(&v.enemies, v.pos));
            // Anywhere well inside will do: the exact spot may be taken.
            let there = flat(v.pos - centre) < zone.radius_m * 0.75;
            return Some((post, there, target.map(|t| t.1)));
        }
        // An escort: the holder nearest to the zone, or the zone itself when
        // none is out there, and its side toward the nearest enemy.
        let holders: Vec<(usize, Vec3)> =
            v.friends.iter().filter(|f| self.holders.contains(&f.0)).copied().collect();
        let ward = nearest(&holders, centre).map_or(centre, |h| h.1);
        let threat = nearest(&v.enemies, ward);
        let toward = threat.map_or(self.bearing, |t| {
            Vec3::new(t.1.x - ward.x, 0.0, t.1.z - ward.z).normalize_or(self.bearing)
        });
        // With its holder in the zone it stands in the zone too, in front.
        let (post, reach) = if zone.contains(ward) {
            (centre, zone.radius_m * 0.75)
        } else {
            (ward, b.escort_m)
        };
        let place = clear_of_ramps(def, post + toward * b.escort_m);
        let there = flat(v.pos - post) < reach && clear_of_ramps(def, v.pos) == v.pos;
        Some((place, there, threat.map(|t| t.1)))
    }

    /// The next input.
    pub fn input(&mut self, def: &BrawlDef, v: &BrawlView) -> InputFrame {
        if v.tick < self.reverse_until {
            return InputFrame {
                throttle: InputFrame::axis(-0.6),
                steer: InputFrame::axis(if self.stuck.is_multiple_of(2) { 0.7 } else { -0.7 }),
                ..Default::default()
            };
        }
        let Some((place, there, target)) = self.plan(def, v) else {
            return hold(0);
        };
        let fwd = v.rot * Vec3::NEG_Z;
        let stop = self.role != BrawlRole::Hunter;
        let way = crossing(def, v.pos, place);
        let way = round_ramps(def, v.pos, way.unwrap_or(place)).or(way);
        let mut f = match way {
            Some(way) => drive(v.pos, fwd, v.vel, way, 12.0, false),
            None if !there => drive(v.pos, fwd, v.vel, place, 12.0, stop),
            None => hold(0),
        };
        if f.throttle < InputFrame::axis(0.5) || flat(self.anchor.0 - v.pos) > 1.0 {
            self.anchor = (v.pos, v.tick);
        } else if v.tick.saturating_sub(self.anchor.1) > STUCK_TICKS {
            self.stuck += 1;
            self.reverse_until = v.tick + REVERSE_TICKS;
            self.anchor = (v.pos, v.tick);
        }
        if let Some(enemy) = target.filter(|e| (*e - v.pos).length() < def.bots.fire_m) {
            let (yaw, pitch, range) = AimConfig::builtin().encode_aim_input(v.pos, v.rot, enemy);
            f.aim_yaw = yaw;
            f.aim_pitch = pitch;
            f.aim_range = range;
            f.buttons |= BUTTON_FIRE;
        }
        f
    }
}

/// Where to drive to get from `at` toward `to` when a wreck line is in the
/// way: the near side of the nearest gap, then through it. `None` when no
/// line is in the way.
pub fn crossing(def: &BrawlDef, at: Vec3, to: Vec3) -> Option<Vec3> {
    let m = &def.map;
    let line = [m.lines_z, -m.lines_z]
        .into_iter()
        .filter(|z| (at.z - z) * (to.z - z) < 0.0)
        .min_by(|a, b| (at.z - a).abs().total_cmp(&(at.z - b).abs()))?;
    let gap = m
        .gaps_x
        .iter()
        .copied()
        .min_by(|a, b| (at.x - a).abs().total_cmp(&(at.x - b).abs()))?;
    let side = if at.z > line { 1.0 } else { -1.0 };
    let in_gap = (at.x - gap).abs() < m.gap_m * 0.3;
    Some(if in_gap && (at.z - line).abs() < 10.0 {
        Vec3::new(gap, 0.0, line - side * 12.0)
    } else {
        Vec3::new(gap, 0.0, line + side * 8.0)
    })
}

/// `place`, moved off the ramp it is on.
fn clear_of_ramps(def: &BrawlDef, place: Vec3) -> Vec3 {
    for (x, z) in &def.map.ramps {
        let ramp = Vec3::new(*x, 0.0, *z);
        let off = Vec3::new(place.x - x, 0.0, place.z - z);
        if off.length() < RAMP_CLEAR_M {
            return ramp + off.normalize_or(Vec3::X) * RAMP_CLEAR_M;
        }
    }
    place
}

/// Where to drive to pass the first ramp between `at` and `to`: beside it, on
/// the side the way already leans to. `None` when no ramp is in the way.
fn round_ramps(def: &BrawlDef, at: Vec3, to: Vec3) -> Option<Vec3> {
    let way = Vec3::new(to.x - at.x, 0.0, to.z - at.z);
    let dir = way.normalize_or_zero();
    let side = Vec3::new(-dir.z, 0.0, dir.x);
    def.map
        .ramps
        .iter()
        .filter_map(|(x, z)| {
            let c = Vec3::new(x - at.x, 0.0, z - at.z);
            let (along, across) = (c.dot(dir), c.dot(side));
            let ahead = along > 0.0 && along < way.length();
            (ahead && across.abs() < RAMP_CLEAR_M - 0.5).then_some((along, across, Vec3::new(*x, 0.0, *z)))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, across, ramp)| ramp + side * if across > 0.0 { -RAMP_CLEAR_M } else { RAMP_CLEAR_M })
}

/// The bots and the inputs they chose.
#[derive(Resource, Clone, Default)]
pub struct BrawlPilots(pub Arc<Mutex<(Vec<BrawlBot>, Vec<InputFrame>)>>);

/// What `slot` sees in `world`.
pub fn brawl_view(world: &mut World, slot: usize) -> Option<BrawlView> {
    let tick = world.resource::<Tick>().0;
    let def = world.resource::<BrawlRun>().def.clone();
    let mut frames: Vec<(usize, fate_sim::BodyHandle)> = {
        // A wreck keeps its player's slot until they respawn.
        let mut q = world.query_filtered::<&DriverInput, Without<Wrecked>>();
        let v = world.resource::<Vehicles>();
        v.0.iter()
            .filter_map(|e| q.get(world, e.entity).ok().map(|d| (d.0, e.assembly.root)))
            .collect()
    };
    frames.sort_by_key(|f| f.0);
    let p = world.resource::<Physics>();
    let (_, frame) = *frames.iter().find(|f| f.0 == slot)?;
    if !p.world.body_exists(frame) {
        return None;
    }
    let s = p.world.body_state(frame);
    let team = def.team(slot);
    let (enemies, friends) = frames
        .iter()
        .filter(|f| f.0 != slot && p.world.body_exists(f.1))
        .map(|f| (f.0, p.world.body_state(f.1).pos))
        .partition(|f| def.team(f.0) != team);
    Some(BrawlView {
        tick,
        pos: s.pos,
        rot: s.rot,
        vel: s.lin_vel,
        enemies,
        friends,
    })
}

fn pilot(world: &mut World) {
    let Some(pilots) = world.get_resource::<BrawlPilots>().cloned() else {
        return;
    };
    let def = world.resource::<BrawlRun>().def.clone();
    let running = world.resource::<MatchClock>().running_from.is_some();
    let mut g = pilots.0.lock().expect("brawl pilots");
    let (bots, out) = &mut *g;
    for (i, bot) in bots.iter_mut().enumerate() {
        out[i] = match brawl_view(world, bot.slot) {
            Some(view) if running => bot.input(&def, &view),
            _ => hold(0),
        };
    }
}

/// Player slots in the scene.
#[derive(Resource, Copy, Clone, Debug)]
pub struct BrawlSlots(pub usize);

/// Starts the match offline at [`BRAWL_START`] and ends it at the winning
/// score or the time, unless the activity server drives the clock.
fn offline_clock(tick: Res<Tick>, slots: Res<BrawlSlots>, run: Res<BrawlRun>, mut clock: ResMut<MatchClock>) {
    if clock.server {
        return;
    }
    let t = tick.0;
    if clock.running_from.is_none() && t >= BRAWL_START {
        clock.running_from = Some(t);
        clock.players = slots.0;
    }
    let a = crate::activity::find(SCRAPYARD_BRAWL);
    let length = a.as_ref().and_then(|d| d.duration_s).map(crate::ai::ticks);
    let to_win = a.as_ref().and_then(|d| d.score.to_win);
    if let Some(from) = clock.running_from
        && (length.is_some_and(|l| t >= from + l) || to_win.is_some_and(|w| run.points.iter().any(|p| *p >= w)))
    {
        clock.over = true;
    }
}

/// A rotation of `a` radians about +X, from libm (the same bits everywhere).
fn about_x(a: f32) -> Quat {
    Quat::from_xyzw(libm::sinf(a * 0.5), 0.0, 0.0, libm::cosf(a * 0.5))
}

/// Builds the yard for `slots` players, `team_size` a side, with bots in
/// every slot.
pub fn build_yard(app: &mut App, seed: u64, slots: usize, team_size: usize) -> BrawlPilots {
    let (mut def, per_wreck) = brawl_def();
    def.team_size = team_size;
    let m = def.map.clone();
    physics::install(app);
    vehicle::install(app);
    damage::install(app);
    weapons::install(app);
    lod::install(app);
    crate::props::install(app);
    let half = m.size_m * 0.5;
    let _ = fixed_box(
        app,
        Vec3::new(half, 0.5, half),
        Vec3::new(0.0, -0.5, 0.0),
        Quat::IDENTITY,
        Surface::Asphalt,
    );
    // The wall round the yard.
    for (hx, hz, x, z) in [
        (half, 1.0, 0.0, half),
        (half, 1.0, 0.0, -half),
        (1.0, half, half, 0.0),
        (1.0, half, -half, 0.0),
    ] {
        let _ = fixed_box(app, Vec3::new(hx, 1.5, hz), Vec3::new(x, 1.5, z), Quat::IDENTITY, Surface::Asphalt);
    }
    // Ramps: 12 m long, 1.5 m high at the far end, facing ±Z alternately.
    let rise = libm::asinf(1.5 / 12.0);
    for (k, (x, z)) in m.ramps.iter().enumerate() {
        let tilt = if k % 2 == 0 { rise } else { -rise };
        let _ = fixed_box(app, Vec3::new(3.0, 0.25, 6.0), Vec3::new(*x, 0.5, *z), about_x(tilt), Surface::Asphalt);
    }
    // The wreck lines, with their gaps.
    let lib = content::library().expect("embedded part data");
    let shell = content::prop("prop.wreck_shell").expect("the wreck shell prop");
    let mut k = 0u64;
    for z in [m.lines_z, -m.lines_z] {
        let mut x = -half + m.stack_every_m;
        while x < half - m.stack_every_m * 0.5 {
            if m.gaps_x.iter().all(|g| (x - g).abs() > m.gap_m * 0.5) {
                let at = Isometry::from_pos(Vec3::new(x, 0.05, z));
                crate::props::spawn_prop(&mut app.world, &shell, &lib, at, seed ^ k).expect("a wreck");
                k += 1;
            }
            x += m.stack_every_m;
        }
    }
    let armed = armed_pickup();
    let glib = garage::library();
    for slot in 0..slots {
        let at = brawl::spawn_pose(&def, slot);
        let e = vehicle::spawn_vehicle(app, &armed, glib, at).expect("assemble");
        app.world
            .entity_mut(e)
            .insert((DriverInput(slot), WeaponControl::default(), Team(def.team(slot))));
    }
    let bots = BrawlBot::team_sheet(&def, slots, seed);
    let mut run = BrawlRun::new(def, per_wreck);
    {
        let mut q = app.world.query::<(Entity, &DriverInput)>();
        for (e, d) in q.iter(&app.world) {
            run.own.insert(d.0, e);
        }
    }
    app.world.insert_resource(run);
    app.world.insert_resource(BrawlRespawn(armed));
    app.world.insert_resource(BrawlSlots(slots));
    app.world.init_resource::<CurrentInputs>();
    brawl::install(app);
    let pilots = BrawlPilots(Arc::new(Mutex::new((
        bots,
        vec![InputFrame::default(); slots],
    ))));
    app.world.insert_resource(pilots.clone());
    let chosen = pilots.0.clone();
    app.world.insert_resource(crate::activity::BotInputs(Arc::new(move || {
        chosen.lock().expect("brawl pilots").1.clone()
    })));
    app.fixed.add_systems(
        (
            offline_clock.in_set(crate::physics::PreStep::World),
            pilot.in_set(crate::physics::PostStep::Observe),
        )
            .in_set(FixedUpdate),
    );
    pilots
}

/// Which scene.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BrawlScene {
    /// `activity.scrapyard_brawl`.
    Activity,
    /// `test.brawl.bots12`.
    Bots12,
    /// `bench.brawl30`.
    Bench30,
}

/// See the module docs.
pub struct ScrapyardBrawl {
    scene: BrawlScene,
    pilots: BrawlPilots,
}

impl ScrapyardBrawl {
    /// The scene `scene`.
    pub fn new(scene: BrawlScene) -> Self {
        Self {
            scene,
            pilots: BrawlPilots::default(),
        }
    }

    fn slots(&self) -> usize {
        match self.scene {
            BrawlScene::Activity | BrawlScene::Bots12 => 12,
            BrawlScene::Bench30 => 30,
        }
    }
}

impl Scenario for ScrapyardBrawl {
    fn id(&self) -> &'static str {
        match self.scene {
            BrawlScene::Activity => SCRAPYARD_BRAWL,
            BrawlScene::Bots12 => "test.brawl.bots12",
            BrawlScene::Bench30 => "bench.brawl30",
        }
    }
    fn description(&self) -> &'static str {
        match self.scene {
            BrawlScene::Activity => "Scrapyard Brawl: 6 v 6 armed pickups in the junkyard, to 50 points or 10 minutes; 12 bots offline (FATE-62)",
            BrawlScene::Bots12 => "Scrapyard Brawl with 12 bots for 90 s (FATE-62, golden)",
            BrawlScene::Bench30 => "Scrapyard Brawl with 30 bots, 15 a side: the server tick cost run (FATE-62)",
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.scene {
            BrawlScene::Activity => BRAWL_START + 600 * 60,
            BrawlScene::Bots12 => BRAWL_START + 90 * 60,
            BrawlScene::Bench30 => 7200,
        }
    }
    fn players(&self) -> u8 {
        self.slots() as u8
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        let n = self.slots();
        self.pilots = build_yard(app, seed, n, n / 2);
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        self.pilots.0.lock().expect("brawl pilots").1.clone()
    }
    fn view(&self) -> super::SceneView {
        super::SceneView::chase()
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(ScrapyardBrawl::new(BrawlScene::Activity)),
        || Box::new(ScrapyardBrawl::new(BrawlScene::Bots12)),
        || Box::new(ScrapyardBrawl::new(BrawlScene::Bench30)),
    ]
}
