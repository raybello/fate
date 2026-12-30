//! Quarry Rush scenes (FATE-63, [`crate::quarry`]):
//!
//! | Id | What happens |
//! | --- | --- |
//! | `activity.quarry_rush` | The activity's scene: 12 armed pickups at the spawn rows above the pit. Offline, bots play every slot from tick 120; on the activity server, the players do |
//! | `test.quarry.rush6` | 6 bots, two to a role, for 2 minutes with the first wave at 90 s (golden) |
//! | `bench.quarry.rush30` | 30 bots: the server tick cost run (the veins are the 12-player map's) |
//!
//! A bot ([`QuarryBot`]) plays one role:
//!
//! - **digger**: drives to its spot on a vein, stops and holds Mine; after
//!   three sweeps it creeps forward a metre, so it works a ramp down into
//!   the ore; a full bed drops a pile behind it;
//! - **hauler**: picks up the nearest pile, takes a full bed (or the last of
//!   the piles) to the refinery, and waits by the diggers when there is
//!   nothing to carry;
//! - **guard**: keeps near its digger and shoots the nearest drone in
//!   range, driving at drones that are farther.
//!
//! Its input is a pure function of what a client sees ([`BotView`]), so the
//! activity server's bots can drive the same way from snapshots.

use std::sync::{Arc, Mutex};

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::VehicleDef;
use fate_sim::{BodyDesc, BodyHandle, BodyKind, Isometry, PhysicsWorld};
use fate_world::WorldData;

use super::Scenario;
use super::first_host::{drive, hold};
use super::weapons::armed_pickup;
use crate::activity::MatchClock;
use crate::ai::Drone;
use crate::aim::AimConfig;
use crate::physics::{self, Physics};
use crate::quarry::{self, BUTTON_MINE, OreLoad, QuarryDef, QuarryLayout, QuarryRun, QuarrySource};
use crate::terrain::{self, Terrain};
use crate::vehicle::{self, DriverInput, Vehicles};
use crate::weapons::{self, BUTTON_FIRE, Team, WeaponControl};
use crate::{damage, garage, lod};

/// The activity's id.
pub const QUARRY_RUSH: &str = "activity.quarry_rush";
/// Slots in the activity's scene (the MVP's most players).
pub const QUARRY_SLOTS: usize = 12;
/// Offline, the match starts at this tick.
pub const OFFLINE_START: u32 = 120;

/// The activity's rules from its file.
pub fn quarry_def() -> QuarryDef {
    crate::activity::find(QUARRY_RUSH)
        .and_then(|d| d.quarry)
        .expect("data/activities/quarry_rush.ron has quarry rules")
}

/// A bot's role.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BotRole {
    /// Mines.
    Digger,
    /// Carries piles to the refinery.
    Hauler,
    /// Shoots drones.
    Guard,
}

impl BotRole {
    /// The role of slot `slot`: diggers, haulers and guards in turn.
    pub fn of_slot(slot: usize) -> Self {
        match slot % 3 {
            0 => Self::Digger,
            1 => Self::Hauler,
            _ => Self::Guard,
        }
    }
}

/// What a bot sees: its own vehicle and what any client is sent.
#[derive(Clone, Debug, Default)]
pub struct BotView {
    /// The tick.
    pub tick: u32,
    /// Its frame: position, rotation and velocity.
    pub pos: Vec3,
    /// See `pos`.
    pub rot: Quat,
    /// See `pos`.
    pub vel: Vec3,
    /// Ore in its bed, units.
    pub load: f32,
    /// Ore it has mined, units (its own score line).
    pub mined: f32,
    /// Piles: (position, units).
    pub piles: Vec<(Vec3, f32)>,
    /// Live drones.
    pub drones: Vec<Vec3>,
    /// The other players' frames, by slot.
    pub allies: Vec<(usize, Vec3)>,
}

/// A bot's memory.
#[derive(Clone, Debug)]
pub struct QuarryBot {
    /// Its slot.
    pub slot: usize,
    /// Its role.
    pub role: BotRole,
    /// The digger's spot, m; set on the first tick.
    spot: Option<Vec3>,
    /// Digging since this tick.
    mining_since: Option<u32>,
    /// Ore mined when the current sweep set began.
    mined_at_sweep: f32,
    /// Sweeps in a row that found nothing.
    dry: u32,
    /// Creeping forward until this tick.
    creep_until: u32,
    /// Spots given up on the current vein.
    turn: u32,
    /// Where it last moved a metre from, and when.
    anchor: (Vec3, u32),
    /// Backing out until this tick.
    reverse_until: u32,
    /// Times it got stuck.
    pub stuck: u32,
}

