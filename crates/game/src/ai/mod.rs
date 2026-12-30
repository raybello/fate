//! The Hollow, the first enemy (FATE-50, Plane spec 07a §11): corrupted
//! drones that nest in the world and chase vehicles. Skitters run on the
//! ground over a [`nav::NavGrid`] flow field; Wasps fly at a hover height
//! and keep apart by velocity obstacles ([`steer`]). Nests spawn under the
//! rules in [`spawn`]. Every number is in `data/enemies/hollow.ron`.
//!
//! A drone is an entity with a [`Drone`] and a kinematic physics body with a
//! sensor ball: the sim moves it, so it never pushes a vehicle, and the state
//! hash covers it. Its brain is a small state machine, [`HollowBrain`]:
//!
//! | State | Leaves when |
//! | --- | --- |
//! | `Dormant` | it sees a driven vehicle within `sight_m`, hears gunfire within `gunfire_m`, is hit, or a nest-mate alerts |
//! | `Alert` | `alert_s` has passed: it chases |
//! | `Chase` | it is in reach (`Attack`), loses sight for `lose_target_s` or falls `give_up_m` behind (`Return`), or a Wasp drops below its flee line (`Flee`) |
//! | `Attack` | the target leaves reach (`Chase`) |
//! | `Flee` | it is `give_up_m` from the target (`Return`) |
//! | `Return` | it is home (`Dormant`) or sees a target again (`Alert`) |
//!
//! Drones damage vehicles through [`DroneAttack`] messages; until the
//! vehicle worker's `HitEvent` lands (PR 90) nothing applies them. Vehicles
//! damage drones by ramming them (`mass × Δv / divisor` above `min_kmh`) and
//! through [`HollowHits`], which weapons and abilities write. A kill writes
//! [`HollowKilled`] and counts in the [`HollowLedger`], the solo claim the
//! client sends to the store; the server rolls the drop.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use bevy_ecs::message::{MessageWriter, Messages};
use bevy_ecs::prelude::*;
use fate_core::{App, FixedUpdate, PrevTransform, Tick, Transform, Vec3};
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld,
    QueryFilter, Shape, groups,
};
use serde::Deserialize;

use crate::physics::{BodyShapes, Physics, SimBody, Tint};
use crate::vehicle::{DriverInput, Vehicles};

pub mod anim;
pub mod nav;
pub mod spawn;
pub mod steer;
pub mod swarm;

/// `data/enemies/hollow.ron`, compiled in.
pub const HOLLOW_RON: &str = include_str!("../../../../data/enemies/hollow.ron");

/// How a kind moves.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
pub enum Motion {
    /// On the ground, along the nav grid.
    Ground,
    /// In the air, `hover_m` above the ground.
    Air {
        /// Height above the ground, m.
        hover_m: f32,
    },
}

/// How a kind attacks.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
pub enum Attack {
    /// A hit every `interval_s` on a vehicle within `reach_m` of its body.
    Melee {
        /// Damage per hit.
        damage: f32,
        /// Seconds between hits.
        interval_s: f32,
        /// Reach from the drone's surface, m.
        reach_m: f32,
    },
    /// A beam: `rate_hz` shots a second at a vehicle within `range_m` in
    /// line of sight.
    Beam {
        /// Damage per shot.
        damage: f32,
        /// Shots per second.
        rate_hz: f32,
        /// Range, m.
        range_m: f32,
    },
}

/// One drone kind.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KindDef {
    /// Id (`"hollow.skitter"`), as wave requests name it.
    pub id: String,
    /// Shown name.
    pub name: String,
    /// How it moves.
    pub motion: Motion,
    /// Hit points.
    pub hp: f32,
    /// Top speed, m/s.
    pub speed_mps: f32,
    /// Acceleration, m/s².
    pub accel_mps2: f32,
    /// Collider radius, m.
    pub radius_m: f32,
    /// Mass, kg (for the kinematic body).
    pub mass_kg: f32,
    /// Its attack.
    pub attack: Attack,
    /// Flees below this fraction of its hit points.
    pub flee_below_hp_frac: Option<f32>,
    /// The loot source a kill claims.
    pub loot: String,
    /// Its model (FATE-50 part 2), split into moving parts.
    #[serde(default)]
    pub model: Option<String>,
    /// How each moving part moves (see [`anim`]).
    #[serde(default)]
    pub parts: Vec<anim::PartDef>,
}

/// When a drone notices a target, and when it gives up.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Senses {
    /// Sight range, m (line of sight needed).
    pub sight_m: f32,
    /// Gunfire range, m.
    pub gunfire_m: f32,
    /// Lost-target time before it goes home, s.
    pub lose_target_s: f32,
    /// Range behind a target at which a chase stops, m.
    pub give_up_m: f32,
    /// Wind-up from first sight to the chase, s.
    pub alert_s: f32,
    /// How often a drone looks (a line-of-sight ray), s. Drones take turns.
    pub look_s: f32,
    /// Within this range a Skitter matches its target's velocity, m.
    pub close_in_m: f32,
    /// and closes on it at most this fast, m/s.
    pub close_in_mps: f32,
}

/// Ram damage.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ram {
    /// Rams count above this closing speed, km/h.
    pub min_kmh: f32,
    /// Damage is `mass × Δv / divisor`.
    pub divisor: f32,
    /// A drone is not rammed again for this long, s.
    pub rearm_s: f32,
}

/// Spawn rules (see [`spawn`]).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpawnRules {
    /// Most active drones within `active_within_m` of a player.
    pub max_active: u32,
    /// The range that counts as near a player, m; a nest wakes inside it.
    pub active_within_m: f32,
    /// No spawn this close to a player, m.
    pub min_player_m: f32,
    /// Fewest drones in a nest.
    pub nest_min: u32,
    /// Most drones in a nest.
    pub nest_max: u32,
    /// A cleared nest refills after this long, s.
    pub nest_respawn_s: f32,
    /// Spawn scatter around a nest or wave centre, m.
    pub scatter_m: f32,
    /// A quiet nest with no player this close goes back to sleep, m.
    pub sleep_beyond_m: f32,
}

/// Nav grid settings (see [`nav`]).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavDef {
    /// Cell size, m.
    pub cell_m: f32,
    /// Cells per tile side.
    pub tile_cells: u32,
    /// Smallest walkable ground normal up component.
    pub min_normal_y: f32,
    /// Largest walkable step between neighbours, m.
    pub max_step_m: f32,
    /// Flow field radius around its target, m.
    pub reach_m: f32,
    /// Rebuild a moving target's field this often, s.
    pub rebuild_s: f32,
    /// Walk the navmesh ([`swarm`]) instead of the grid.
    pub navmesh: bool,
}

/// Wasp avoidance (see [`steer::avoid`]).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvoidDef {
    /// Headings tried (a divisor of 16).
    pub samples: u32,
    /// Look-ahead, s.
    pub horizon_s: f32,
    /// Extra gap kept between drones, m.
    pub separation_m: f32,
    /// Skitters crowding closer than that push apart at up to this, m/s.
    pub push_mps: f32,
}

/// `data/enemies/hollow.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize, Resource)]
#[serde(deny_unknown_fields)]
pub struct HollowFile {
    /// Format version (1).
    pub version: u32,
    /// Drone kinds.
    pub kinds: Vec<KindDef>,
    /// Senses.
    pub senses: Senses,
    /// Ram damage.
    pub ram: Ram,
    /// Spawn rules.
    pub spawn: SpawnRules,
    /// Nav grid.
    pub nav: NavDef,
    /// Wasp avoidance.
    pub avoid: AvoidDef,
}

