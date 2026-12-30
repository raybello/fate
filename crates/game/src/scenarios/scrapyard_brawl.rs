//! Scrapyard Brawl scenes (FATE-62, [`crate::brawl`]):
//!
//! | Id | What happens |
//! | --- | --- |
//! | `activity.scrapyard_brawl` | The activity's scene: 12 armed pickups, six a side, in the yard. Offline, bots play every slot from tick 120; on the activity server, the players do |
//! | `test.brawl.bots12` | 12 bots for 90 s (golden) |
//! | `bench.brawl30` | 30 bots, 15 a side: the server tick cost run |
//!
//! The yard is [`crate::brawl_map`]: voxel terrain with a raised pad in the
//! middle, and containers, car stacks and scrap piles for cover.
//!
//! A bot ([`BrawlBot`]) plays the role its team's list and the seed give it
//! (`bots:` in the activity's file): a holder parks in the hold zone, a
//! hunter chases one enemy at a time, an escort stays by a holder. All of
//! them find their way round what stands in the yard ([`YardPlan`]), and fire
//! at an enemy in range that nothing tall hides. A bot's input is a pure
//! function of its memory and what a client sees, like the Quarry Rush bots.

use std::sync::{Arc, Mutex};

use bevy_ecs::prelude::*;
use fate_core::rng::{self, Rng as _};
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::VehicleDef;
use fate_sim::{BodyDesc, BodyHandle, BodyKind, ColliderDesc, PhysicsWorld, Shape};
use fate_world::WorldData;

use super::Scenario;
use super::first_host::{drive, hold};
use super::weapons::armed_pickup;
use crate::activity::MatchClock;
use crate::aim::AimConfig;
use crate::brawl::{self, BrawlDef, BrawlRespawn, BrawlRole, BrawlRun};
use crate::brawl_map::YardPlan;
use crate::damage::Wrecked;
use crate::physics::{self, Physics, Tint};
use crate::terrain::{self, Terrain};
use crate::vehicle::{self, DriverInput, Vehicles};
use crate::weapons::{self, BUTTON_FIRE, Team, WeaponControl};
use crate::{content, damage, garage, lod, structure};

/// The activity's id.
pub const SCRAPYARD_BRAWL: &str = "activity.scrapyard_brawl";
/// Offline, the match starts at this tick.
pub const BRAWL_START: u32 = 120;
/// A bot looks for its way anew this often, ticks.
const ROUTE_TICKS: u32 = 20;
/// Or once it is this near to the point it drives at, m.
const REACHED_M: f32 = 5.0;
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