/// Ticks of digging before a digger creeps on (three sweeps of five).
const SWEEP_TICKS: u32 = 15 * 12;
/// Ticks it creeps forward between sweep sets, at [`CREEP_THROTTLE`].
const CREEP_TICKS: u32 = 40;
const CREEP_THROTTLE: f32 = 0.35;
/// Driving forward this long without moving a metre is stuck: it backs out
/// for [`REVERSE_TICKS`].
const STUCK_TICKS: u32 = 180;
const REVERSE_TICKS: u32 = 150;

impl QuarryBot {
    /// A bot for `slot`.
    pub fn new(slot: usize, role: BotRole) -> Self {
        Self {
            slot,
            role,
            spot: None,
            mining_since: None,
            mined_at_sweep: 0.0,
            dry: 0,
            creep_until: 0,
            turn: 0,
            anchor: (Vec3::ZERO, 0),
            reverse_until: 0,
            stuck: 0,
        }
    }

    /// Its memory, for traces.
    pub fn trace(&self) -> String {
        format!(
            "{:?} spot {:?} mining_since {:?} dry {} turn {} stuck {}",
            self.role, self.spot, self.mining_since, self.dry, self.turn, self.stuck
        )
    }

    /// The next input: [`Self::decide`]'s, unless it has been driving
    /// forward without getting anywhere, when it backs out first.
    pub fn input(&mut self, def: &QuarryDef, layout: &QuarryLayout, v: &BotView) -> InputFrame {
        if v.tick < self.reverse_until {
            return InputFrame {
                throttle: InputFrame::axis(-0.6),
                steer: InputFrame::axis(if self.stuck.is_multiple_of(2) { 0.7 } else { -0.7 }),
                ..Default::default()
            };
        }
        let f = self.decide(def, layout, v);
        let d = self.anchor.0 - v.pos;
        if f.throttle < InputFrame::axis(0.5) || Vec3::new(d.x, 0.0, d.z).length() > 1.0 {
            self.anchor = (v.pos, v.tick);
        } else if v.tick.saturating_sub(self.anchor.1) > STUCK_TICKS {
            self.stuck += 1;
            self.reverse_until = v.tick + REVERSE_TICKS;
            self.anchor = (v.pos, v.tick);
            if self.role == BotRole::Digger {
                // Somewhere else on the vein.
                self.turn += 1;
                self.spot = None;
                self.mining_since = None;
            }
        }
        f
    }

    /// What the role wants to do.
    fn decide(&mut self, def: &QuarryDef, layout: &QuarryLayout, v: &BotView) -> InputFrame {
        let fwd = v.rot * Vec3::NEG_Z;
        let go = |t: Vec3, cruise: f32, stop: bool| drive(v.pos, fwd, v.vel, t, cruise, stop);
        match self.role {
            BotRole::Digger => self.dig(def, layout, v, &go),
            BotRole::Hauler => {
                let flat = |a: Vec3, b: Vec3| Vec3::new(a.x - b.x, 0.0, a.z - b.z).length();
                let to_refinery = flat(v.pos, layout.refinery);
                let pile = v
                    .piles
                    .iter()
                    .filter(|(_, u)| *u > 0.0)
                    .min_by(|a, b| flat(a.0, v.pos).total_cmp(&flat(b.0, v.pos)));
                let full = v.load >= def.bed_units * 0.95;
                if v.load > 0.0 && (full || pile.is_none()) {
                    if to_refinery < def.map.refinery_r * 0.6 {
                        return hold(0);
                    }
                    return go(layout.refinery, 12.0, true);
                }
                if let Some((p, _)) = pile {
                    if flat(*p, v.pos) < def.load_m * 0.6 {
                        return hold(0);
                    }
                    return go(*p, 10.0, true);
                }
                // Nothing to carry: wait at the floor's edge toward the
                // refinery.
                let wait = layout.refinery.normalize_or_zero() * (def.map.floor_r - 4.0);
                let wait = Vec3::new(wait.x, def.map.floor_y, wait.z);
                if flat(wait, v.pos) < 4.0 {
                    hold(0)
                } else {
                    go(wait, 10.0, true)
                }
            }
            BotRole::Guard => {
                let aim = AimConfig::builtin();
                let near = v
                    .drones
                    .iter()
                    .min_by(|a, b| (**a - v.pos).length_squared().total_cmp(&(**b - v.pos).length_squared()));
                let mut f = match near {
                    Some(d) if (*d - v.pos).length() > 45.0 => go(*d, 12.0, false),
                    Some(_) => hold(0),
                    // A pile it stopped on: take it in.
                    None if v.load > 0.0 => go(layout.refinery, 12.0, true),
                    None => {
                        // By the digger this guard covers (the slot before
                        // the hauler before it), a little to the side.
                        let buddy = self.slot.saturating_sub(2);
                        let at = v
                            .allies
                            .iter()
                            .find(|(s, _)| *s == buddy)
                            .map_or(Vec3::new(0.0, def.map.floor_y, 0.0), |(_, p)| *p)
                            + Vec3::new(-12.0, 0.0, 12.0);
                        if Vec3::new(at.x - v.pos.x, 0.0, at.z - v.pos.z).length() < 6.0 {
                            hold(0)
                        } else {
                            go(at, 10.0, true)
                        }
                    }
                };
                if let Some(d) = near
                    && (*d - v.pos).length() < 70.0
                {
                    let (yaw, pitch, range) = aim.encode_aim_input(v.pos, v.rot, *d);
                    f.aim_yaw = yaw;
                    f.aim_pitch = pitch;
                    f.aim_range = range;
                    f.buttons |= BUTTON_FIRE;
                }
                f
            }
        }
    }