impl HollowFile {
    /// Parses and checks the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let f: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if f.version != 1 {
            return Err(format!("hollow.ron: version {}", f.version));
        }
        for k in &f.kinds {
            let ok = k.hp > 0.0
                && k.speed_mps > 0.0
                && k.accel_mps2 > 0.0
                && k.radius_m > 0.0
                && k.mass_kg > 0.0
                && match k.attack {
                    Attack::Melee {
                        interval_s,
                        reach_m,
                        ..
                    } => interval_s > 0.0 && reach_m > 0.0,
                    Attack::Beam {
                        rate_hz, range_m, ..
                    } => rate_hz > 0.0 && range_m > 0.0,
                };
            if !ok {
                return Err(format!("hollow.ron: {} needs positive numbers", k.id));
            }
        }
        let s = &f.spawn;
        if s.nest_min == 0 || s.nest_min > s.nest_max || s.nest_max > s.max_active {
            return Err("hollow.ron: need 0 < nest_min <= nest_max <= max_active".into());
        }
        if s.min_player_m >= s.active_within_m || s.sleep_beyond_m < s.active_within_m {
            return Err("hollow.ron: need min_player_m < active_within_m <= sleep_beyond_m".into());
        }
        if f.avoid.samples == 0 || 16 % f.avoid.samples != 0 {
            return Err("hollow.ron: avoid.samples must divide 16".into());
        }
        if f.nav.cell_m <= 0.0 || f.nav.tile_cells == 0 {
            return Err("hollow.ron: nav cell_m and tile_cells must be positive".into());
        }
        Ok(f)
    }

    /// A kind's index by id.
    pub fn kind_index(&self, id: &str) -> Option<usize> {
        self.kinds.iter().position(|k| k.id == id)
    }
}

/// The compiled-in file.
pub fn hollow() -> &'static HollowFile {
    static F: OnceLock<HollowFile> = OnceLock::new();
    F.get_or_init(|| HollowFile::parse(HOLLOW_RON).expect("data/enemies/hollow.ron"))
}

/// Seconds to whole ticks (60 Hz), rounded to the nearest tick, at least 1.
pub fn ticks(s: f32) -> u32 {
    ((s * fate_core::TICK_HZ as f32) + 0.5).max(1.0) as u32
}

/// A drone's brain state.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum HollowBrain {
    /// Resting at home.
    Dormant,
    /// Noticed a target; chases after the wind-up.
    Alert,
    /// Closing in.
    Chase,
    /// In reach, attacking.
    Attack,
    /// Hurt, running away (Wasps).
    Flee,
    /// Going home.
    Return,
}

/// One drone.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Drone {
    /// Spawn serial: drones update in this order.
    pub id: u32,
    /// Index into [`HollowFile::kinds`].
    pub kind: usize,
    /// Hit points left.
    pub hp: f32,
    /// HollowBrain state.
    pub brain: HollowBrain,
    /// Tick the state was entered.
    pub since: u32,
    /// Nest index in [`Nests`], or `None` for a wave drone.
    pub nest: Option<usize>,
    /// Where it rests.
    pub home: Vec3,
    /// The vehicle it is after.
    pub target: Option<Entity>,
    /// Last tick it saw its target.
    pub seen: u32,
    /// Next tick it may attack.
    pub next_attack: u32,
    /// Disabled (an EMP) until this tick.
    pub disabled_until: u32,
    /// Not rammed again before this tick.
    pub ram_rearm: u32,
    /// A Skitter's way to its target was clear when it last looked.
    pub clear: bool,
    /// Ground covered, m: the Skitter's gait phase (drawing only).
    pub gait_m: f32,
    /// Unit heading in the ground plane, turned toward the velocity
    /// (drawing only; the body itself never turns, so the state hash does
    /// not see it).
    pub facing: Vec3,
    /// Its kinematic body.
    pub body: BodyHandle,
    /// Position, m (the body follows it).
    pub pos: Vec3,
    /// Velocity, m/s.
    pub vel: Vec3,
    /// Hit points it spawned with (its kind's, times its area's
    /// `hp_mult`).
    pub hp_max: f32,
    /// Its home's offset from its nest's centre (a patrol moves the centre
    /// and keeps the offset).
    pub offset: Vec3,
    /// Walking a patrol leg home at this pace, m/s, instead of its top
    /// speed.
    pub pace_mps: Option<f32>,
}

/// Damage or an EMP on a drone, from a weapon or an ability. Read and
/// cleared each tick.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct DroneHit {
    /// The drone entity.
    pub drone: Entity,
    /// Damage.
    pub damage: f32,
    /// Who did it (a vehicle), for the kill credit and the alert.
    pub by: Option<Entity>,
    /// Disable it for this many ticks (0: none).
    pub disable_ticks: u32,
}

/// Hits on drones waiting for the next tick.
#[derive(Resource, Default, Debug, Clone)]
pub struct HollowHits(pub Vec<DroneHit>);

/// Gunfire heard this tick: where.
#[derive(Resource, Default, Debug, Clone)]
pub struct HollowNoise(pub Vec<Vec3>);

/// What a player's camera sees: nothing spawns inside.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ViewCone {
    /// Camera position.
    pub pos: Vec3,
    /// Unit view direction.
    pub dir: Vec3,
    /// cos of the half angle (the client computes it).
    pub cos_half: f32,
    /// How far it counts, m.
    pub range_m: f32,
}

/// The players' cameras, filled by clients; empty headless.
#[derive(Resource, Default, Debug, Clone)]
pub struct PlayerViews(pub Vec<ViewCone>);

/// A drone hit a vehicle. The vehicle worker turns it into a `HitEvent`
/// with the armour mitigation once PR 90 lands.
#[derive(Message, Copy, Clone, Debug, PartialEq)]
pub struct DroneAttack {
    /// The drone.
    pub drone: Entity,
    /// The vehicle.
    pub target: Entity,
    /// Damage before armour.
    pub damage: f32,
    /// Where it hit.
    pub pos: Vec3,
    /// Tick.
    pub tick: u32,
}

/// A drone died (the world worker's wave hook counts these).
#[derive(Message, Copy, Clone, Debug, PartialEq)]
pub struct HollowKilled {
    /// The drone entity (despawned).
    pub drone: Entity,
    /// The vehicle that killed it.
    pub by: Option<Entity>,
}

/// The kills a player earned, by loot source, since the last claim: the
/// client turns them into `ItemClaim`s in a `SoloRewardClaim`.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct HollowLedger {
    /// First tick not yet claimed.
    pub since: u32,
    /// Kills by loot source.
    pub kills: BTreeMap<String, u16>,
}

impl HollowLedger {
    /// Takes the kills up to `tick`: `(start_tick, end_tick, kills)`.
    pub fn take(&mut self, tick: u32) -> (u32, u32, Vec<(String, u16)>) {
        let out = std::mem::take(&mut self.kills).into_iter().collect();
        let start = self.since;
        self.since = tick + 1;
        (start, tick, out)
    }
}