/// Where a bot wants to be, whether it is near enough already, and whom it
/// would rather shoot at.
type Plan = (Vec3, bool, Option<(usize, Vec3)>);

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
    /// The yard, one plan for all bots of a match.
    yard: Arc<YardPlan>,
    /// The point it drives at, and when to look again.
    way: (Vec3, u32),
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
    /// The bot for `slot` in a match with `seed` in `yard`.
    pub fn new(def: &BrawlDef, yard: Arc<YardPlan>, slot: usize, seed: u64) -> Self {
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
            yard,
            way: (Vec3::ZERO, 0),
            anchor: (Vec3::ZERO, 0),
            reverse_until: 0,
            stuck: 0,
        }
    }

    /// The bots of every slot in a match with `seed`.
    pub fn team_sheet(def: &BrawlDef, slots: usize, seed: u64) -> Vec<Self> {
        let yard = Arc::new(YardPlan::new(&def.map));
        (0..slots).map(|s| Self::new(def, yard.clone(), s, seed)).collect()
    }

    /// `target`, or whoever is nearest of those it can hit from where it is.
    fn shot(&self, def: &BrawlDef, v: &BrawlView, target: Option<(usize, Vec3)>) -> Option<Vec3> {
        let open = |e: &(usize, Vec3)| (e.1 - v.pos).length() < def.bots.fire_m && self.yard.sees(v.pos, e.1);
        let any = || {
            let all: Vec<_> = v.enemies.iter().filter(|e| open(e)).copied().collect();
            nearest(&all, v.pos)
        };
        target.filter(open).or_else(any).map(|e| e.1)
    }

    /// Where it wants to be, whether it is near enough already, and whom it
    /// would rather shoot at.
    fn plan(&mut self, def: &BrawlDef, v: &BrawlView) -> Option<Plan> {
        let b = &def.bots;
        // Without a zone, everybody hunts.
        let zone = def.hold.filter(|_| self.role != BrawlRole::Hunter);
        let Some(zone) = zone else {
            let near = nearest(&v.enemies, v.pos)?;
            let kept = v.enemies.iter().find(|e| Some(e.0) == self.quarry).copied();
            let target = kept
                .filter(|k| flat(k.1 - v.pos) < flat(near.1 - v.pos) + b.switch_m)
                .unwrap_or(near);
            self.quarry = Some(target.0);
            // Near enough only once it has a shot.
            let there = flat(target.1 - v.pos) <= b.stand_off_m && self.yard.sees(v.pos, target.1);
            return Some((target.1, there, Some(target)));
        };
        let centre = Vec3::new(zone.x, 0.0, zone.z);
        if self.role == BrawlRole::Holder {
            // Whoever contests the zone first, then whoever is nearest.
            let target = nearest(&v.enemies, centre)
                .filter(|e| zone.contains(e.1))
                .or_else(|| nearest(&v.enemies, v.pos));
            // Anywhere well inside will do: the exact spot may be taken.
            let there = flat(v.pos - centre) < zone.radius_m * 0.75;
            return Some((centre + self.bearing * (zone.radius_m * b.hold_at), there, target));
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
        Some((post + toward * b.escort_m, flat(v.pos - post) < reach, threat))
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
        let mut f = if there {
            hold(0)
        } else {
            let goal = self.yard.nearest_open(place);
            if v.tick >= self.way.1 || flat(self.way.0 - v.pos) < REACHED_M {
                self.way = (self.yard.toward(v.pos, goal), v.tick + ROUTE_TICKS);
            }
            let last = flat(self.way.0 - goal) < REACHED_M;
            drive(v.pos, fwd, v.vel, self.way.0, 12.0, stop && last)
        };
        if f.throttle < InputFrame::axis(0.5) || flat(self.anchor.0 - v.pos) > 1.0 {
            self.anchor = (v.pos, v.tick);
        } else if v.tick.saturating_sub(self.anchor.1) > STUCK_TICKS {
            self.stuck += 1;
            self.reverse_until = v.tick + REVERSE_TICKS;
            self.anchor = (v.pos, v.tick);
        }
        if let Some(enemy) = self.shot(def, v, target) {
            let (yaw, pitch, range) = AimConfig::builtin().encode_aim_input(v.pos, v.rot, enemy);
            f.aim_yaw = yaw;
            f.aim_pitch = pitch;
            f.aim_range = range;
            f.buttons |= BUTTON_FIRE;
        }
        f
    }
}

/// The bots and the inputs they chose.
#[derive(Resource, Clone, Default)]
pub struct BrawlPilots(pub Arc<Mutex<(Vec<BrawlBot>, Vec<InputFrame>)>>);