    fn dig(
        &mut self,
        def: &QuarryDef,
        layout: &QuarryLayout,
        v: &BotView,
        go: &dyn Fn(Vec3, f32, bool) -> InputFrame,
    ) -> InputFrame {
        if layout.veins.is_empty() {
            return hold(0);
        }
        let diggers = self.slot / 3;
        let vein = layout.veins[diggers % layout.veins.len()];
        let turn = self.turn;
        let spot = *self.spot.get_or_insert_with(|| {
            // Each vein's diggers start on its rim nearest the refinery,
            // spread around it, and move round it each time they give a
            // spot up.
            let k = (diggers / layout.veins.len()) as f32;
            let toward = (layout.refinery - vein.centre).normalize_or(Vec3::Z);
            let dir = Quat::from_rotation_y(0.7 * k + 1.1 * turn as f32) * toward;
            let p = vein.centre + dir * (vein.r * 0.8);
            Vec3::new(p.x, def.map.floor_y, p.z)
        });
        if v.tick < self.creep_until {
            return InputFrame {
                throttle: InputFrame::axis(CREEP_THROTTLE),
                ..Default::default()
            };
        }
        let flat = Vec3::new(spot.x - v.pos.x, 0.0, spot.z - v.pos.z);
        let arrive = def.tool.reach_m + 1.5;
        match self.mining_since {
            None => {
                if flat.length() > arrive {
                    go(spot, 10.0, true)
                } else if v.vel.length() < 0.6 {
                    self.mining_since = Some(v.tick);
                    self.mined_at_sweep = v.mined;
                    hold(BUTTON_MINE)
                } else {
                    hold(0)
                }
            }
            Some(since) => {
                if v.tick.saturating_sub(since) < SWEEP_TICKS {
                    return hold(BUTTON_MINE);
                }
                // A set of sweeps done: creep on, or give the spot up after
                // a dry run.
                self.dry = if v.mined - self.mined_at_sweep < 1.0 {
                    self.dry + 1
                } else {
                    0
                };
                if self.dry >= 3 {
                    self.dry = 0;
                    self.turn += 1;
                    self.spot = None;
                    self.mining_since = None;
                    return hold(0);
                }
                self.creep_until = v.tick + CREEP_TICKS;
                self.mining_since = Some(self.creep_until + 20);
                self.mined_at_sweep = v.mined;
                hold(0)
            }
        }
    }
}

/// The bots and the inputs they chose, shared between the scene (which
/// hands the inputs out) and the system that decides them.
#[derive(Resource, Clone, Default)]
pub struct QuarryPilots(pub Arc<Mutex<(Vec<QuarryBot>, Vec<InputFrame>)>>);