/// Counters for tests, the HUD and the budget check.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct HollowStats {
    /// Drones spawned.
    pub spawned: u32,
    /// Drones killed.
    pub killed: u32,
    /// Of those, by ramming.
    pub rammed: u32,
    /// Attacks on vehicles.
    pub attacks: u32,
    /// Damage dealt to vehicles, before armour.
    pub damage_dealt: f32,
    /// Live drones within `active_within_m` of a player, now.
    pub active: u32,
    /// The most `active` has been.
    pub peak_active: u32,
}

/// A nest's state.
#[derive(Clone, Debug, PartialEq)]
pub enum NestState {
    /// Nothing spawned; wakes when a player comes in range.
    Asleep,
    /// Spawned: its live drones.
    Awake(Vec<Entity>),
    /// Every drone killed at this tick; refills `nest_respawn_s` later.
    Cleared(u32),
}

/// A place drones live.
#[derive(Clone, Debug, PartialEq)]
pub struct Nest {
    /// Centre.
    pub pos: Vec3,
    /// Its random stream's seed.
    pub seed: u64,
    /// Share of Wasps, 0 to 1; the rest are Skitters.
    pub wasp_share: f32,
    /// State.
    pub state: NestState,
    /// Times it has refilled (each fill draws a new set).
    pub generation: u32,
    /// A world area's own tuning (FATE-128, [`crate::world_areas`]);
    /// `None` keeps the file's nest rules.
    pub area: Option<AreaTuning>,
}

/// How a world area's nest differs from the file's nest rules (FATE-128).
#[derive(Clone, Debug, PartialEq)]
pub struct AreaTuning {
    /// Drones per fill, fewest and most.
    pub count: (u32, u32),
    /// Its drones see a target this far, m (the file's `sight_m` otherwise).
    pub aggro_m: f32,
    /// A drone this far from home gives up its chase and goes home, m.
    pub leash_m: f32,
    /// A cleared area refills after this long, s.
    pub respawn_s: f32,
    /// Hit points times this.
    pub hp_mult: f32,
    /// A patrol's loop of centres (empty: it stays put).
    pub patrol: Vec<Vec3>,
    /// Seconds on each patrol point.
    pub leg_s: f32,
    /// Walking pace between patrol points, m/s.
    pub pace_mps: f32,
    /// A kill claims its kind's loot source plus this (`".t2"`: the
    /// area tier's table, `enemy.hollow_drone.t2`), when that table exists.
    pub loot_suffix: Option<String>,
}

/// The loot source a kill of `def` in nest `area` claims: the area tier's
/// table when it has one, else the kind's own.
pub fn kill_source(def: &KindDef, area: Option<&AreaTuning>) -> String {
    if let Some(s) = area.and_then(|a| a.loot_suffix.as_deref()) {
        let tiered = format!("{}{s}", def.loot);
        if crate::loot::table(&tiered).is_some() {
            return tiered;
        }
    }
    def.loot.clone()
}

/// Every nest. Worldgen places none yet; scenarios and missions add them.
#[derive(Resource, Default, Debug, Clone)]
pub struct Nests(pub Vec<Nest>);

impl Nests {
    /// Adds a nest and returns its index.
    pub fn add(&mut self, pos: Vec3, seed: u64, wasp_share: f32) -> usize {
        self.0.push(Nest {
            pos,
            seed,
            wasp_share,
            state: NestState::Asleep,
            generation: 0,
            area: None,
        });
        self.0.len() - 1
    }

    /// Adds a world area's nest (FATE-128) and returns its index.
    pub fn add_area(&mut self, pos: Vec3, seed: u64, wasp_share: f32, area: AreaTuning) -> usize {
        let i = self.add(pos, seed, wasp_share);
        self.0[i].area = Some(area);
        i
    }
}

/// Per-tick working state: the nav grid, the flow fields and the spawn
/// serial.
#[derive(Resource, Default)]
pub struct HollowWorld {
    /// The nav grid.
    pub grid: nav::NavGrid,
    /// One flow field per chased vehicle: (built at tick, field).
    pub fields: BTreeMap<Entity, (u32, nav::FlowField)>,
    /// The navmesh and the crowd on it, with [`NavDef::navmesh`] on.
    pub swarm: Option<swarm::Swarm>,
    /// Next drone id.
    pub next_id: u32,
}

/// The Hollow systems' set, after the physics step and vehicle damage.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HollowStep;

/// A vehicle a drone may chase: driven by a player.
#[derive(Copy, Clone, Debug)]
struct Target {
    entity: Entity,
    pos: Vec3,
    vel: Vec3,
    mass: f32,
}

/// Spawns one drone of `kind` at `pos`. Returns its entity.
pub fn spawn_drone(world: &mut World, kind: usize, pos: Vec3, nest: Option<usize>) -> Entity {
    let def = world.resource::<HollowFile>().kinds[kind].clone();
    let body = {
        let mut p = world.resource_mut::<Physics>();
        let b = p.world.add_body(&BodyDesc {
            kind: BodyKind::Kinematic,
            pos,
            mass: Some(def.mass_kg),
            ..Default::default()
        });
        // A sensor that pairs only with projectiles: drones never push
        // vehicles, and the solver does no work for drones touching them
        // (contacts are found by `touching` instead).
        let mut c = ColliderDesc::new(Shape::Ball(def.radius_m));
        c.sensor = true;
        c.groups = CollisionGroups::new(groups::SENSOR, groups::PROJECTILE);
        p.world.add_collider(b, &c);
        b
    };
    let id = {
        let mut w = world.resource_mut::<HollowWorld>();
        w.next_id += 1;
        w.next_id - 1
    };
    world.resource_mut::<HollowStats>().spawned += 1;
    let t = Transform {
        pos,
        rot: fate_core::Quat::IDENTITY,
    };
    let tint = match def.motion {
        Motion::Ground => [0.55, 0.05, 0.08],
        Motion::Air { .. } => [0.85, 0.35, 0.05],
    };
    world
        .spawn((
            Drone {
                id,
                kind,
                hp: def.hp,
                brain: HollowBrain::Dormant,
                since: 0,
                nest,
                home: pos,
                target: None,
                seen: 0,
                next_attack: 0,
                disabled_until: 0,
                ram_rearm: 0,
                clear: true,
                gait_m: 0.0,
                facing: Vec3::NEG_Z,
                body,
                pos,
                vel: Vec3::ZERO,
                hp_max: def.hp,
                offset: Vec3::ZERO,
                pace_mps: None,
            },
            SimBody(body),
            BodyShapes {
                shapes: vec![(Shape::Ball(def.radius_m), Isometry::IDENTITY)],
                kind: BodyKind::Kinematic,
            },
            Tint(vec![tint]),
            t,
            PrevTransform(t),
            // What rounds hit (FATE-49's `fly_projectiles`): a cube round
            // the ball, kept on the drone by `sync_hitboxes`.
            crate::weapons::Hitbox {
                pos,
                rot: fate_core::Quat::IDENTITY,
                obb: fate_sim::vehicle::Obb {
                    centre: (0.0, 0.0, 0.0),
                    half: (def.radius_m, def.radius_m, def.radius_m),
                },
            },
        ))
        .id()
}

/// Spawns `count` drones of `kind` scattered around `centre` on the random
/// stream `seed`, for waves (FATE-52 part 3 fills the wave hook with this).
pub fn spawn_group(
    world: &mut World,
    kind: usize,
    count: u32,
    centre: Vec3,
    radius_m: f32,
    seed: u64,
) -> Vec<Entity> {
    let mut rng = fate_core::rng::stream(seed, fate_core::rng::AI);
    (0..count)
        .map(|_| {
            let off = spawn::scatter(&mut rng, radius_m);
            let at = ground_point(world, centre + off, kind);
            spawn_drone(world, kind, at, None)
        })
        .collect()
}