/// What `slot` sees in `world`.
pub fn brawl_view(world: &mut World, slot: usize) -> Option<BrawlView> {
    let tick = world.resource::<Tick>().0;
    let team_size = world.resource::<BrawlRun>().def.team_size;
    let team_of = |s: usize| s >= team_size;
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
    let (enemies, friends) = frames
        .iter()
        .filter(|f| f.0 != slot && p.world.body_exists(f.1))
        .map(|f| (f.0, p.world.body_state(f.1).pos))
        .partition(|f| team_of(f.0) != team_of(slot));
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

/// Builds the yard in steps (FATE-65) for `slots` players, `team_size` a
/// side, with bots in every slot.
pub struct YardBuild {
    seed: u64,
    slots: usize,
    def: BrawlDef,
    per_wreck: f32,
    pilots: BrawlPilots,
    stage: YardStage,
    armed: Option<VehicleDef>,
    /// The bodies the terrain keeps loaded around.
    focus: Vec<(BodyHandle, bool)>,
    priming: terrain::Priming,
}

/// What [`YardBuild`] does next.
enum YardStage {
    /// The part library, which the web builds from the models it fetched.
    Library,
    Systems,
    /// What stands in the yard.
    Pieces,
    /// The player slot whose pickup is next.
    Pickup(usize),
    Terrain,
    Rules,
    Done,
}

impl YardBuild {
    /// The build of `seed`.
    pub fn new(seed: u64, slots: usize, team_size: usize) -> Self {
        let (mut def, per_wreck) = brawl_def();
        def.team_size = team_size;
        let bots = BrawlBot::team_sheet(&def, slots, seed);
        let pilots = BrawlPilots(Arc::new(Mutex::new((
            bots,
            vec![InputFrame::default(); slots],
        ))));
        Self {
            seed,
            slots,
            def,
            per_wreck,
            pilots,
            stage: YardStage::Library,
            armed: None,
            focus: Vec::new(),
            priming: terrain::Priming::default(),
        }
    }

    fn next(&mut self, app: &mut App, slice: &fate_core::Slice) {
        self.stage = match self.stage {
            YardStage::Library if garage::prepare_library(slice) => YardStage::Systems,
            YardStage::Library => YardStage::Library,
            YardStage::Systems => {
                self.systems(app);
                YardStage::Pieces
            }
            YardStage::Pieces => {
                self.pieces(app);
                YardStage::Pickup(0)
            }
            YardStage::Pickup(slot) if slot < self.slots => {
                self.pickup(app, slot);
                YardStage::Pickup(slot + 1)
            }
            YardStage::Pickup(_) => {
                self.wrecks(app);
                let focus = std::mem::take(&mut self.focus);
                app.world.resource_mut::<Terrain>().focus.extend(focus);
                YardStage::Terrain
            }
            YardStage::Terrain if terrain::prime_sliced(app, &mut self.priming, slice) => YardStage::Rules,
            YardStage::Terrain => YardStage::Terrain,
            YardStage::Rules => {
                self.rules(app);
                YardStage::Done
            }
            YardStage::Done => YardStage::Done,
        };
    }

    /// The terrain and the systems.
    fn systems(&mut self, app: &mut App) {
        let map = &self.def.map;
        physics::install(app);
        let mut tr = Terrain::new(WorldData::new(self.seed, Box::new(map.source())));
        // The whole yard stays loaded around its middle.
        let reach = map.size_m * 0.5 * std::f32::consts::SQRT_2 + 10.0;
        tr.residency.config.rings = [reach, reach, reach];
        tr.residency.config.sync_m = reach;
        terrain::install(app, tr);
        vehicle::install(app);
        damage::install(app);
        weapons::install(app);
        lod::install(app);
        crate::props::install(app);
        let middle = app.world.resource_mut::<Physics>().world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: Vec3::Y * map.height(0.0, 0.0),
            ..Default::default()
        });
        self.focus = vec![(middle, false)];
        self.armed = Some(armed_pickup());
    }

    /// The containers, stacks and piles, and the bounds.
    fn pieces(&mut self, app: &mut App) {
        let map = &self.def.map;
        for p in map.placed() {
            let (mut shapes, mut tint) = (Vec::new(), Vec::new());
            for (shape, iso, colour) in map.shapes(p.kind) {
                shapes.push((shape, iso));
                tint.push(colour);
            }
            let e = structure::spawn_shapes(&mut app.world, p.at, shapes);
            app.world.entity_mut(e).insert(Tint(tint));
        }
        // An unseen wall inside the bounds, higher than a truck jumps, so
        // nothing catches between two panels.
        let (half, high) = (map.size_m * 0.5, 8.0);
        let mut p = app.world.resource_mut::<Physics>();
        for (hx, hz, x, z) in [
            (half, 0.5, 0.0, half),
            (half, 0.5, 0.0, -half),
            (0.5, half, half, 0.0),
            (0.5, half, -half, 0.0),
        ] {
            let body = p.world.add_body(&BodyDesc {
                kind: BodyKind::Fixed,
                pos: Vec3::new(x + 0.5 * x.signum() * f32::from(x != 0.0), 0.0, z + 0.5 * z.signum() * f32::from(z != 0.0)),
                ..Default::default()
            });
            p.world
                .add_collider(body, &ColliderDesc::new(Shape::Cuboid(Vec3::new(hx, high, hz))));
        }
    }

    /// The pickup of player `slot`, at its spawn.
    fn pickup(&mut self, app: &mut App, slot: usize) {
        let Some(armed) = &self.armed else { return };
        let at = brawl::spawn_pose(&self.def, slot);
        let e = vehicle::spawn_vehicle(app, armed, garage::library(), at).expect("assemble");
        app.world
            .entity_mut(e)
            .insert((DriverInput(slot), WeaponControl::default(), Team(self.def.team(slot))));
        let v = app.world.resource::<Vehicles>();
        let a = &v.0.last().expect("spawned").assembly;
        self.focus.push((a.root, false));
        self.focus.extend(a.wheels.iter().map(|w| (w.body, true)));
    }

    /// The loose wrecks. After the pickups: a client follows the first body
    /// that moves.
    fn wrecks(&self, app: &mut App) {
        let map = &self.def.map;
        let lib = content::library().expect("embedded part data");
        let shell = content::prop("prop.wreck_shell").expect("the wreck shell prop");
        for (k, at) in map.wreck_poses().into_iter().enumerate() {
            crate::props::spawn_prop(&mut app.world, &shell, &lib, at, self.seed ^ k as u64).expect("a wreck");
        }
    }

    /// The match's ledger, its rules and the bots.
    fn rules(&mut self, app: &mut App) {
        let Some(armed) = self.armed.take() else { return };
        let mut run = BrawlRun::new(self.def.clone(), self.per_wreck);
        {
            let mut q = app.world.query::<(Entity, &DriverInput)>();
            for (e, d) in q.iter(&app.world) {
                run.own.insert(d.0, e);
            }
        }
        app.world.insert_resource(run);
        app.world.insert_resource(BrawlRespawn(armed));
        app.world.insert_resource(BrawlSlots(self.slots));
        app.world.init_resource::<CurrentInputs>();
        brawl::install(app);
        app.world.insert_resource(self.pilots.clone());
        let chosen = self.pilots.0.clone();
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
    }
}

impl super::BuildSteps for YardBuild {
    fn step(&mut self, app: &mut App, slice: &fate_core::Slice) -> bool {
        while !matches!(self.stage, YardStage::Done) {
            self.next(app, slice);
            if slice.over() {
                break;
            }
        }
        matches!(self.stage, YardStage::Done)
    }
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
        if let Some(mut steps) = self.steps(seed) {
            super::build_whole(app, steps.as_mut());
        }
    }
    fn steps(&mut self, seed: u64) -> Option<Box<dyn super::BuildSteps>> {
        let n = self.slots();
        let b = YardBuild::new(seed, n, n / 2);
        self.pilots = b.pilots.clone();
        Some(Box::new(b))
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        self.pilots.0.lock().expect("brawl pilots").1.clone()
    }
    fn view(&self) -> super::SceneView {
        super::SceneView {
            plain_ground: true,
            ..super::SceneView::chase()
        }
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