/// What `slot` sees in `world`.
pub fn bot_view(world: &mut World, slot: usize) -> Option<BotView> {
    let tick = world.resource::<Tick>().0;
    let mut frames: Vec<(usize, Entity, fate_sim::BodyHandle)> = {
        let mut q = world.query::<&DriverInput>();
        let v = world.resource::<Vehicles>();
        v.0.iter()
            .filter_map(|e| q.get(world, e.entity).ok().map(|d| (d.0, e.entity, e.assembly.root)))
            .collect()
    };
    frames.sort_by_key(|f| f.0);
    let p = world.resource::<Physics>();
    let (_, me, frame) = *frames.iter().find(|f| f.0 == slot)?;
    if !p.world.body_exists(frame) {
        return None;
    }
    let s = p.world.body_state(frame);
    let allies = frames
        .iter()
        .filter(|f| f.0 != slot && p.world.body_exists(f.2))
        .map(|f| (f.0, p.world.body_state(f.2).pos))
        .collect();
    let run = world.resource::<QuarryRun>();
    let piles = run.piles.iter().map(|pl| (pl.pos, pl.units)).collect();
    let mined = run.metrics.get(&slot).map_or(0.0, |m| m.mined);
    let load = world.get::<OreLoad>(me).map_or(0.0, |l| l.0);
    let mut dq = world.query::<&Drone>();
    let mut drones: Vec<(u32, Vec3)> = dq.iter(world).map(|d| (d.id, d.pos)).collect();
    drones.sort_by_key(|d| d.0);
    Some(BotView {
        tick,
        pos: s.pos,
        rot: s.rot,
        vel: s.lin_vel,
        load,
        mined,
        piles,
        drones: drones.into_iter().map(|d| d.1).collect(),
        allies,
    })
}

/// Decides every bot's next input (after the tick, for the next one).
fn pilot(world: &mut World) {
    let Some(pilots) = world.get_resource::<QuarryPilots>().cloned() else {
        return;
    };
    let (def, layout) = {
        let run = world.resource::<QuarryRun>();
        (run.def.clone(), run.layout.clone())
    };
    let running = world.resource::<MatchClock>().running_from.is_some();
    let mut g = pilots.0.lock().expect("quarry pilots");
    let (bots, out) = &mut *g;
    for (i, bot) in bots.iter_mut().enumerate() {
        let f = match bot_view(world, bot.slot) {
            Some(view) if running => bot.input(&def, &layout, &view),
            _ => hold(0),
        };
        out[i] = f;
    }
}

/// Starts the match offline at [`OFFLINE_START`] and ends it on the quota
/// or the timer, unless the activity server drives the clock.
fn offline_clock(
    tick: Res<Tick>,
    slots: Res<QuarrySlots>,
    run: Res<QuarryRun>,
    mut clock: ResMut<MatchClock>,
) {
    if clock.server {
        return;
    }
    let t = tick.0;
    if clock.running_from.is_none() && t >= OFFLINE_START {
        clock.running_from = Some(t);
        clock.players = slots.0;
    }
    let length = crate::activity::find(QUARRY_RUSH)
        .and_then(|d| d.duration_s)
        .map(crate::ai::ticks);
    if let Some(from) = clock.running_from
        && (run.quota_met() || length.is_some_and(|l| t >= from + l))
    {
        clock.over = true;
    }
}

/// Player slots in the scene.
#[derive(Resource, Copy, Clone, Debug)]
pub struct QuarrySlots(pub usize);

/// Builds the quarry for `slots` players from `seed`: the terrain, the
/// pickups at the spawn rows, the Hollow and the rules. Bots drive the
/// first `bots` slots when there are any.
pub fn build_quarry(app: &mut App, seed: u64, slots: usize, bots: usize) -> QuarryPilots {
    let mut b = QuarryBuild::new(seed, slots, bots);
    super::build_whole(app, &mut b);
    b.pilots
}

/// [`build_quarry`] in steps (FATE-65).
pub struct QuarryBuild {
    seed: u64,
    slots: usize,
    pilots: QuarryPilots,
    stage: QuarryStage,
    /// From the first stage on: the map, the armed pickup, and the bodies
    /// the terrain keeps loaded around.
    map: Option<(QuarryDef, QuarryLayout)>,
    armed: Option<VehicleDef>,
    focus: Vec<(BodyHandle, bool)>,
    priming: terrain::Priming,
}

/// What [`QuarryBuild`] does next.
enum QuarryStage {
    /// The part library, which the web builds from the models it fetched.
    Library,
    Systems,
    /// The player slot whose pickup is next.
    Pickup(usize),
    Terrain,
    Rules,
    Done,
}