/// `p` moved onto the ground (plus the hover height or the radius).
fn ground_point(world: &World, p: Vec3, kind: usize) -> Vec3 {
    let def = &world.resource::<HollowFile>().kinds[kind];
    let ph = world.resource::<Physics>();
    let y = ground_y(&ph.world, p).unwrap_or(p.y);
    Vec3::new(p.x, y + lift(def), p.z)
}

/// Height of a drone's centre above the ground.
fn lift(def: &KindDef) -> f32 {
    match def.motion {
        Motion::Ground => def.radius_m,
        Motion::Air { hover_m } => hover_m,
    }
}

/// The ground under `p`: a ray down from 50 m above it against terrain.
pub fn ground_y<W: PhysicsWorld + ?Sized>(world: &W, p: Vec3) -> Option<f32> {
    world
        .raycast(
            p + Vec3::new(0.0, 50.0, 0.0),
            Vec3::NEG_Y,
            200.0,
            QueryFilter {
                groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
                exclude_body: None,
                exclude_sensors: true,
                exclude_fixed: false,
            },
        )
        .map(|h| h.point.y)
}

/// Terrain between `a` and `b`?
fn blocked<W: PhysicsWorld + ?Sized>(world: &W, a: Vec3, b: Vec3) -> bool {
    let d = b - a;
    let len = d.length();
    if len < 1e-3 {
        return false;
    }
    world
        .raycast(
            a,
            d / len,
            len,
            QueryFilter {
                groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
                exclude_body: None,
                exclude_sensors: true,
                exclude_fixed: false,
            },
        )
        .is_some()
}

/// A vehicle's attached parts, each with the box around it.
struct Hull {
    bodies: Vec<BodyHandle>,
    /// `None` if a part's box is not known: it could be anywhere.
    boxes: Option<Vec<(Vec3, Vec3)>>,
}

impl Hull {
    fn new<W: PhysicsWorld + ?Sized>(world: &W, bodies: Vec<BodyHandle>) -> Self {
        // Slack for rounding in the ray cast.
        const SLACK: Vec3 = Vec3::splat(0.05);
        let bodies: Vec<BodyHandle> = bodies
            .into_iter()
            .filter(|b| world.body_exists(*b))
            .collect();
        let boxes = bodies
            .iter()
            .map(|b| {
                world
                    .body_bounds(*b)
                    .map(|(lo, hi)| (lo - SLACK, hi + SLACK))
            })
            .collect();
        Self { bodies, boxes }
    }

    /// True if a ray of length `r` from `from` along `dir` misses every part.
    fn missed(&self, from: Vec3, dir: Vec3, r: f32) -> bool {
        let Some(boxes) = &self.boxes else {
            return false;
        };
        let to = from + dir.normalize_or_zero() * r;
        let (lo, hi) = (from.min(to), from.max(to));
        !boxes
            .iter()
            .any(|(a, b)| a.cmple(hi).all() && b.cmpge(lo).all())
    }
}

/// Is vehicle `hull` within `r` of `pos`? One level ray from above `pos`
/// toward the vehicle's frame at `towards` finds its hull: in reach when the hull is
/// within `r` (a ray that starts inside the hull hits at 0). Returns the
/// hit point. A ball cast against every part costs ten times as much.
fn touching<W: PhysicsWorld + ?Sized>(
    world: &W,
    pos: Vec3,
    r: f32,
    towards: Vec3,
    hull: &Hull,
) -> Option<Vec3> {
    // At the frame's height: from a Skitter's height the ray would pass
    // under the body, through the ground clearance.
    let from = Vec3::new(pos.x, towards.y, pos.z);
    // Most of a pack stands too far out: no ray for them.
    if hull.missed(from, towards - from, r) {
        return None;
    }
    let hit = world.raycast(
        from,
        towards - from,
        r,
        QueryFilter {
            groups: CollisionGroups::new(groups::ALL, groups::VEHICLE),
            exclude_body: None,
            exclude_sensors: true,
            exclude_fixed: false,
        },
    )?;
    hull.bodies.contains(&hit.body).then_some(hit.point)
}

/// Drives every drone one tick: hits, spawns, senses, brains, moves,
/// attacks, rams and deaths, in drone-id order.
/// Drops the nav tiles over terrain whose collider swapped this tick, and
/// the flow fields that crossed them (FATE-133): a crater, a dig or a
/// fallen bridge changes the ground the Skitters walk. The tiles rebuild
/// from the new colliders when next needed.
fn nav_dirty(
    terrain: Option<Res<crate::terrain::Terrain>>,
    origin: Option<Res<fate_core::WorldOrigin>>,
    mut hw: ResMut<HollowWorld>,
) {
    let Some(t) = terrain else {
        return;
    };
    if let Some(s) = &mut hw.swarm {
        s.changed(&t.changed);
    }
    if t.swapped.is_empty() {
        return;
    }
    let origin = origin.map(|o| *o).unwrap_or_default();
    let HollowWorld { grid, fields, .. } = &mut *hw;
    for c in &t.swapped {
        let min = origin.to_local(fate_core::WorldPos::new(c.xyz(), Vec3::ZERO));
        let max = min + Vec3::splat(fate_core::CHUNK_SIZE);
        grid.invalidate(min, max);
        let (lo, hi) = grid.cells_of(min, max);
        fields.retain(|_, (_, f)| !f.overlaps(lo, hi));
    }
}