impl QuarryBuild {
    /// The build of `seed` for `slots` players, `bots` of them bots.
    pub fn new(seed: u64, slots: usize, bots: usize) -> Self {
        let pilots = QuarryPilots(Arc::new(Mutex::new((
            (0..bots).map(|s| QuarryBot::new(s, BotRole::of_slot(s))).collect(),
            vec![InputFrame::default(); bots],
        ))));
        Self {
            seed,
            slots,
            pilots,
            stage: QuarryStage::Library,
            map: None,
            armed: None,
            focus: Vec::new(),
            priming: terrain::Priming::default(),
        }
    }

    fn next(&mut self, app: &mut App, slice: &fate_core::Slice) {
        self.stage = match self.stage {
            QuarryStage::Library if garage::prepare_library(slice) => QuarryStage::Systems,
            QuarryStage::Library => QuarryStage::Library,
            QuarryStage::Systems => {
                self.systems(app);
                QuarryStage::Pickup(0)
            }
            QuarryStage::Pickup(slot) if slot < self.slots => {
                self.pickup(app, slot);
                QuarryStage::Pickup(slot + 1)
            }
            QuarryStage::Pickup(_) => {
                let focus = std::mem::take(&mut self.focus);
                app.world.resource_mut::<Terrain>().focus.extend(focus);
                QuarryStage::Terrain
            }
            QuarryStage::Terrain if terrain::prime_sliced(app, &mut self.priming, slice) => {
                QuarryStage::Rules
            }
            QuarryStage::Terrain => QuarryStage::Terrain,
            QuarryStage::Rules => {
                self.rules(app);
                QuarryStage::Done
            }
            QuarryStage::Done => QuarryStage::Done,
        };
    }

    /// The terrain, the systems and the bodies that anchor the terrain.
    fn systems(&mut self, app: &mut App) {
        let (seed, slots) = (self.seed, self.slots);
        let def = quarry_def();
        // The veins are the 12-player map's (the most the MVP plays); a bigger
        // bench only adds spawn rows.
        let mut layout = QuarryLayout::new(&def, seed, slots.min(QUARRY_SLOTS));
        layout.spawns = quarry::spawn_rows(&def.map, slots);
        physics::install(app);
        let source = QuarrySource {
            map: def.map,
            veins: layout.veins.clone(),
        };
        let mut tr = Terrain::new(WorldData::new(seed, Box::new(source)).share_identical_chunks());
        // The whole map stays loaded around its centre: everything physics or
        // the Hollow can reach loads at once.
        let back = layout.spawns.iter().map(|p| p.length()).fold(0.0, f32::max);
        let reach = (def.map.nest_r + def.waves.spawn_radius_m).max(back) + 40.0;
        tr.residency.config.rings = [reach, reach, reach];
        tr.residency.config.sync_m = reach;
        terrain::install(app, tr);
        vehicle::install(app);
        damage::install(app);
        weapons::install(app);
        lod::install(app);
        crate::ai::install(app);
        // Bodies that only anchor the terrain: the map centre (residency) and
        // each nest (colliders under the drones before a player gets there).
        let anchor = |app: &mut App, pos: Vec3| {
            app.world
                .resource_mut::<Physics>()
                .world
                .add_body(&BodyDesc {
                    kind: BodyKind::Fixed,
                    pos,
                    ..Default::default()
                })
        };
        let centre = anchor(app, Vec3::new(0.0, def.map.floor_y, 0.0));
        let nests: Vec<_> = layout.nests.iter().map(|n| anchor(app, *n)).collect();
        self.armed = Some(armed_pickup());
        self.focus = vec![(centre, false)];
        self.focus.extend(nests.iter().map(|n| (*n, false)));
        self.map = Some((def, layout));
    }

    /// The pickup of player `slot`, at its place in the spawn rows.
    fn pickup(&mut self, app: &mut App, slot: usize) {
        let (Some((_, layout)), Some(armed)) = (&self.map, &self.armed) else {
            return;
        };
        let Some(at) = layout.spawns.get(slot) else {
            return;
        };
        let at = Isometry::from_pos(*at + Vec3::new(0.0, 0.05, 0.0));
        let e = vehicle::spawn_vehicle(app, armed, garage::library(), at).expect("assemble");
        app.world.entity_mut(e).insert((
            DriverInput(slot),
            WeaponControl::default(),
            Team(0),
            OreLoad::default(),
        ));
        let v = app.world.resource::<Vehicles>();
        let a = &v.0.last().expect("spawned").assembly;
        self.focus.push((a.root, false));
        self.focus.extend(a.wheels.iter().map(|w| (w.body, true)));
    }