#[allow(clippy::too_many_arguments)] // Bevy system: one parameter per resource.
fn hollow_tick(
    mut commands: Commands,
    tick: Res<Tick>,
    rules: Res<HollowFile>,
    mut p: ResMut<Physics>,
    vehicles: Res<Vehicles>,
    drivers: Query<(), With<DriverInput>>,
    mut hw: ResMut<HollowWorld>,
    mut nests: ResMut<Nests>,
    mut hits: ResMut<HollowHits>,
    mut noise: ResMut<HollowNoise>,
    views: Res<PlayerViews>,
    mut stats: ResMut<HollowStats>,
    mut ledger: ResMut<HollowLedger>,
    mut drones: Query<(Entity, &mut Drone)>,
    (mut attacks, mut killed): (MessageWriter<DroneAttack>, MessageWriter<HollowKilled>),
    (terrain, origin, structures, doors): (
        Option<Res<crate::terrain::Terrain>>,
        Option<Res<fate_core::WorldOrigin>>,
        swarm::Structures,
        swarm::Doors,
    ),
) {
    let now = tick.0;
    let dt = p.cfg.dt;
    let r = &*rules;
    hw.grid.configure(&r.nav);
    let origin = origin.map(|o| *o).unwrap_or_default();
    if !r.nav.navmesh {
        hw.swarm = None;
    } else if hw.swarm.is_none() {
        hw.swarm = Some(swarm::Swarm::default());
    }
    if let Some(off) = hw.swarm.as_mut().and_then(|s| s.recentre(origin)) {
        for (_, mut d) in &mut drones {
            d.pos += off;
            d.home += off;
        }
    }
    let look_every = ticks(r.senses.look_s);

    // The targets: every driven vehicle.
    let mut targets: Vec<Target> = Vec::new();
    let mut parts: BTreeMap<Entity, Hull> = BTreeMap::new();
    for v in &vehicles.0 {
        if drivers.get(v.entity).is_err() || !p.world.body_exists(v.assembly.root) {
            continue;
        }
        let s = p.world.body_state(v.assembly.root);
        targets.push(Target {
            entity: v.entity,
            pos: s.pos,
            vel: s.lin_vel,
            mass: v.assembly.attached_mass(),
        });
        parts.insert(
            v.entity,
            Hull::new(
                &p.world,
                v.assembly
                    .parts
                    .iter()
                    .filter(|pt| pt.attached)
                    .map(|pt| pt.body)
                    .collect(),
            ),
        );
    }
    let players: Vec<Vec3> = targets.iter().map(|t| t.pos).collect();

    // Hits from weapons and abilities.
    let mut damage: BTreeMap<Entity, (f32, Option<Entity>, bool)> = BTreeMap::new();
    for h in hits.0.drain(..) {
        if let Ok((_, mut d)) = drones.get_mut(h.drone) {
            if h.disable_ticks > 0 {
                d.disabled_until = d.disabled_until.max(now + h.disable_ticks);
            }
            if h.damage > 0.0 {
                let e = damage.entry(h.drone).or_insert((0.0, None, false));
                e.0 += h.damage;
                e.1 = h.by.or(e.1);
            }
            if let Some(by) = h.by
                && matches!(d.brain, HollowBrain::Dormant | HollowBrain::Return)
            {
                d.target = Some(by);
                d.brain = HollowBrain::Alert;
                d.since = now;
                d.seen = now;
            }
        }
    }

    // Live drones in id order.
    let mut order: Vec<(u32, Entity)> = drones.iter().map(|(e, d)| (d.id, e)).collect();
    order.sort_unstable();

    // Nest-wide alerts: the first to notice wakes its nest-mates.
    let mut nest_alert: BTreeMap<usize, Entity> = BTreeMap::new();
    let heard: Vec<Vec3> = std::mem::take(&mut noise.0);

    // Senses and brains.
    for &(_, e) in &order {
        let Ok((_, mut d)) = drones.get_mut(e) else {
            continue;
        };
        let def = &r.kinds[d.kind];
        let near = targets.iter().min_by(|a, b| {
            (a.pos - d.pos)
                .length_squared()
                .total_cmp(&(b.pos - d.pos).length_squared())
        });
        // A world area's drones see as far as its aggro radius and give up
        // past its leash (FATE-128).
        let area = d
            .nest
            .and_then(|n| nests.0.get(n))
            .and_then(|n| n.area.as_ref());
        let sight_m = area.map_or(r.senses.sight_m, |a| a.aggro_m);
        let leash_m = area.map(|a| a.leash_m);
        let from_home = d.pos - d.home;
        // Drones take turns to look: one ray each per `look_s`.
        let look = (now + d.id).is_multiple_of(look_every);
        let sees = |t: &Target| {
            look && (t.pos - d.pos).length() <= sight_m
                && !blocked(&p.world, d.pos, t.pos + Vec3::new(0.0, 0.5, 0.0))
        };
        match d.brain {
            HollowBrain::Dormant | HollowBrain::Return => {
                // Pulled back by its leash, it ignores targets until it is
                // halfway home.
                let leashed = d.brain == HollowBrain::Return
                    && d.pace_mps.is_none()
                    && leash_m.is_some_and(|l| from_home.length() > 0.5 * l);
                let by_sight = near.filter(|t| !leashed && sees(t)).map(|t| t.entity);
                let by_noise = heard
                    .iter()
                    .any(|n| (*n - d.pos).length() <= r.senses.gunfire_m)
                    .then(|| near.map(|t| t.entity))
                    .flatten()
                    .filter(|_| !leashed);
                // An area's homes move with its patrol, so only the ground
                // distance counts there.
                let home_d = if area.is_some() {
                    Vec3::new(from_home.x, 0.0, from_home.z).length()
                } else {
                    from_home.length()
                };
                if let Some(t) = by_sight.or(by_noise) {
                    d.target = Some(t);
                    d.brain = HollowBrain::Alert;
                    d.since = now;
                    d.seen = now;
                    if let Some(n) = d.nest {
                        nest_alert.entry(n).or_insert(t);
                    }
                } else if d.brain == HollowBrain::Return && home_d < 2.0 {
                    d.brain = HollowBrain::Dormant;
                    d.since = now;
                    d.target = None;
                    d.pace_mps = None;
                }
            }
            _ => {
                let Some(t) = d
                    .target
                    .and_then(|t| targets.iter().find(|x| x.entity == t))
                else {
                    d.brain = HollowBrain::Return;
                    d.since = now;
                    d.target = None;
                    continue;
                };
                if sees(t) {
                    d.seen = now;
                }
                let dist = (t.pos - d.pos).length();
                let lost = now.saturating_sub(d.seen) >= ticks(r.senses.lose_target_s)
                    || dist > r.senses.give_up_m
                    || leash_m.is_some_and(|l| from_home.length() > l);
                let flee = def.flee_below_hp_frac.is_some_and(|f| d.hp < f * d.hp_max);
                let next = match d.brain {
                    HollowBrain::Alert if now - d.since >= ticks(r.senses.alert_s) => {
                        HollowBrain::Chase
                    }
                    HollowBrain::Alert => HollowBrain::Alert,
                    HollowBrain::Flee if dist > r.senses.give_up_m => HollowBrain::Return,
                    HollowBrain::Flee => HollowBrain::Flee,
                    _ if flee => HollowBrain::Flee,
                    _ if lost => HollowBrain::Return,
                    _ => {
                        let in_reach = match def.attack {
                            // No vehicle is longer than 20 m: skip the cast
                            // when it cannot touch.
                            Attack::Melee { reach_m, .. } => {
                                dist < 10.0 + reach_m
                                    && parts.get(&t.entity).is_some_and(|b| {
                                        touching(&p.world, d.pos, def.radius_m + reach_m, t.pos, b)
                                            .is_some()
                                    })
                            }
                            Attack::Beam { range_m, .. } => {
                                dist <= range_m && now.saturating_sub(d.seen) <= look_every
                            }
                        };
                        if in_reach {
                            HollowBrain::Attack
                        } else {
                            HollowBrain::Chase
                        }
                    }
                };
                if next != d.brain {
                    d.brain = next;
                    d.since = now;
                    if next == HollowBrain::Return {
                        d.target = None;
                        d.pace_mps = None;
                    }
                }
            }
        }
    }
    for &(_, e) in &order {
        let Ok((_, mut d)) = drones.get_mut(e) else {
            continue;
        };
        if let Some(n) = d.nest
            && let Some(&t) = nest_alert.get(&n)
            && matches!(d.brain, HollowBrain::Dormant | HollowBrain::Return)
        {
            d.target = Some(t);
            d.brain = HollowBrain::Alert;
            d.since = now;
            d.seen = now;
        }
    }

    // Flow fields toward every chased vehicle, rebuilt as it moves.
    let chased: Vec<Entity> = if hw.swarm.is_some() {
        Vec::new()
    } else {
        let mut v: Vec<Entity> = order
            .iter()
            .filter_map(|&(_, e)| drones.get(e).ok())
            .filter(|(_, d)| {
                matches!(r.kinds[d.kind].motion, Motion::Ground)
                    && matches!(d.brain, HollowBrain::Chase | HollowBrain::Attack)
            })
            .filter_map(|(_, d)| d.target)
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    hw.fields.retain(|e, _| chased.contains(e));
    for e in chased {
        let Some(t) = targets.iter().find(|t| t.entity == e) else {
            continue;
        };
        let cell = hw.grid.cell_of(t.pos);
        let stale = hw.fields.get(&e).is_none_or(|(at, f)| {
            f.target != cell && now.saturating_sub(*at) >= ticks(r.nav.rebuild_s)
        });
        if stale {
            let HollowWorld { grid, .. } = &mut *hw;
            grid.ensure(&p.world, t.pos, r.nav.reach_m);
            let f = nav::FlowField::build(grid, cell, (r.nav.reach_m / r.nav.cell_m) as i32);
            hw.fields.insert(e, (now, f));
        }
    }

    if let Some(s) = &mut hw.swarm {
        let walkers: Vec<Vec3> = drones
            .iter()
            .filter(|(_, d)| matches!(r.kinds[d.kind].motion, Motion::Ground))
            .map(|(_, d)| d.pos)
            .collect();
        if terrain.is_some() {
            s.structures(&p.world, &structures, &doors);
        }
        s.stream(
            terrain.as_deref(),
            &p.world,
            &players,
            &walkers,
            r.senses.give_up_m,
        );
    }

    // Where each drone wants to go.
    let mut wants: Vec<Vec3> = Vec::with_capacity(order.len());
    let others: Vec<(u32, Vec3, Vec3, f32)> = order
        .iter()
        .filter_map(|&(_, e)| drones.get(e).ok())
        .map(|(_, d)| (d.id, d.pos, d.vel, r.kinds[d.kind].radius_m))
        .collect();
    for &(_, e) in &order {
        let Ok((_, mut d)) = drones.get_mut(e) else {
            wants.push(Vec3::ZERO);
            continue;
        };
        let def = &r.kinds[d.kind];
        let target = d
            .target
            .and_then(|t| targets.iter().find(|x| x.entity == t));
        if matches!(def.motion, Motion::Ground)
            && (now + d.id).is_multiple_of(look_every)
            && let Some(t) = target
        {
            let aim = steer::lead(d.pos, def.speed_mps, t.pos, t.vel);
            d.clear = !blocked(&p.world, d.pos, aim);
        }
        let disabled = now < d.disabled_until;
        let goal: Option<Vec3> = if disabled {
            None
        } else {
            match (d.brain, target) {
                // In reach: keep pace beside it.
                (HollowBrain::Attack, Some(t)) if matches!(def.motion, Motion::Ground) => {
                    Some(d.pos + t.vel)
                }
                (HollowBrain::Chase | HollowBrain::Attack, Some(t)) => {
                    let aim = steer::lead(d.pos, def.speed_mps, t.pos, t.vel);
                    Some(match def.motion {
                        // Straight at the lead point when nothing is in
                        // the way; along the flow field, at full speed,
                        // when terrain is.
                        Motion::Ground if d.clear => aim,
                        Motion::Ground => hw
                            .fields
                            .get(&t.entity)
                            .and_then(|(_, f)| f.next_step(&hw.grid, hw.grid.cell_of(d.pos)))
                            .map_or(aim, |c| {
                                let to = hw.grid.centre(c, d.pos.y) - d.pos;
                                d.pos + to.normalize_or_zero() * 10.0
                            }),
                        Motion::Air { .. } => {
                            // Hold off at 60 % of the beam range.
                            let standoff = match def.attack {
                                Attack::Beam { range_m, .. } => 0.6 * range_m,
                                Attack::Melee { .. } => 0.0,
                            };
                            let away = d.pos - t.pos;
                            let len = away.length();
                            if len > 1e-3 && standoff > 0.0 {
                                t.pos + away * (standoff / len)
                            } else {
                                aim
                            }
                        }
                    })
                }
                (HollowBrain::Flee, Some(t)) => {
                    let away = d.pos - t.pos;
                    Some(d.pos + away.normalize_or_zero() * 20.0)
                }
                (HollowBrain::Return, _) => Some(d.home),
                _ => None,
            }
        };
        // A patrol walks home at its pace; anything else runs.
        let top = match (d.brain, d.pace_mps) {
            (HollowBrain::Return, Some(v)) => v.min(def.speed_mps),
            _ => def.speed_mps,
        };
        let mut want = match goal {
            Some(g) => steer::seek(d.pos, g, top),
            None => Vec3::ZERO,
        };
        // Close in on a vehicle gently: within `close_in_m` plus its braking
        // distance, a Skitter matches the vehicle's velocity and closes at
        // most `close_in_mps`, so only a driver who swerves into it rams it.
        // One in front of the nose is committed: drive at a pack to ram it.
        let mut path = match d.brain {
            HollowBrain::Return => Some(d.home),
            HollowBrain::Chase => target.map(|t| match goal {
                Some(aim) if d.clear => aim,
                _ => t.pos,
            }),
            _ => None,
        };
        if matches!(def.motion, Motion::Ground)
            && !disabled
            && matches!(d.brain, HollowBrain::Chase | HollowBrain::Attack)
            && let Some(t) = target
            && !steer::ahead_of(t.pos, t.vel, d.pos)
            && (t.pos - d.pos).length()
                < r.senses.close_in_m + {
                    // Plus the distance it needs to match the target's speed.
                    let rel = Vec3::new(d.vel.x - t.vel.x, 0.0, d.vel.z - t.vel.z).length();
                    rel * rel / (2.0 * def.accel_mps2)
                }
        {
            // In reach it only keeps pace.
            let close = if d.brain == HollowBrain::Chase {
                steer::seek(d.pos, t.pos, r.senses.close_in_mps)
            } else {
                Vec3::ZERO
            };
            path = None;
            let v = Vec3::new(t.vel.x, 0.0, t.vel.z) + close;
            let len = v.length();
            want = if len > def.speed_mps {
                v * (def.speed_mps / len)
            } else {
                v
            };
        }
        if let Some(s) = &mut hw.swarm
            && matches!(def.motion, Motion::Ground)
        {
            let home = d.brain == HollowBrain::Return;
            // A disabled one brakes and stays.
            let speed = if disabled { 0.0 } else { top };
            s.want(&d, def, speed, want, path.filter(|_| !disabled), home);
        }
        wants.push(want);
    }
    if let Some(s) = &mut hw.swarm {
        s.step(dt);
    }

    // Moves.
    for (&(_, e), &want) in order.iter().zip(&wants) {
        let Ok((_, mut d)) = drones.get_mut(e) else {
            continue;
        };
        let def = &r.kinds[d.kind];
        let disabled = now < d.disabled_until;
        let walked = hw.swarm.as_ref().and_then(|s| s.walked(&d, def, dt));
        let mut want = want;
        if matches!(def.motion, Motion::Air { .. }) {
            want = steer::avoid(
                d.id,
                d.pos,
                want,
                def.radius_m,
                def.speed_mps,
                &others,
                &r.avoid,
            );
        } else if !disabled && walked.is_none() {
            // Skitters push apart where they crowd, so a pack spreads
            // around its target instead of stacking on one spot.
            want += steer::separate(d.id, d.pos, def.radius_m, &others, &r.avoid);
            let len = want.length();
            if len > def.speed_mps {
                want *= def.speed_mps / len;
            }
        }
        let vel = steer::accelerate(d.vel, want, def.accel_mps2 * dt);
        let mut next = d.pos + vel * dt;
        if let Some((at, _)) = walked {
            next = at;
        }
        // Ground or hover height under the new spot.
        let ground = match def.motion {
            _ if walked.is_some() => None,
            Motion::Ground => hw.grid.height_at(next).or_else(|| ground_y(&p.world, next)),
            Motion::Air { .. } => hw.grid.height_at(next).or_else(|| ground_y(&p.world, next)),
        };
        if let Some(gy) = ground {
            let want_y = gy + lift(def);
            next.y = match def.motion {
                Motion::Ground => want_y,
                // Wasps climb and sink at most their speed.
                Motion::Air { .. } => {
                    next.y + (want_y - next.y).clamp(-def.speed_mps * dt, def.speed_mps * dt)
                }
            };
        }
        d.vel = (next - d.pos) / dt;
        if let Some((_, v)) = walked {
            // Its own speed, without the shoves.
            d.vel = Vec3::new(v.x, d.vel.y, v.z);
        }
        d.pos = next;
        let flat = Vec3::new(d.vel.x, 0.0, d.vel.z);
        let flat_len = flat.length();
        d.gait_m += flat_len * dt;
        if flat_len > 0.5 {
            d.facing = (d.facing + (flat / flat_len - d.facing) * 0.15).normalize_or(d.facing);
        }
        let body = d.body;
        p.world.set_body_state(
            body,
            &fate_sim::BodyState {
                pos: next,
                rot: fate_core::Quat::IDENTITY,
                lin_vel: d.vel,
                ang_vel: Vec3::ZERO,
                sleeping: false,
            },
        );
    }

    // Attacks and rams.
    for &(_, e) in &order {
        let Ok((_, mut d)) = drones.get_mut(e) else {
            continue;
        };
        let def = &r.kinds[d.kind];
        if now >= d.disabled_until
            && d.brain == HollowBrain::Attack
            && now >= d.next_attack
            && let Some(t) = d
                .target
                .and_then(|t| targets.iter().find(|x| x.entity == t))
        {
            let (dmg, every, at) = match def.attack {
                Attack::Melee {
                    damage,
                    interval_s,
                    reach_m,
                } => (
                    damage,
                    ticks(interval_s),
                    parts
                        .get(&t.entity)
                        .and_then(|b| touching(&p.world, d.pos, def.radius_m + reach_m, t.pos, b)),
                ),
                Attack::Beam {
                    damage,
                    rate_hz,
                    range_m,
                } => (
                    damage,
                    ticks(1.0 / rate_hz),
                    ((t.pos - d.pos).length() <= range_m
                        && !blocked(&p.world, d.pos, t.pos + Vec3::new(0.0, 0.5, 0.0)))
                    .then_some(t.pos),
                ),
            };
            if let Some(pos) = at {
                attacks.write(DroneAttack {
                    drone: e,
                    target: t.entity,
                    damage: dmg,
                    pos,
                    tick: now,
                });
                stats.attacks += 1;
                stats.damage_dealt += dmg;
                d.next_attack = now + every;
            }
        }
        if now < d.ram_rearm {
            continue;
        }
        for t in &targets {
            let closing = (t.vel - d.vel).length();
            if closing * 3.6 < r.ram.min_kmh || (t.pos - d.pos).length() > 12.0 {
                continue;
            }
            let Some(b) = parts.get(&t.entity) else {
                continue;
            };
            if touching(&p.world, d.pos, def.radius_m + 0.25, t.pos, b).is_some() {
                let e2 = damage.entry(e).or_insert((0.0, None, false));
                e2.0 += t.mass * closing / r.ram.divisor;
                e2.1 = Some(t.entity);
                e2.2 = true;
                d.ram_rearm = now + ticks(r.ram.rearm_s);
                break;
            }
        }
    }

    // Damage and deaths.
    for (e, (dmg, by, ram)) in damage {
        let Ok((_, mut d)) = drones.get_mut(e) else {
            continue;
        };
        d.hp -= dmg;
        if d.hp > 0.0 {
            continue;
        }
        let def = &r.kinds[d.kind];
        if p.world.body_exists(d.body) {
            p.world.remove_body(d.body);
        }
        commands.entity(e).despawn();
        stats.killed += 1;
        if ram {
            stats.rammed += 1;
        }
        if by.is_some() {
            let area = d
                .nest
                .and_then(|n| nests.0.get(n))
                .and_then(|n| n.area.as_ref());
            *ledger.kills.entry(kill_source(def, area)).or_default() += 1;
        }
        killed.write(HollowKilled { drone: e, by });
        if let Some(n) = d.nest
            && let Some(NestState::Awake(alive)) = nests.0.get_mut(n).map(|n| &mut n.state)
        {
            alive.retain(|x| *x != e);
            if alive.is_empty() {
                nests.0[n].state = NestState::Cleared(now);
            }
        }
    }

    // Active count near players.
    let near_r2 = r.spawn.active_within_m * r.spawn.active_within_m;
    let active = drones
        .iter()
        .filter(|(_, d)| d.hp > 0.0)
        .filter(|(_, d)| {
            players
                .iter()
                .any(|p| (*p - d.pos).length_squared() <= near_r2)
        })
        .count() as u32;
    stats.active = active;
    stats.peak_active = stats.peak_active.max(active);

    // Nests: wake, sleep and refill.
    let positions: Vec<Vec3> = drones
        .iter()
        .filter(|(_, d)| d.hp > 0.0)
        .map(|(_, d)| d.pos)
        .collect();
    let mut room = spawn::room(&r.spawn, &positions, &players);
    for (i, n) in nests.0.iter_mut().enumerate() {
        match &n.state {
            NestState::Cleared(at) => {
                if spawn::nest_refilled(&r.spawn, n, *at, now) {
                    n.state = NestState::Asleep;
                    n.generation += 1;
                }
            }
            NestState::Awake(alive) => {
                let quiet = alive.iter().all(|e| {
                    drones
                        .get(*e)
                        .is_ok_and(|(_, d)| d.brain == HollowBrain::Dormant)
                });
                let far = players
                    .iter()
                    .all(|p| (*p - n.pos).length() > r.spawn.sleep_beyond_m);
                if !(quiet && far) {
                    // A patrol moves on: every drone at rest walks to the
                    // next point (FATE-128).
                    if let Some(a) = n.area.as_ref().filter(|a| !a.patrol.is_empty()) {
                        let leg = ticks(a.leg_s);
                        if now.is_multiple_of(leg) {
                            let at = a.patrol[(now / leg) as usize % a.patrol.len()];
                            for e in alive {
                                if let Ok((_, mut d)) = drones.get_mut(*e)
                                    && matches!(d.brain, HollowBrain::Dormant | HollowBrain::Return)
                                    && (d.brain == HollowBrain::Dormant || d.pace_mps.is_some())
                                {
                                    d.home = at + d.offset;
                                    d.brain = HollowBrain::Return;
                                    d.since = now;
                                    d.pace_mps = Some(a.pace_mps);
                                }
                            }
                        }
                    }
                } else {
                    for e in alive {
                        if let Ok((_, d)) = drones.get(*e) {
                            if p.world.body_exists(d.body) {
                                p.world.remove_body(d.body);
                            }
                            commands.entity(*e).despawn();
                        }
                    }
                    n.state = NestState::Asleep;
                }
            }
            NestState::Asleep => {
                let plan = spawn::plan_nest(&r.spawn, n, &players, &views.0, room);
                if let Some(points) = plan {
                    room -= points.len() as u32;
                    let (centre, hp_mult) = (n.pos, n.area.as_ref().map(|a| a.hp_mult));
                    commands.queue(move |world: &mut World| {
                        let alive: Vec<Entity> = points
                            .iter()
                            .map(|&(kind, at)| {
                                let at = ground_point(world, at, kind);
                                let e = spawn_drone(world, kind, at, Some(i));
                                if let Some(m) = hp_mult
                                    && let Some(mut d) = world.get_mut::<Drone>(e)
                                {
                                    d.hp *= m;
                                    d.hp_max = d.hp;
                                    d.offset = at - centre;
                                }
                                e
                            })
                            .collect();
                        world.resource_mut::<Nests>().0[i].state = NestState::Awake(alive);
                    });
                    // Until the command runs, nothing else spawns here.
                    n.state = NestState::Awake(Vec::new());
                }
            }
        }
    }
}

/// Rounds that hit drones (`TargetHit`, from the weapons) become drone hits,
/// credited to the vehicle that fired.
fn take_target_hits(
    mut hits_in: MessageReader<crate::weapons::TargetHit>,
    drones: Query<(), With<Drone>>,
    mut hits: ResMut<HollowHits>,
) {
    for h in hits_in.read() {
        if drones.get(h.target).is_ok() {
            hits.0.push(DroneHit {
                drone: h.target,
                damage: h.damage,
                by: Some(h.shooter),
                disable_ticks: 0,
            });
        }
    }
}

/// Keeps each drone's hit box on it, after it moved.
fn sync_hitboxes(mut q: Query<(&Drone, &mut crate::weapons::Hitbox)>) {
    for (d, mut h) in &mut q {
        h.pos = d.pos;
    }
}

/// The part of vehicle `v` that a hit from `from` lands on: a segment from
/// `from` through the vehicle's frame, resolved like a round
/// ([`crate::weapons::pick_hit`]), so armour shields what is behind it.
/// The frame when the vehicle has no hit boxes.
pub fn struck_part(
    world: &fate_sim::RapierWorld,
    v: &crate::vehicle::VehicleEntry,
    boxes: Option<&crate::weapons::VehicleBoxes>,
    from: Vec3,
) -> usize {
    use crate::weapons::{pick_hit, segment_obb_span};
    let Some(bx) = boxes else { return 0 };
    let to = world.body_state(v.assembly.root).pos;
    let d = to - from;
    let len = d.length();
    if len < 1e-4 {
        return 0;
    }
    // Through the whole vehicle: on past the frame by its radius.
    let b = to + d / len * bx.radius;
    let mut crossed = Vec::new();
    let mut classes = Vec::new();
    for (pi, part) in v.assembly.parts.iter().enumerate() {
        let Some((obb, class)) = bx.parts.get(pi).copied().flatten() else {
            continue;
        };
        if !part.attached || !world.body_exists(part.body) {
            continue;
        }
        let st = world.body_state(part.body);
        if let Some((t0, t1)) = segment_obb_span(from, b, st.pos, st.rot, &obb) {
            crossed.push((t0, t1, classes.len()));
            classes.push((pi, class));
        }
    }
    pick_hit(&crossed, |k| classes[k].1).map_or(0, |(_, k)| classes[k].0)
}

/// Drone attacks become `HitEvent`s on the part struck, less its armour's
/// mitigation (FATE-49's `WeaponsConfig::mitigation`), when the damage
/// model and the weapons are installed.
fn drone_hits_vehicles(
    mut attacks: MessageReader<DroneAttack>,
    drones: Query<&Drone>,
    vehicles: Res<Vehicles>,
    p: Res<Physics>,
    boxes: Option<Res<crate::weapons::Hitboxes>>,
    cfg: Option<Res<crate::weapons::WeaponsConfig>>,
    out: Option<ResMut<Messages<crate::weapons::HitEvent>>>,
) {
    let Some(mut out) = out else {
        attacks.clear();
        return;
    };
    let lib = crate::garage::library();
    for a in attacks.read() {
        let Some(v) = vehicles.0.iter().find(|v| v.entity == a.target) else {
            continue;
        };
        if !p.world.body_exists(v.assembly.root) {
            continue;
        }
        let from = drones.get(a.drone).map_or(a.pos, |d| d.pos);
        let part = struck_part(
            &p.world,
            v,
            boxes.as_ref().and_then(|b| b.0.get(&v.entity)),
            from,
        );
        let armour = v
            .assembly
            .parts
            .get(part)
            .and_then(|pt| lib.part(&pt.part_id))
            .and_then(|d| d.armour_kind());
        let mitigation = cfg.as_ref().map_or(0.0, |c| c.mitigation(armour));
        out.write(crate::weapons::HitEvent {
            shooter: a.drone,
            target_vehicle: v.entity,
            part,
            damage: a.damage * (1.0 - mitigation),
            pos: a.pos,
            tick: a.tick,
        });
    }
}

/// Keeps the message buffers bounded when nothing reads them.
fn bound_messages(mut a: ResMut<Messages<DroneAttack>>, mut k: ResMut<Messages<HollowKilled>>) {
    if a.len() > 4096 {
        a.update();
    }
    if k.len() > 4096 {
        k.update();
    }
}

/// Adds the Hollow: the rules from `data/enemies/hollow.ron`, the resources
/// and [`HollowStep`] after the physics step. Call after
/// [`crate::vehicle::install`].
pub fn install(app: &mut App) {
    app.world.insert_resource(hollow().clone());
    app.world.init_resource::<HollowWorld>();
    app.world.init_resource::<Nests>();
    app.world.init_resource::<HollowHits>();
    app.world.init_resource::<HollowNoise>();
    app.world.init_resource::<PlayerViews>();
    app.world.init_resource::<HollowStats>();
    app.world.init_resource::<HollowLedger>();
    app.world.init_resource::<Messages<DroneAttack>>();
    app.world.init_resource::<Messages<HollowKilled>>();
    app.world
        .init_resource::<Messages<crate::weapons::TargetHit>>();
    app.fixed.add_systems(
        (
            take_target_hits,
            nav_dirty,
            hollow_tick,
            sync_hitboxes,
            drone_hits_vehicles,
            bound_messages,
        )
            .chain()
            .in_set(HollowStep)
            .in_set(crate::physics::PostStep::Hollow)
            .in_set(FixedUpdate),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_parses_and_names_the_wave_kinds() {
        let f = hollow();
        assert!(f.kind_index("hollow.skitter").is_some());
        assert!(f.kind_index("hollow.wasp").is_some());
        assert_eq!(ticks(1.5), 90);
        assert_eq!(ticks(0.2), 12);
    }

    #[test]
    fn the_ledger_hands_out_each_kill_once() {
        let mut l = HollowLedger::default();
        *l.kills.entry("enemy.hollow_drone".into()).or_default() += 3;
        let (a, b, k) = l.take(99);
        assert_eq!((a, b), (0, 99));
        assert_eq!(k, vec![("enemy.hollow_drone".to_string(), 3)]);
        let (a, _, k) = l.take(150);
        assert_eq!(a, 100);
        assert!(k.is_empty());
    }
}