    /// The run, its rules and the bots.
    fn rules(&mut self, app: &mut App) {
        let (Some((def, layout)), Some(armed)) = (self.map.take(), self.armed.take()) else {
            return;
        };
        let (seed, slots, pilots) = (self.seed, self.slots, self.pilots.clone());
        app.world.insert_resource(QuarryRun::new(def, layout, seed));
        app.world.insert_resource(quarry::QuarryRespawn(Some(armed)));
        app.world.insert_resource(QuarrySlots(slots));
        app.world.init_resource::<CurrentInputs>();
        quarry::install(app);
        app.world.insert_resource(pilots.clone());
        let shared = pilots.clone();
        app.world
            .insert_resource(crate::activity::BotInputs(Arc::new(move || {
                shared.0.lock().expect("quarry pilots").1.clone()
            })));
        app.fixed.add_systems(
            (
                offline_clock
                    .in_set(crate::physics::PreStep::World)
                    .before(quarry::quarry_start),
                pilot.in_set(crate::physics::PostStep::Observe),
            )
                .in_set(FixedUpdate),
        );
    }
}

impl super::BuildSteps for QuarryBuild {
    fn step(&mut self, app: &mut App, slice: &fate_core::Slice) -> bool {
        while !matches!(self.stage, QuarryStage::Done) {
            self.next(app, slice);
            if slice.over() {
                break;
            }
        }
        matches!(self.stage, QuarryStage::Done)
    }
}

/// Which scene.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum QuarryScene {
    /// `activity.quarry_rush`.
    Activity,
    /// `test.quarry.rush6`.
    Rush6,
    /// `bench.quarry.rush30`.
    Bench30,
}

/// See the module docs.
pub struct QuarryRush {
    scene: QuarryScene,
    pilots: QuarryPilots,
}

impl QuarryRush {
    /// The scene `scene`.
    pub fn new(scene: QuarryScene) -> Self {
        Self {
            scene,
            pilots: QuarryPilots::default(),
        }
    }

    fn slots(&self) -> usize {
        match self.scene {
            QuarryScene::Activity => QUARRY_SLOTS,
            QuarryScene::Rush6 => 6,
            QuarryScene::Bench30 => 30,
        }
    }
}

impl Scenario for QuarryRush {
    fn id(&self) -> &'static str {
        match self.scene {
            QuarryScene::Activity => QUARRY_RUSH,
            QuarryScene::Rush6 => "test.quarry.rush6",
            QuarryScene::Bench30 => "bench.quarry.rush30",
        }
    }
    fn description(&self) -> &'static str {
        match self.scene {
            QuarryScene::Activity => "Quarry Rush: mine and deliver the ore quota before the timer while Hollow waves attack; 12 bots offline (FATE-63)",
            QuarryScene::Rush6 => "Quarry Rush, 6 bots two to a role for 2 minutes, the first wave at 90 s (FATE-63, golden)",
            QuarryScene::Bench30 => "Quarry Rush with 30 bots: the server tick cost run (FATE-63)",
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.scene {
            QuarryScene::Activity => OFFLINE_START + 720 * 60,
            QuarryScene::Rush6 => 7200,
            QuarryScene::Bench30 => 7200,
        }
    }
    fn players(&self) -> u8 {
        self.slots() as u8
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        let n = self.slots();
        self.pilots = build_quarry(app, seed, n, n);
    }
    fn steps(&mut self, seed: u64) -> Option<Box<dyn super::BuildSteps>> {
        let n = self.slots();
        let b = QuarryBuild::new(seed, n, n);
        self.pilots = b.pilots.clone();
        Some(Box::new(b))
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        self.pilots.0.lock().expect("quarry pilots").1.clone()
    }
    fn view(&self) -> super::SceneView {
        super::SceneView {
            plain_ground: true,
            chase_distance: Some(14.0),
            chase_height: Some(7.0),
            ..super::SceneView::chase()
        }
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(QuarryRush::new(QuarryScene::Activity)),
        || Box::new(QuarryRush::new(QuarryScene::Rush6)),
        || Box::new(QuarryRush::new(QuarryScene::Bench30)),
    ]
}
