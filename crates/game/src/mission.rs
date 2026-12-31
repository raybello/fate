//! Missions (FATE-37, spec 06b §17): a data-driven runner for the story
//! missions, starting with Mission 1, "First Host".
//!
//! A [`MissionDef`] (`data/missions/<id>.ron`) is a list of [`BeatDef`]s.
//! Each beat has a trigger, events that fire when it starts, objectives the
//! player completes in order, and events that fire when it ends. Positions
//! are named [`AreaDef`]s placed off anchors that world generation provides
//! (the spawn, the gas station, the ford, the settlement site).
//!
//! The runner lives entirely in the fixed step, so a mission replays
//! exactly:
//!
//! - [`mission_input`], before possession and the driver input: while a
//!   cutscene plays it holds the player's vehicle and watches for the skip;
//!   it gates Possession until the mission teaches it; and it turns a held
//!   Interact into a mission action (craft, fit) when one is offered.
//! - [`mission_post`], after scavenging and crafting: cutscene event keys,
//!   objective checks, beat changes, spawns, unlocks, checkpoints, and the
//!   wreck respawn.
//!
//! The HUD reads [`hud`] and [`cutscene_shot`]; audio (FATE-39) reads the
//! [`AudioCue`] messages; the client saves [`save_file`] when a
//! [`MissionEvent::Checkpoint`] arrives and resumes with [`resume`]. The
//! formats are in `docs/specs/mission-format.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use bevy_ecs::message::Message;
use bevy_ecs::prelude::*;
use fate_core::presentation;
use fate_core::vfx::{VfxEvent, VfxKind};
use fate_core::{
    App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec2, Vec3, WorldOrigin, WorldPos,
};
use fate_sim::vehicle::{VehicleDef, iso_inv, iso_mul};
use fate_sim::{Isometry, PhysicsWorld};
use serde::Deserialize;

use crate::cargo::{CargoQueue, LoadCargo};
use crate::craft::{self, CraftQueue, Station};
use crate::cutscene::{self, AreaFrame, Attach, Cue, Playing, Shot};
use crate::garage::{self, FieldToolkit, Workbench};
use crate::items::{Inventory, item_flags};
use crate::physics::{Physics, PostStep, PreStep};
use crate::possess::{self, BUTTON_POSSESS, Possessable, Possession};
use crate::save::{MissionSave, SaveFile};
use crate::scavenge::{BUTTON_INTERACT, SalvageNode, ScavengeStats};
use crate::vehicle::{BUTTON_HANDBRAKE, PartHealth, Vehicles};

/// Every mission file: (repo path, text). A test checks the list against the
/// directory.
pub const MISSION_FILES: &[(&str, &str)] = &[
    (
        "data/missions/m1_first_host.ron",
        include_str!("../../../data/missions/m1_first_host.ron"),
    ),
    (
        "data/missions/m2_running_water.ron",
        include_str!("../../../data/missions/m2_running_water.ron"),
    ),
];

/// The four wheel anchors of the pickup.
pub const WHEELS: [&str; 4] = [
    "ANCHOR_wheel_fl",
    "ANCHOR_wheel_fr",
    "ANCHOR_wheel_rl",
    "ANCHOR_wheel_rr",
];

// ---------------------------------------------------------------- schema --

/// Tuning shared by a mission's beats.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionRules {
    /// Hold Interact this long for a mission action, s.
    pub action_hold_s: f32,
    /// Hold Interact this long to skip a cutscene, s.
    pub skip_hold_s: f32,
    /// Flipped this long is wrecked, s.
    pub flip_respawn_s: f32,
    /// The frame's up axis below this (world y) counts as flipped.
    pub flip_up_y: f32,
    /// Throttle held this long without moving is stuck: respawn, s.
    pub stuck_respawn_s: f32,
    /// ...slower than this, m/s.
    pub stuck_mps: f32,
    /// A Load objective is met once the item rested in the bed this long, s.
    pub load_settle_s: f32,
    /// ...moving slower than this relative to the bed, m/s.
    pub load_rest_mps: f32,
    /// Deliver needs the vehicle at most this fast, m/s.
    pub deliver_max_mps: f32,
    /// Areas reach this far above and below their centre, m.
    pub area_height_m: f32,
}

/// The vehicle the mission starts in.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartDef {
    /// `data/vehicles` id.
    pub vehicle: String,
    /// Tyre part on all four wheels.
    pub tires: String,
    /// Their health, as a fraction.
    pub tire_health: f32,
    /// The area it starts in.
    pub area: String,
    /// Before the mission starts, the player picks exactly one vehicle from
    /// their garage, or the loaner (FATE-98). Mission 1 starts in its story
    /// pickup (false); the vehicle above is then only the fallback.
    #[serde(default)]
    pub choose_vehicle: bool,
}

/// What an area is placed off.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum Anchor {
    /// The player's start in the Dead Town.
    Spawn,
    /// The gas station.
    GasStation,
    /// Where the settlement road fords the river.
    Ford,
    /// The settlement site's centre.
    Settlement,
}

/// Which way an area faces.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub enum Facing {
    /// A direction in the road frame (x right, z along the road).
    Road((f32, f32)),
    /// Towards another area.
    Toward(String),
}

/// A named circle on the ground.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AreaDef {
    /// Id.
    pub id: String,
    /// What it is placed off.
    pub anchor: Anchor,
    /// Offset in the road frame (x right, z along the road), m.
    pub offset: (f32, f32),
    /// Radius, m.
    pub radius_m: f32,
    /// Which way it faces (spawns and respawns face this way).
    pub facing: Facing,
}

/// When a beat starts.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum Trigger {
    /// The mission's start (the first beat).
    Start,
    /// As soon as the previous beat ends.
    Previous,
    /// Once the previous beat ended and the player is in an area.
    EnterArea(String),
}

/// What a beat asks for.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub enum ObjectiveKind {
    /// Be in an area.
    ReachArea(String),
    /// Drive this far, m.
    DriveDistance(f32),
    /// Finish this many scavenges.
    Scavenge(u32),
    /// Craft a recipe with the field toolkit (an extension to Plane's list).
    Craft(String),
    /// Have this many of a part (archetype id) fitted.
    EquipPart(String, u32),
    /// Possess a machine (`data/possessables` id).
    Possess(String),
    /// Get a tagged item into the player's bed (an extension).
    Load(String),
    /// Bring a tagged item, in the bed, into an area.
    Deliver(String, String),
    /// Dig a channel (`channels`) until `done_frac` of it is dug (FATE-52).
    DigChannel(String),
    /// Haul `n` of a cargo item from the depot area (the last) to the
    /// drop-off area (the third), in as many trips as it takes; a broken
    /// one is replaced at the depot (FATE-52).
    Haul(String, u32, String, String),
    /// Run a hold (`holds`): its time counts while its pump stations run,
    /// and its waves spawn on time (FATE-52).
    Hold(String),
    /// Contribute to a settlement project through the store: claim the
    /// reward's loot sources (key, count) with the scavenge claims, give
    /// the project what it needs, and wait until the store reports it
    /// done (FATE-52; see [`crate::project`]). Met at once while the store
    /// mode is off.
    Contribute(String, Vec<(String, u16)>),
}

/// One objective.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectiveDef {
    /// What it asks for.
    pub kind: ObjectiveKind,
    /// The HUD's objective line.
    pub text: String,
    /// A contextual prompt while it is active.
    pub hint: Option<String>,
}

/// A subtitle line.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubtitleDef {
    /// The line.
    pub text: String,
    /// How long it shows, s.
    pub secs: f32,
}

/// What a mission spawns.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub enum SpawnKind {
    /// A `data/prefabs` structure.
    Prefab(String),
    /// The forklift.
    Forklift,
    /// A parked, possessable vehicle (`data/vehicles` id): the crane
    /// (FATE-125).
    Vehicle(String),
    /// A loose cargo crate (a `data/cargo` prefab), optionally on a tagged
    /// forklift's forks.
    Crate(CrateSpawn),
    /// The camp workbench (the `workbench` prefab and a [`Workbench`]).
    Workbench,
    /// Cargo pickups in a row, `count` of a `data/cargo` item (FATE-52: the
    /// pipe sections at the depot).
    Pickups(String, u32),
    /// An old pump station, switched off (FATE-52).
    PumpStation,
    /// The crawler excavator (FATE-52), facing the area's way.
    Excavator,
}

/// A crate to spawn.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrateSpawn {
    /// Cargo prefab id: its size and mass, and what it becomes in the bed.
    pub item: String,
    /// The tag of a forklift to put it on.
    pub on_forks: Option<String>,
}

/// A spawn event.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpawnDef {
    /// What.
    pub what: SpawnKind,
    /// Where (the area's centre, facing its way).
    pub at: String,
    /// A name objectives and cutscenes can refer to.
    pub tag: Option<String>,
}

/// What happens when a beat starts or ends.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub enum EventDef {
    /// Play a cutscene; the beat waits for it.
    Cutscene(String),
    /// Spawn something.
    Spawn(SpawnDef),
    /// Show a subtitle.
    Subtitle(SubtitleDef),
    /// Point the HUD waypoint at an area, or clear it.
    Waypoint(Option<String>),
    /// Set a profile unlock flag.
    Unlock(String),
    /// Save here; a wreck respawns the player in this area.
    Checkpoint(String),
    /// Allow part swaps away from a workbench (an extension).
    FieldToolkit(bool),
    /// An audio cue hook (an extension; FATE-39 plays it).
    Audio(String),
    /// Give the camp a utility (FATE-52: Mission 2's Water): its record in
    /// the save gains it, so its slots and crafting follow.
    GrantUtility(crate::settlement::Utility),
}

/// One beat.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeatDef {
    /// Id.
    pub id: String,
    /// Title for the HUD and docs.
    pub title: String,
    /// When it starts.
    pub trigger: Trigger,
    /// Fired when it starts.
    pub events: Vec<EventDef>,
    /// Done in order.
    pub objectives: Vec<ObjectiveDef>,
    /// Fired when it ends.
    pub done: Vec<EventDef>,
}

/// One `data/missions/*.ron` file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionDef {
    /// Format version (1).
    pub version: u32,
    /// Id, the file stem.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Tuning.
    pub rules: MissionRules,
    /// What a damage wreck costs (FATE-46): `Free` rebuilds the vehicle at
    /// the last checkpoint; `Permanent` leaves it wrecked in the garage and
    /// gives the scrap loaner there. Flips, a lost wheel and getting stuck
    /// always reset for free.
    #[serde(default)]
    pub wreck_mode: crate::damage::WreckMode,
    /// The starting vehicle.
    pub start: StartDef,
    /// Named places.
    pub areas: Vec<AreaDef>,
    /// The beats, in order.
    pub beats: Vec<BeatDef>,
    /// Channels to dig (FATE-52; `DigChannel`).
    #[serde(default)]
    pub channels: Vec<crate::channel::ChannelDef>,
    /// Holds against Hollow waves (FATE-52; `Hold`).
    #[serde(default)]
    pub holds: Vec<crate::waves::HoldDef>,
}

impl MissionDef {
    /// Parses and checks a mission: every area, tag, recipe, cutscene and
    /// prefab it names exists.
    pub fn parse(text: &str) -> Result<Self, String> {
        let m: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if m.version != 1 {
            return Err(format!("unsupported mission version {}", m.version));
        }
        let area = |a: &str| -> Result<(), String> {
            if m.areas.iter().any(|x| x.id == a) {
                Ok(())
            } else {
                Err(format!("{}: unknown area {a:?}", m.id))
            }
        };
        area(&m.start.area)?;
        for c in &m.channels {
            c.check().map_err(|e| format!("{}: {e}", m.id))?;
        }
        for h in &m.holds {
            h.check().map_err(|e| format!("{}: {e}", m.id))?;
            area(&h.area)?;
        }
        crate::content::vehicle(&m.start.vehicle).map_err(|e| format!("{}: {e}", m.id))?;
        for a in &m.areas {
            if let Facing::Toward(t) = &a.facing {
                area(t)?;
            }
        }
        if m.beats.first().map(|b| &b.trigger) != Some(&Trigger::Start) {
            return Err(format!("{}: the first beat must have trigger Start", m.id));
        }
        let mut tags = BTreeSet::new();
        for b in &m.beats {
            for e in b.events.iter().chain(&b.done) {
                match e {
                    EventDef::Cutscene(id) => {
                        let t = cutscene::get(id)
                            .ok_or_else(|| format!("{}: unknown cutscene {id:?}", m.id))?;
                        area(&t.anchor)?;
                    }
                    EventDef::Spawn(s) => {
                        area(&s.at)?;
                        if let SpawnKind::Prefab(p) = &s.what
                            && fate_world::prefab::get(p).is_none()
                        {
                            return Err(format!("{}: unknown prefab {p:?}", m.id));
                        }
                        if let SpawnKind::Vehicle(v) = &s.what {
                            crate::content::vehicle(v).map_err(|e| format!("{}: {e}", m.id))?;
                        }
                        if let Some(t) = &s.tag {
                            tags.insert(t.clone());
                        }
                    }
                    EventDef::Waypoint(Some(a)) | EventDef::Checkpoint(a) => area(a)?,
                    _ => {}
                }
            }
            if let Trigger::EnterArea(a) = &b.trigger {
                area(a)?;
            }
            for o in &b.objectives {
                match &o.kind {
                    ObjectiveKind::ReachArea(a) => area(a)?,
                    ObjectiveKind::Craft(r) if craft::recipe(r).is_none() => {
                        return Err(format!("{}: unknown recipe {r:?}", m.id));
                    }
                    ObjectiveKind::Possess(p) if possess::def(p).is_none() && !tags.contains(p) => {
                        return Err(format!("{}: unknown possessable or tag {p:?}", m.id));
                    }
                    ObjectiveKind::Load(t) if !tags.contains(t) => {
                        return Err(format!("{}: tag {t:?} is not spawned before", m.id));
                    }
                    ObjectiveKind::Haul(item, _, to, depot) => {
                        area(to)?;
                        area(depot)?;
                        let lib = crate::content::cargo_library().map_err(|e| e.to_string())?;
                        if lib.get(item).is_none() {
                            return Err(format!("{}: unknown cargo item {item:?}", m.id));
                        }
                    }
                    ObjectiveKind::Hold(h) if !m.holds.iter().any(|x| &x.id == h) => {
                        return Err(format!("{}: unknown hold {h:?}", m.id));
                    }
                    ObjectiveKind::DigChannel(c) if !m.channels.iter().any(|x| &x.id == c) => {
                        return Err(format!("{}: unknown channel {c:?}", m.id));
                    }
                    ObjectiveKind::Deliver(t, a) => {
                        area(a)?;
                        if !tags.contains(t) {
                            return Err(format!("{}: tag {t:?} is not spawned before", m.id));
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(m)
    }

    /// The `data/vehicles` ids it can put in the world: the start vehicle
    /// and every vehicle a beat spawns (FATE-132: the web client fetches
    /// their models before the scene is built).
    pub fn spawned_vehicles(&self) -> Vec<String> {
        let mut out = vec![self.start.vehicle.clone()];
        for b in &self.beats {
            for e in b.events.iter().chain(&b.done) {
                if let EventDef::Spawn(SpawnDef {
                    what: SpawnKind::Vehicle(v),
                    ..
                }) = e
                {
                    out.push(v.clone());
                }
            }
        }
        out
    }

    /// The area with `id`.
    pub fn area(&self, id: &str) -> Option<&AreaDef> {
        self.areas.iter().find(|a| a.id == id)
    }
}

/// Every mission, parsed once.
pub fn library() -> &'static [MissionDef] {
    static LIB: OnceLock<Vec<MissionDef>> = OnceLock::new();
    LIB.get_or_init(|| {
        MISSION_FILES
            .iter()
            .map(|(path, text)| MissionDef::parse(text).unwrap_or_else(|e| panic!("{path}: {e}")))
            .collect()
    })
}

/// The mission with `id`.
pub fn get(id: &str) -> Option<&'static MissionDef> {
    library().iter().find(|m| m.id == id)
}

// --------------------------------------------------------------- runtime --

/// Where world generation put the anchors, and the ground height, to place
/// a mission's areas.
pub struct Anchors {
    /// The spawn.
    pub spawn: WorldPos,
    /// The gas station.
    pub gas_station: WorldPos,
    /// The ford.
    pub ford: WorldPos,
    /// The settlement site.
    pub settlement: WorldPos,
    /// Unit direction of the settlement road (x, z), town to site.
    pub road: Vec2,
    /// Ground height at an absolute (x, z), m.
    pub ground: Box<dyn Fn(f32, f32) -> f32>,
}

fn abs(p: WorldPos) -> Vec3 {
    p.chunk.as_vec3() * fate_core::CHUNK_SIZE + p.local
}

/// Whether every pump station `def` needs is running.
pub(crate) fn hold_running(world: &World, run: &MissionRun, def: &crate::waves::HoldDef) -> bool {
    def.needs_on.iter().all(|t| {
        run.tags
            .get(t)
            .is_some_and(|x| crate::pump::is_on(world, x.entity))
    })
}

/// One tick of hold `id`: counts its time while its stations run, spawns
/// the waves that are due through the [`crate::waves::WaveHook`], and drops
/// drones that are gone. Done once its time is up.
fn hold_step(world: &mut World, run: &mut MissionRun, id: &str) -> bool {
    use crate::waves::{HoldState, HollowSpawner, NoSpawner, WaveHook, WaveRequest};
    let Some(def) = run.def.holds.iter().find(|h| h.id == id) else {
        return true;
    };
    if world
        .get_resource::<HoldState>()
        .is_none_or(|s| s.hold != id)
    {
        world.insert_resource(HoldState {
            hold: id.to_string(),
            ..Default::default()
        });
    }
    if !world.contains_resource::<WaveHook>() {
        let hook: Box<dyn crate::waves::WaveSpawner> =
            if world.contains_resource::<crate::ai::HollowFile>() {
                Box::new(HollowSpawner::default())
            } else {
                Box::new(NoSpawner)
            };
        world.insert_resource(WaveHook(hook));
    }
    let dt = world.resource::<crate::physics::Physics>().cfg.dt;
    let running = hold_running(world, run, def);
    let origin = *world.resource::<WorldOrigin>();
    let centre = run.areas[&def.area].local(&origin);
    let tick = u64::from(world.resource::<Tick>().0);
    let seed = world
        .get_resource::<crate::terrain::Terrain>()
        .map_or(0, |t| t.world.seed);
    let mut st = world.resource::<HoldState>().clone();
    if running {
        st.elapsed_s += dt;
    }
    // The waves start with the clock: once every station runs.
    while let Some(w) = def.waves.get(st.waves_spawned as usize)
        && (running || st.elapsed_s > 0.0)
        && w.at_s <= st.elapsed_s
    {
        let req = WaveRequest {
            hold: id.to_string(),
            wave: st.waves_spawned,
            enemies: w.enemies.clone(),
            centre,
            radius_m: def.spawn_radius_m,
            tick,
            seed: crate::waves::wave_seed(seed, id, st.waves_spawned),
        };
        let spawned =
            world.resource_scope(|world, mut hook: Mut<WaveHook>| hook.0.spawn(world, &req));
        st.spawned += spawned.len() as u32;
        st.alive.extend(spawned);
        st.waves_spawned += 1;
    }
    let before = st.alive.len();
    st.alive
        .retain(|e| world.get::<crate::ai::Drone>(*e).is_some());
    st.killed += (before - st.alive.len()) as u32;
    let done = st.elapsed_s >= def.duration_s;
    world.insert_resource(st);
    if done {
        world.resource_scope(|world, mut hook: Mut<WaveHook>| hook.0.clear(world, id));
    }
    done
}

/// How many `item`s the player's vehicle carries.
pub(crate) fn mission_vehicle_count(world: &World, item: &str) -> u32 {
    player_vehicle(world).map_or(0, |v| crate::haul::bed_count(world, v, item))
}

/// Places every channel of `def` off `anchors`, each sample on the
/// untouched ground (FATE-52).
pub fn resolve_channels(
    def: &MissionDef,
    anchors: &Anchors,
) -> BTreeMap<String, crate::channel::Channel> {
    let fwd = Vec3::new(anchors.road.x, 0.0, anchors.road.y);
    let right = Vec3::new(-fwd.z, 0.0, fwd.x);
    def.channels
        .iter()
        .map(|c| {
            let base = abs(match c.anchor {
                Anchor::Spawn => anchors.spawn,
                Anchor::GasStation => anchors.gas_station,
                Anchor::Ford => anchors.ford,
                Anchor::Settlement => anchors.settlement,
            });
            let points: Vec<(f32, f32)> = c
                .points
                .iter()
                .map(|o| {
                    let p = base + right * o.0 + fwd * o.1;
                    (p.x, p.z)
                })
                .collect();
            (
                c.id.clone(),
                crate::channel::Channel::along(&points, &*anchors.ground, c.depth_m, c.done_frac),
            )
        })
        .collect()
}

/// Places every area of `def` off `anchors`.
pub fn resolve_areas(def: &MissionDef, anchors: &Anchors) -> BTreeMap<String, Area> {
    let fwd = Vec3::new(anchors.road.x, 0.0, anchors.road.y);
    let right = Vec3::new(-fwd.z, 0.0, fwd.x);
    let centre = |a: &AreaDef| {
        let base = abs(match a.anchor {
            Anchor::Spawn => anchors.spawn,
            Anchor::GasStation => anchors.gas_station,
            Anchor::Ford => anchors.ford,
            Anchor::Settlement => anchors.settlement,
        });
        let p = base + right * a.offset.0 + fwd * a.offset.1;
        Vec3::new(p.x, (anchors.ground)(p.x, p.z), p.z)
    };
    let centres: BTreeMap<&str, Vec3> = def
        .areas
        .iter()
        .map(|a| (a.id.as_str(), centre(a)))
        .collect();
    def.areas
        .iter()
        .map(|a| {
            let c = centres[a.id.as_str()];
            let dir = match &a.facing {
                Facing::Road((x, z)) => right * *x + fwd * *z,
                Facing::Toward(t) => {
                    let d = centres[t.as_str()] - c;
                    Vec3::new(d.x, 0.0, d.z)
                }
            }
            .normalize_or(fwd);
            (
                a.id.clone(),
                Area {
                    frame: AreaFrame {
                        pos: WorldPos::new(glam::I64Vec3::ZERO, c),
                        right: Vec3::new(-dir.z, 0.0, dir.x),
                        fwd: dir,
                    },
                    radius: a.radius_m,
                },
            )
        })
        .collect()
}

/// A placed area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    /// Its centre and facing.
    pub frame: AreaFrame,
    /// Radius, m.
    pub radius: f32,
}

impl Area {
    /// Its centre in local coordinates.
    pub fn local(&self, origin: &WorldOrigin) -> Vec3 {
        origin.to_local(self.frame.pos)
    }

    /// Yaw about +Y that faces its way (0 faces −Z).
    pub fn yaw(&self) -> f32 {
        libm::atan2f(-self.frame.fwd.x, -self.frame.fwd.z)
    }

    /// Whether a local point is inside it.
    pub fn contains(&self, origin: &WorldOrigin, p: Vec3, height: f32) -> bool {
        let c = self.local(origin);
        Vec3::new(p.x - c.x, 0.0, p.z - c.z).length() <= self.radius && (p.y - c.y).abs() <= height
    }
}

/// Something a mission spawned.
#[derive(Clone, Debug, PartialEq)]
pub struct Tagged {
    /// Its entity (despawned once a crate is loaded as cargo).
    pub entity: Entity,
    /// Its body, for loose crates.
    pub body: Option<fate_sim::BodyHandle>,
    /// The cargo prefab it becomes in a bed, for crates.
    pub item: Option<String>,
    /// Loaded into the player's bed.
    pub loaded: bool,
}

/// What the HUD, audio and saves hear.
#[derive(Clone, Debug, PartialEq)]
pub enum MissionEvent {
    /// A beat started.
    BeatStarted {
        /// Its index.
        beat: usize,
        /// Its title.
        title: String,
    },
    /// An objective became current.
    ObjectiveStarted {
        /// Its HUD line.
        text: String,
    },
    /// An objective was met.
    ObjectiveDone {
        /// Its HUD line.
        text: String,
    },
    /// A subtitle.
    Subtitle {
        /// The line.
        text: String,
    },
    /// A cutscene started.
    CutsceneStarted {
        /// Its id.
        id: String,
    },
    /// A cutscene ended.
    CutsceneEnded {
        /// Its id.
        id: String,
        /// Skipped by the player.
        skipped: bool,
    },
    /// A profile flag was set.
    Unlocked {
        /// The flag.
        flag: String,
    },
    /// A checkpoint: the client saves now.
    Checkpoint {
        /// The beat.
        beat: usize,
    },
    /// A mission action ran.
    Action {
        /// What (`craft`, `fit`).
        verb: String,
        /// Its error, if it failed.
        error: Option<String>,
    },
    /// The player was respawned at the checkpoint.
    Respawned,
    /// The mission is complete.
    Completed,
}

/// Mission events. Cleared every tick unless `keep` is set.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct MissionEvents {
    /// Events, oldest first.
    pub events: Vec<MissionEvent>,
    /// Keep them across ticks (a client drains them).
    pub keep: bool,
}

/// An audio cue hook for FATE-39: the audio worker maps `cue` to a sound.
/// Written in the fixed step, never read there, so it stays out of the state
/// hash.
#[derive(Message, Clone, Debug, PartialEq)]
pub struct AudioCue {
    /// Cue id, for example `m1.spark.impact`.
    pub cue: String,
    /// Where, in local coordinates; `None` is not positional (music).
    pub pos: Option<Vec3>,
    /// The tick.
    pub tick: u32,
}

/// The action a held Interact is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionHold {
    /// The offered action's verb, if any.
    pub verb: Option<String>,
    /// Ticks held.
    pub ticks: u32,
    /// Interact must be released before the next action.
    pub needs_release: bool,
    /// Run it in [`mission_post`] this tick.
    pub fire: bool,
}

/// A running mission.
#[derive(Resource, Clone, Debug)]
pub struct MissionRun {
    /// Its definition.
    pub def: &'static MissionDef,
    /// Its areas, placed.
    pub areas: BTreeMap<String, Area>,
    /// Its channels, placed (FATE-52).
    pub channels: BTreeMap<String, crate::channel::Channel>,
    /// Items delivered for the current `Haul` objective (FATE-52).
    pub hauled: u32,
    /// The current beat.
    pub beat: usize,
    /// The beat's start events have fired.
    pub beat_started: bool,
    /// The current objective in the beat.
    pub objective: usize,
    /// The objective's start has been handled.
    pub objective_started: bool,
    /// Scavenges finished when the objective started.
    pub scavenged_base: u32,
    /// Distance driven for a DriveDistance objective, m.
    pub driven_m: f32,
    /// The player's frame position last tick, for the distance.
    pub last_pos: Option<Vec3>,
    /// Ticks a Load item has rested in the bed.
    pub rest_ticks: u32,
    /// Profile flags set.
    pub unlocks: BTreeSet<String>,
    /// The last checkpoint: beat and area.
    pub checkpoint: Option<(usize, String)>,
    /// The HUD waypoint set by events.
    pub waypoint: Option<String>,
    /// The subtitle showing and the tick it goes.
    pub subtitle: Option<(String, u32)>,
    /// What the mission spawned, by tag.
    pub tags: BTreeMap<String, Tagged>,
    /// The cutscene playing.
    pub cutscene: Option<Playing>,
    /// The held action.
    pub action: ActionHold,
    /// Ticks the player's vehicle has been flipped.
    pub flipped_ticks: u32,
    /// Ticks the player has held throttle without moving.
    pub stuck_ticks: u32,
    /// Respawns so far.
    pub respawns: u32,
    /// Done.
    pub complete: bool,
    /// (tick, beat id) as each beat ended, for tests and the docs.
    pub log: Vec<(u32, String)>,
    /// A `Contribute` objective's store calls (FATE-52), saved with the
    /// mission.
    pub project: crate::project::ProjectCalls,
}

impl MissionRun {
    /// The current beat, if any.
    pub fn beat_def(&self) -> Option<&'static BeatDef> {
        self.def.beats.get(self.beat)
    }

    /// The current objective, if any.
    pub fn objective_def(&self) -> Option<&'static ObjectiveDef> {
        self.beat_def()?.objectives.get(self.objective)
    }

    /// Whether Possession works yet: from the first beat that asks for it.
    pub fn possession_allowed(&self) -> bool {
        self.unlocks.contains("possession")
            || self.def.beats[..=self.beat.min(self.def.beats.len() - 1)]
                .iter()
                .any(|b| {
                    b.objectives
                        .iter()
                        .any(|o| matches!(o.kind, ObjectiveKind::Possess(_)))
                })
    }
}

/// The runner's systems.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct MissionSet;

const MAX_UNREAD: usize = 1024;

/// Starts `def` with its areas placed off `anchors`. Call after the vehicle,
/// scavenging, crafting and possession are installed and the player's
/// vehicle is spawned.
pub fn install(app: &mut App, def: &'static MissionDef, anchors: &Anchors) {
    fate_core::vfx::install(app);
    app.world.insert_resource(MissionRun {
        def,
        areas: resolve_areas(def, anchors),
        channels: resolve_channels(def, anchors),
        hauled: 0,
        beat: 0,
        beat_started: false,
        objective: 0,
        objective_started: false,
        scavenged_base: 0,
        driven_m: 0.0,
        last_pos: None,
        rest_ticks: 0,
        unlocks: BTreeSet::new(),
        checkpoint: None,
        waypoint: None,
        subtitle: None,
        tags: BTreeMap::new(),
        cutscene: None,
        action: ActionHold::default(),
        flipped_ticks: 0,
        stuck_ticks: 0,
        respawns: 0,
        complete: false,
        log: Vec::new(),
        project: Default::default(),
    });
    app.world.init_resource::<MissionEvents>();
    app.world.init_resource::<FieldToolkit>();
    presentation::install::<AudioCue>(app, MAX_UNREAD);
    app.fixed.add_systems(
        (
            mission_input
                .in_set(MissionSet)
                .in_set(PreStep::Possess)
                .before(possess::PossessSet),
            hold_in_cutscene
                .in_set(PreStep::Override)
                .before(possess::hold_parked),
            mission_post.in_set(MissionSet).in_set(PostStep::Mission),
        )
            .in_set(FixedUpdate),
    );
}

/// Index in [`Vehicles`] of the player's truck: the possession home, else
/// the first vehicle. A crane (FATE-125) is a tool, not the truck: while the
/// alien drives one, this is the first vehicle that is not a crane (the
/// truck it parked).
pub fn player_vehicle(world: &World) -> Option<usize> {
    let vs = world.get_resource::<Vehicles>()?;
    let home = world.get_resource::<Possession>().map(|p| p.home);
    home.filter(|h| !crate::crane::is_crane(world, *h))
        .and_then(|h| vs.0.iter().position(|v| v.entity == h))
        .or_else(|| {
            vs.0.iter()
                .position(|v| !crate::crane::is_crane(world, v.entity))
        })
}

pub(crate) fn player_frame(world: &World) -> Option<fate_sim::BodyState> {
    let v = player_vehicle(world)?;
    let root = world.resource::<Vehicles>().0[v].assembly.root;
    Some(world.resource::<Physics>().world.body_state(root))
}

/// Whether the player is driving their own truck (not in a machine or a
/// crane).
fn in_home(world: &World) -> bool {
    world
        .get_resource::<Possession>()
        .is_none_or(|p| p.host == p.home && !crate::crane::is_crane(world, p.home))
}

/// The possessed forklift: its entity and fork body, while the alien is in
/// one.
fn forklift_host(world: &World) -> Option<(Entity, fate_sim::BodyHandle)> {
    let p = world.get_resource::<Possession>()?;
    if p.host == p.home {
        return None;
    }
    match world.get::<possess::Machine>(p.host)? {
        possess::Machine::Forklift { fork, .. } => Some((p.host, *fork)),
        _ => None,
    }
}

/// Where a crate of half-extents `half` sits on forklift `e`'s forks: the
/// pose of its centre on the fork plate.
fn on_forks_pose(world: &World, e: Entity, half: Vec3) -> Option<Isometry> {
    let possess::Machine::Forklift { fork, .. } = world.get::<possess::Machine>(e)? else {
        return None;
    };
    let f = world.resource::<Physics>().world.body_state(*fork);
    Some(Isometry {
        pos: f.pos + f.rot * Vec3::new(0.0, possess::forklift::FORK_HALF[1] + half.y + 0.005, 0.0),
        rot: f.rot,
    })
}

/// The tagged loose crate of a Load objective: its body and half-extents.
fn load_crate(world: &World, run: &MissionRun) -> Option<(fate_sim::BodyHandle, Vec3)> {
    let ObjectiveKind::Load(tag) = &run.objective_def()?.kind else {
        return None;
    };
    let t = run.tags.get(tag)?;
    let body = t.body?;
    if t.loaded || !world.resource::<Physics>().world.body_exists(body) {
        return None;
    }
    let half = world
        .get_resource::<crate::cargo::CargoContent>()
        .and_then(|cc| cc.lib.get(t.item.as_ref()?))
        .and_then(|d| match d.shape {
            fate_sim::cargo::CargoShape::Box((x, y, z)) => Some(Vec3::new(x, y, z)),
            _ => None,
        })?;
    Some((body, half))
}

/// Whether the crate rests on the forks of forklift `e` (in the plate's
/// footprint, just above it).
fn crate_on_forks(world: &World, e: Entity, body: fate_sim::BodyHandle, half: Vec3) -> bool {
    let Some(possess::Machine::Forklift { fork, .. }) = world.get::<possess::Machine>(e).cloned()
    else {
        return false;
    };
    let ph = &world.resource::<Physics>().world;
    let f = ph.body_state(fork);
    let c = ph.body_state(body).pos;
    let l = f.rot.inverse() * (c - f.pos);
    let fh = possess::forklift::FORK_HALF;
    l.x.abs() <= fh[0] + 0.1
        && l.z.abs() <= fh[2] + 0.15
        && l.y >= fh[1]
        && l.y <= fh[1] + 2.0 * half.y + 0.12
}

/// Carry assist: a crate resting on the possessed forklift's forks moves
/// with them (kinematic forks carry little by friction, so every turn or
/// stop slid it off). Gravity still acts, so it settles when lowered.
fn carry_on_forks(world: &mut World, run: &MissionRun) {
    let (Some((e, fork)), Some((body, half))) = (forklift_host(world), load_crate(world, run))
    else {
        return;
    };
    if !crate_on_forks(world, e, body, half) {
        return;
    }
    let mut p = world.resource_mut::<Physics>();
    let f = p.world.body_state(fork);
    let mut c = p.world.body_state(body);
    let carried = f.lin_vel + f.ang_vel.cross(c.pos - f.pos);
    c.lin_vel = Vec3::new(
        carried.x,
        c.lin_vel.y.min(carried.y.max(c.lin_vel.y)),
        carried.z,
    );
    c.ang_vel = f.ang_vel;
    c.sleeping = false;
    p.world.set_body_state(body, &c);
}

/// The action the current objective offers now, if any.
fn offered_action(world: &World, run: &MissionRun) -> Option<&'static str> {
    if run.cutscene.is_some() {
        return None;
    }
    // In the forklift: a crate that fell off goes back on the forks.
    if let (Some((e, _)), Some((body, half))) = (forklift_host(world), load_crate(world, run)) {
        let ph = &world.resource::<Physics>().world;
        let fork_at = on_forks_pose(world, e, half).map(|p| p.pos);
        let c = ph.body_state(body).pos;
        let near = fork_at.is_some_and(|f| (f - c).length() < 8.0);
        let in_bed = player_vehicle(world)
            .and_then(|v| bed(world, v))
            .is_some_and(|(pose, centre, h)| {
                let l = iso_mul(
                    &iso_inv(&pose),
                    &Isometry {
                        pos: c,
                        rot: Quat::IDENTITY,
                    },
                )
                .pos - centre;
                l.x.abs() <= h.x && l.z.abs() <= h.z && l.y.abs() <= h.y + 0.3
            });
        return (near && !in_bed && !crate_on_forks(world, e, body, half)).then_some("reload");
    }
    if !in_home(world) {
        return None;
    }
    let speed = player_frame(world).map_or(0.0, |s| s.lin_vel.length());
    if speed > 1.0 {
        return None;
    }
    match &run.objective_def()?.kind {
        ObjectiveKind::Craft(r) => {
            let r = craft::recipe(r)?;
            let queued = world
                .get_resource::<CraftQueue>()
                .is_some_and(|q| q.jobs.iter().any(|j| j.recipe == r.id));
            let inv = world.get_resource::<Inventory>()?;
            (!queued && craft::can_craft(inv, r, Station::Workbench).is_ok()).then_some("craft")
        }
        ObjectiveKind::EquipPart(arch, n) => {
            let inv = world.get_resource::<Inventory>()?;
            let have = inv.items.iter().filter(|i| &i.archetype == arch).count() as u32;
            (have >= (*n).min(4) && mounted(world, arch) < *n).then_some("fit")
        }
        _ => None,
    }
}

/// Before possession and the driver input: cutscene hold and skip, the
/// Possession gate, and mission actions on Interact.
pub fn mission_input(world: &mut World) {
    let Some(mut frame) = world
        .get_resource::<CurrentInputs>()
        .and_then(|i| i.0.first().copied())
    else {
        return;
    };
    let mut run = world.resource::<MissionRun>().clone();
    let rules = &run.def.rules;
    let interact = frame.buttons & BUTTON_INTERACT != 0;
    if let Some(c) = run.cutscene.as_mut() {
        if !interact {
            c.skip_armed = true;
            c.skip_ticks = 0;
        } else if c.skip_armed {
            c.skip_ticks += 1;
        }
        // The player's vehicle waits, brakes on, while the scene plays.
        frame = InputFrame {
            brake: 255,
            buttons: BUTTON_HANDBRAKE,
            ..Default::default()
        };
    } else {
        if !run.possession_allowed() {
            frame.buttons &= !BUTTON_POSSESS;
        }
        let offered = offered_action(world, &run);
        let a = &mut run.action;
        if !interact {
            a.needs_release = false;
        } else if offered.is_some() && offered.map(String::from) != a.verb {
            // An action offered while Interact is already held (from a
            // scavenge, say) waits for a fresh press.
            a.needs_release = true;
        }
        if offered.is_some() && offered.map(String::from) == a.verb && interact && !a.needs_release
        {
            a.ticks += 1;
        } else {
            a.ticks = 0;
        }
        a.verb = offered.map(String::from);
        if a.needs_release && interact {
            // The press that ran an action does not start a scavenge too.
            frame.buttons &= !BUTTON_INTERACT;
        }
        if a.verb.is_some() {
            // The mission owns Interact while it offers an action.
            frame.buttons &= !BUTTON_INTERACT;
            let need = (rules.action_hold_s * fate_core::TICK_HZ as f32).round() as u32;
            if a.ticks >= need.max(1) {
                a.fire = true;
                a.ticks = 0;
                a.needs_release = true;
            }
        }
    }
    if run.cutscene.is_none() {
        carry_on_forks(world, &run);
    }
    *world.resource_mut::<MissionRun>() = run;
    if let Some(mut i) = world.get_resource_mut::<CurrentInputs>()
        && let Some(f) = i.0.first_mut()
    {
        *f = frame;
    }
}

/// While a cutscene plays the player's vehicle is held like a parked one.
fn hold_in_cutscene(
    run: Res<MissionRun>,
    mut q: Query<&mut crate::vehicle::VehicleController, With<crate::vehicle::DriverInput>>,
) {
    if run.cutscene.is_none() {
        return;
    }
    for mut c in &mut q {
        *c = crate::vehicle::VehicleController {
            brake: 1.0,
            handbrake: true,
            ..Default::default()
        };
    }
}

fn emit(world: &mut World, e: MissionEvent) {
    let mut ev = world.resource_mut::<MissionEvents>();
    ev.events.push(e);
}

fn audio(world: &mut World, cue: &str, pos: Option<Vec3>) {
    let tick = world.resource::<Tick>().0;
    presentation::send(
        world,
        AudioCue {
            cue: cue.to_string(),
            pos,
            tick,
        },
    );
    // FATE-39's mixer has a generic stinger on the music bus: the music cues
    // (`<mission>.music.*`) play it until audio maps the named cues.
    if cue.contains(".music.") {
        fate_core::audio::send(
            world,
            fate_core::audio::AudioEvent {
                kind: fate_core::audio::AudioEventKind::Stinger,
                pos: pos.unwrap_or(Vec3::ZERO),
                intensity: 1.0,
                tick,
            },
        );
    }
}

fn vfx(world: &mut World, kind: VfxKind, pos: Vec3, intensity: f32, attach: Option<Entity>) {
    let tick = world.resource::<Tick>().0;
    presentation::send(
        world,
        VfxEvent {
            kind,
            pos,
            normal: Vec3::Y,
            intensity,
            attach,
            tick,
        },
    );
}

/// How many of `arch` are mounted on the player's vehicle.
fn mounted(world: &World, arch: &str) -> u32 {
    let Some(v) = player_vehicle(world) else {
        return 0;
    };
    let e = &world.resource::<Vehicles>().0[v];
    e.assembly
        .parts
        .iter()
        .filter(|p| p.attached && p.part_id == arch)
        .count() as u32
}

/// The player's frame part entity (what effects on the host follow).
fn host_part(world: &World) -> Option<Entity> {
    let v = player_vehicle(world)?;
    world.resource::<Vehicles>().0[v].parts.first().copied()
}

/// The world pose of a vehicle's cargo part, and the cargo volume in that
/// part's frame (centre, half-extents).
fn bed(world: &World, v: usize) -> Option<(Isometry, Vec3, Vec3)> {
    let e = world.resource::<Vehicles>().0.get(v)?;
    let cargo = e.cargo.as_ref()?;
    let part = &e.assembly.parts[cargo.part];
    if !part.attached {
        return None;
    }
    let s = world.resource::<Physics>().world.body_state(part.body);
    let (c, h) = cargo.area.volume;
    let inv = iso_inv(&part.pose_vs);
    let centre = inv.pos + inv.rot * Vec3::from(c);
    Some((
        Isometry {
            pos: s.pos,
            rot: s.rot,
        },
        centre,
        Vec3::from(h),
    ))
}

/// The cargo bed's centre in local coordinates (for scripts and the HUD).
pub fn bed_centre(world: &World) -> Option<Vec3> {
    let v = player_vehicle(world)?;
    let (pose, c, _) = bed(world, v)?;
    Some(pose.pos + pose.rot * c)
}

fn cargo_carried(world: &World, v: usize, item: &str) -> bool {
    world.resource::<Vehicles>().0.get(v).is_some_and(|e| {
        e.cargo
            .as_ref()
            .is_some_and(|c| c.manifest.entries.iter().any(|x| x.item_id == item))
    })
}

/// A crane lifted a mission item back out of the bed (FATE-125): the tag
/// follows the loose body again, so a Load or Deliver loads it once it rests
/// in the bed.
fn retag_lifted_cargo(world: &World, run: &mut MissionRun) {
    let Some(ev) = world.get_resource::<crate::crane::MagnetEvents>() else {
        return;
    };
    for e in &ev.events {
        let crate::crane::MagnetEvent::Attached {
            item,
            body,
            from_cargo: Some(id),
            ..
        } = e
        else {
            continue;
        };
        if let Some(t) = run
            .tags
            .values_mut()
            .find(|t| t.loaded && t.item.as_deref() == Some(id.as_str()))
        {
            t.entity = *item;
            t.body = Some(*body);
            t.loaded = false;
        }
    }
}

/// After scavenging and crafting: cutscene keys, objectives, beats.
pub fn mission_post(world: &mut World) {
    {
        let mut ev = world.resource_mut::<MissionEvents>();
        if !ev.keep {
            ev.events.clear();
        }
    }
    let tick = world.resource::<Tick>().0;
    let mut run = world.resource::<MissionRun>().clone();
    if let Some((_, until)) = &run.subtitle
        && tick >= *until
    {
        run.subtitle = None;
    }
    retag_lifted_cargo(world, &mut run);
    step_cutscene(world, &mut run, tick);
    if run.action.fire {
        run.action.fire = false;
        run_action(world, &mut run);
    }
    check_wreck(world, &mut run);
    // Beats and objectives; several may complete on one tick.
    for _ in 0..8 {
        if run.complete || run.cutscene.is_some() {
            break;
        }
        if !run.beat_started {
            let Some(beat) = run.beat_def() else {
                run.complete = true;
                emit(world, MissionEvent::Completed);
                break;
            };
            if let Trigger::EnterArea(a) = &beat.trigger {
                let origin = *world.resource::<WorldOrigin>();
                let inside = player_frame(world).is_some_and(|s| {
                    run.areas[a].contains(&origin, s.pos, run.def.rules.area_height_m)
                });
                if !inside {
                    break;
                }
            }
            run.beat_started = true;
            run.objective = 0;
            run.objective_started = false;
            emit(
                world,
                MissionEvent::BeatStarted {
                    beat: run.beat,
                    title: beat.title.clone(),
                },
            );
            for e in &beat.events {
                fire(world, &mut run, e, false);
            }
            continue;
        }
        let beat = run.beat_def().expect("started beat");
        if let Some(o) = beat.objectives.get(run.objective) {
            if !run.objective_started {
                run.objective_started = true;
                run.scavenged_base = world
                    .get_resource::<ScavengeStats>()
                    .map_or(0, |s| s.scavenged);
                run.driven_m = 0.0;
                run.hauled = 0;
                run.last_pos = player_frame(world).map(|s| s.pos);
                run.rest_ticks = 0;
                emit(
                    world,
                    MissionEvent::ObjectiveStarted {
                        text: o.text.clone(),
                    },
                );
            }
            if !objective_met(world, &mut run, o) {
                break;
            }
            emit(
                world,
                MissionEvent::ObjectiveDone {
                    text: o.text.clone(),
                },
            );
            run.objective += 1;
            run.objective_started = false;
            continue;
        }
        for e in &beat.done {
            fire(world, &mut run, e, false);
        }
        run.log.push((tick, beat.id.clone()));
        run.beat += 1;
        run.beat_started = false;
    }
    *world.resource_mut::<MissionRun>() = run;
}

fn step_cutscene(world: &mut World, run: &mut MissionRun, tick: u32) {
    let Some(mut c) = run.cutscene.take() else {
        return;
    };
    let t = c.time(tick + 1, 0.0);
    let origin = *world.resource::<WorldOrigin>();
    while let Some(k) = c.timeline.events.get(c.next_event) {
        if k.t > t {
            break;
        }
        c.next_event += 1;
        cue(world, run, &c, &k.cue, &origin);
    }
    let need = (run.def.rules.skip_hold_s * fate_core::TICK_HZ as f32).round() as u32;
    let skipped = c.skip_ticks >= need.max(1);
    if skipped || c.finished(t) {
        // Looping effects on the host end with the scene.
        if let Some(h) = host_part(world) {
            vfx(world, VfxKind::Stop, Vec3::ZERO, 0.0, Some(h));
        }
        emit(
            world,
            MissionEvent::CutsceneEnded {
                id: c.timeline.id.clone(),
                skipped,
            },
        );
        // Interact held to skip must not start a scavenge or an action.
        run.action.needs_release = true;
        return;
    }
    run.cutscene = Some(c);
}

fn attach_entity(world: &World, run: &MissionRun, a: &Attach) -> Option<Entity> {
    match a {
        Attach::World => None,
        Attach::Host => host_part(world),
        Attach::Tag(t) => run.tags.get(t).map(|x| x.entity),
    }
}

fn cue(world: &mut World, run: &MissionRun, c: &Playing, cue: &Cue, origin: &WorldOrigin) {
    match cue {
        Cue::Vfx(v) => {
            let Some(kind) = cutscene::vfx_kind(&v.kind) else {
                return;
            };
            let attach = attach_entity(world, run, &v.attach);
            let pos = match (&v.attach, attach) {
                (Attach::World, _) | (_, None) => c.frame.to_local(origin, v.at),
                (_, Some(e)) => world
                    .get::<fate_core::Transform>(e)
                    .map_or(c.frame.to_local(origin, v.at), |t| t.pos + v.at),
            };
            vfx(world, kind, pos, v.intensity, attach);
        }
        Cue::StopVfx(a) => {
            if let Some(e) = attach_entity(world, run, a) {
                vfx(world, VfxKind::Stop, Vec3::ZERO, 0.0, Some(e));
            }
        }
        Cue::Audio(id) => {
            let at = c.frame.to_local(origin, Vec3::ZERO);
            audio(world, id, Some(at));
        }
        Cue::Headlights(_) => {}
    }
}

/// Fires one event. `resuming` replays only the state an event leaves
/// (spawns, unlocks, the toolkit), not its presentation.
fn fire(world: &mut World, run: &mut MissionRun, e: &EventDef, resuming: bool) {
    let tick = world.resource::<Tick>().0;
    match e {
        EventDef::Cutscene(id) if !resuming => {
            let Some(t) = cutscene::get(id) else { return };
            let frame = run.areas[&t.anchor].frame;
            run.cutscene = Some(Playing {
                timeline: t,
                start_tick: tick + 1,
                frame,
                next_event: 0,
                skip_ticks: 0,
                skip_armed: false,
                headlights: false,
            });
            emit(world, MissionEvent::CutsceneStarted { id: id.clone() });
        }
        // Cargo pickups a finished beat laid were used up; a resume does
        // not lay them again (FATE-52: the pipe depot).
        EventDef::Spawn(SpawnDef {
            what: SpawnKind::Pickups(..),
            ..
        }) if resuming => {}
        EventDef::Spawn(s) => spawn(world, run, s),
        EventDef::GrantUtility(u) => {
            world
                .get_resource_or_insert_with(crate::settlement::Settlements::default)
                .grant_camp(*u);
        }
        EventDef::Subtitle(s) if !resuming => {
            let until = tick + (s.secs * fate_core::TICK_HZ as f32).round() as u32;
            run.subtitle = Some((s.text.clone(), until));
            emit(
                world,
                MissionEvent::Subtitle {
                    text: s.text.clone(),
                },
            );
        }
        EventDef::Waypoint(w) => run.waypoint = w.clone(),
        EventDef::Unlock(flag) => {
            if run.unlocks.insert(flag.clone()) && !resuming {
                emit(world, MissionEvent::Unlocked { flag: flag.clone() });
                if flag == "m1_complete" {
                    grant_story_vehicle(world);
                }
            }
        }
        EventDef::Checkpoint(area) => {
            run.checkpoint = Some((run.beat, area.clone()));
            // Damage's own wreck respawn (a fallback; the mission respawns
            // first) goes to the checkpoint too.
            let origin = *world.resource::<WorldOrigin>();
            let at = start_pose(&run.areas[area], &origin);
            if let Some(mut w) = world.get_resource_mut::<crate::damage::WreckRespawn>() {
                w.camp = at;
            }
            if !resuming {
                emit(world, MissionEvent::Checkpoint { beat: run.beat });
            }
        }
        EventDef::FieldToolkit(on) => {
            world.insert_resource(FieldToolkit(*on));
        }
        EventDef::Audio(id) if !resuming => audio(world, id, None),
        _ => {}
    }
}

/// The voxel surface's height under a local point, from the terrain's
/// signed distance (the generator's column height can sit a few centimetres
/// off the meshed ground); `at.y` without terrain. It reads the
/// authoritative field (`WorldData::sample_exact`), so a spawn far from
/// every player lands at the same height whatever chunks are loaded.
pub fn ground_y(world: &World, at: Vec3) -> f32 {
    let (Some(t), Some(origin)) = (
        world.get_resource::<crate::terrain::Terrain>(),
        world.get_resource::<WorldOrigin>(),
    ) else {
        return at.y;
    };
    let mut y = at.y + 1.0;
    for _ in 0..6 {
        let (d, _) = t
            .world
            .sample_exact(origin.to_world(Vec3::new(at.x, y, at.z)));
        if d.abs() < 0.005 {
            break;
        }
        y -= d;
    }
    if (y - at.y).abs() > 3.0 { at.y } else { y }
}

fn spawn(world: &mut World, run: &mut MissionRun, s: &SpawnDef) {
    let origin = *world.resource::<WorldOrigin>();
    let area = run.areas[&s.at];
    let mut at = area.local(&origin);
    at.y = ground_y(world, at);
    let yaw = area.yaw();
    let rot = Quat::from_rotation_y(yaw);
    let seed = s.at.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let tagged = match &s.what {
        SpawnKind::Prefab(id) => {
            let Some(def) = fate_world::prefab::get(id) else {
                return;
            };
            let e = crate::scavenge::spawn_prefab_in(world, def, at, rot, seed);
            Tagged {
                entity: e,
                body: None,
                item: None,
                loaded: false,
            }
        }
        SpawnKind::Excavator => {
            let e = crate::excavator::spawn_in(world, at, yaw);
            Tagged {
                entity: e,
                body: None,
                item: None,
                loaded: false,
            }
        }
        SpawnKind::PumpStation => {
            let e = crate::pump::spawn_in(world, Isometry { pos: at, rot });
            Tagged {
                entity: e,
                body: None,
                item: None,
                loaded: false,
            }
        }
        SpawnKind::Pickups(item, count) => {
            let es =
                crate::haul::spawn_row(world, item, &Isometry { pos: at, rot }, 0, *count, true);
            let Some(&e) = es.first() else { return };
            Tagged {
                entity: e,
                body: None,
                item: Some(item.clone()),
                loaded: false,
            }
        }
        SpawnKind::Workbench => {
            let Some(def) = fate_world::prefab::get("workbench") else {
                return;
            };
            let e = crate::scavenge::spawn_prefab_in(world, def, at, rot, seed);
            world.entity_mut(e).insert(Workbench { pos: at });
            Tagged {
                entity: e,
                body: None,
                item: None,
                loaded: false,
            }
        }
        SpawnKind::Forklift => {
            let e = possess::spawn_forklift_in(world, at, yaw);
            Tagged {
                entity: e,
                body: None,
                item: None,
                loaded: false,
            }
        }
        SpawnKind::Vehicle(id) => {
            let Ok(def) = crate::content::vehicle(id) else {
                return;
            };
            let pose = Isometry {
                pos: at + Vec3::new(0.0, 0.3, 0.0),
                rot,
            };
            let Ok(e) =
                crate::vehicle::spawn_vehicle_in(world, &def, crate::garage::library(), pose)
            else {
                return;
            };
            world.entity_mut(e).insert(possess::Parked);
            possess::make_possessable_vehicle_in(world, e);
            // A crane is a tool: climbed into without the ability's effects.
            if crate::crane::is_crane(world, e)
                && let Some(mut p) = world.get_mut::<possess::Possessable>(e)
            {
                p.def = "possess.crane".into();
            }
            // Terrain colliders follow its frame, wheels and hook.
            let bodies: Vec<(fate_sim::BodyHandle, bool)> = world
                .resource::<Vehicles>()
                .0
                .iter()
                .find(|v| v.entity == e)
                .map(|v| {
                    let a = &v.assembly;
                    let mut b = vec![(a.root, false)];
                    b.extend(a.wheels.iter().map(|w| (w.body, true)));
                    b.extend(
                        a.parts
                            .iter()
                            .filter(|p| p.part_id == crate::crane::HOOK)
                            .map(|p| (p.body, false)),
                    );
                    b
                })
                .unwrap_or_default();
            if let Some(mut t) = world.get_resource_mut::<crate::terrain::Terrain>() {
                t.focus.extend(bodies);
            }
            Tagged {
                entity: e,
                body: None,
                item: None,
                loaded: false,
            }
        }
        SpawnKind::Crate(c) => {
            let half = world
                .get_resource::<crate::cargo::CargoContent>()
                .and_then(|cc| cc.lib.get(&c.item))
                .and_then(|d| match d.shape {
                    fate_sim::cargo::CargoShape::Box((x, y, z)) => {
                        Some((Vec3::new(x, y, z), d.mass_kg))
                    }
                    _ => None,
                });
            let Some((half, mass)) = half else { return };
            let pos = match c.on_forks.as_ref().and_then(|t| run.tags.get(t)) {
                Some(f) => {
                    let fork_top =
                        possess::forklift::FORK_RANGE.0 + possess::forklift::FORK_HALF[1];
                    let e = f.entity;
                    let base = world
                        .get::<possess::Machine>(e)
                        .and_then(|m| match m {
                            possess::Machine::Forklift { base, .. } => Some(*base),
                            _ => None,
                        })
                        .map(|b| world.resource::<Physics>().world.body_state(b));
                    match base {
                        Some(b) => {
                            let ground =
                                b.pos - Vec3::new(0.0, possess::forklift::BASE_HALF[1], 0.0);
                            ground
                                + b.rot
                                    * Vec3::new(
                                        0.0,
                                        fork_top + half.y + 0.005,
                                        -possess::forklift::FORK_AHEAD,
                                    )
                        }
                        None => at + Vec3::new(0.0, half.y, 0.0),
                    }
                }
                None => at + Vec3::new(0.0, half.y, 0.0),
            };
            let (body, e) = possess::spawn_crate_in(world, pos, half, mass);
            // Terrain colliders follow it (it may be far from the player).
            if let Some(mut t) = world.get_resource_mut::<crate::terrain::Terrain>() {
                t.focus.push((body, false));
            }
            {
                let mut p = world.resource_mut::<Physics>();
                let mut st = p.world.body_state(body);
                st.rot = rot;
                p.world.set_body_state(body, &st);
            }
            Tagged {
                entity: e,
                body: Some(body),
                item: Some(c.item.clone()),
                loaded: false,
            }
        }
    };
    if let Some(t) = &s.tag {
        run.tags.insert(t.clone(), tagged);
    }
}

/// Whether an objective is met this tick (and its running counters).
fn objective_met(world: &mut World, run: &mut MissionRun, o: &ObjectiveDef) -> bool {
    let origin = *world.resource::<WorldOrigin>();
    let h = run.def.rules.area_height_m;
    let frame = player_frame(world);
    match &o.kind {
        ObjectiveKind::ReachArea(a) => {
            in_home(world) && frame.is_some_and(|s| run.areas[a].contains(&origin, s.pos, h))
        }
        ObjectiveKind::DriveDistance(m) => {
            if let (Some(s), Some(last)) = (frame, run.last_pos) {
                let d = Vec3::new(s.pos.x - last.x, 0.0, s.pos.z - last.z).length();
                // An origin shift or a respawn jumps; real driving does not.
                if d < 2.0 {
                    run.driven_m += d;
                }
            }
            run.last_pos = frame.map(|s| s.pos);
            run.driven_m >= *m
        }
        ObjectiveKind::Scavenge(n) => {
            let done = world
                .get_resource::<ScavengeStats>()
                .map_or(0, |s| s.scavenged)
                .saturating_sub(run.scavenged_base);
            done >= *n
        }
        ObjectiveKind::Craft(r) => {
            let Some(r) = craft::recipe(r) else {
                return true;
            };
            let have = world.get_resource::<Inventory>().map_or(0, |i| {
                i.items.iter().filter(|x| x.archetype == r.output).count()
            }) as u32;
            have >= r.count || mounted(world, &r.output) >= 4
        }
        ObjectiveKind::EquipPart(arch, n) => mounted(world, arch) >= *n,
        // A machine by its possessable id, or a spawned vehicle by its tag
        // (the crane, which becomes the home while driven).
        ObjectiveKind::Possess(id) => world.get_resource::<Possession>().is_some_and(|p| {
            (p.host != p.home
                && world
                    .get::<Possessable>(p.host)
                    .is_some_and(|x| &x.def == id))
                || run.tags.get(id).is_some_and(|t| t.entity == p.host)
        }),
        ObjectiveKind::Load(tag) => load_met(world, run, tag),
        ObjectiveKind::DigChannel(id) => world
            .get_resource::<crate::terrain::Terrain>()
            .is_some_and(|t| run.channels[id].done(&t.world)),
        ObjectiveKind::Hold(id) => hold_step(world, run, id),
        ObjectiveKind::Contribute(project, reward) => {
            let mut calls = std::mem::take(&mut run.project);
            let met = crate::project::step(world, &mut calls, project, reward);
            run.project = calls;
            met
        }
        ObjectiveKind::Haul(item, n, to, depot) => {
            let at = |a: &str| {
                let area = &run.areas[a];
                Isometry {
                    pos: area.local(&origin),
                    rot: Quat::from_rotation_y(area.yaw()),
                }
            };
            crate::haul::respawn_broken(world, item, &at(depot));
            if let Some(v) = player_vehicle(world) {
                crate::haul::load_collected(world, v, item);
                let stopped = frame.is_some_and(|s| {
                    run.areas[to].contains(&origin, s.pos, h)
                        && s.lin_vel.length() <= run.def.rules.deliver_max_mps
                });
                if stopped && in_home(world) {
                    let drop = at(to);
                    for _ in 0..crate::haul::unload(world, v, item) {
                        crate::haul::place_delivered(world, item, &drop, run.hauled);
                        run.hauled += 1;
                    }
                }
            }
            run.hauled >= *n
        }
        ObjectiveKind::Deliver(tag, area) => {
            let Some(item) = run.tags.get(tag).and_then(|t| t.item.clone()) else {
                return true;
            };
            let Some(v) = player_vehicle(world) else {
                return false;
            };
            // Cargo that fell out and was picked up goes back in the bed,
            // and a crate the crane lifted out loads again once it rests
            // there.
            reload_collected(world, v, &item);
            if !cargo_carried(world, v, &item) {
                load_met(world, run, tag);
            }
            let carried = cargo_carried(world, v, &item);
            carried
                && in_home(world)
                && frame.is_some_and(|s| {
                    run.areas[area].contains(&origin, s.pos, h)
                        && s.lin_vel.length() <= run.def.rules.deliver_max_mps
                })
        }
    }
}

/// A Load objective: the loose crate rests inside the bed volume, then
/// becomes cargo in the bed (FATE-32 welds and carries it from there).
fn load_met(world: &mut World, run: &mut MissionRun, tag: &str) -> bool {
    let Some(t) = run.tags.get(tag).cloned() else {
        return true;
    };
    let Some(v) = player_vehicle(world) else {
        return false;
    };
    if t.loaded || t.item.as_ref().is_some_and(|i| cargo_carried(world, v, i)) {
        return true;
    }
    let (Some(body), Some(item)) = (t.body, t.item.clone()) else {
        return false;
    };
    let Some((pose, c, half)) = bed(world, v) else {
        return false;
    };
    let p = world.resource::<Physics>();
    if !p.world.body_exists(body) {
        return false;
    }
    let s = p.world.body_state(body);
    let local = iso_mul(
        &iso_inv(&pose),
        &Isometry {
            pos: s.pos,
            rot: s.rot,
        },
    );
    let d = local.pos - c;
    let inside = d.x.abs() <= half.x && d.z.abs() <= half.z && d.y.abs() <= half.y + 0.3;
    let bed_vel = {
        let e = &world.resource::<Vehicles>().0[v];
        let part = e.cargo.as_ref().map(|c| e.assembly.parts[c.part].body);
        part.map_or(Vec3::ZERO, |b| p.world.body_state(b).lin_vel)
    };
    let resting = (s.lin_vel - bed_vel).length() <= run.def.rules.load_rest_mps;
    if inside && resting {
        run.rest_ticks += 1;
    } else {
        run.rest_ticks = 0;
    }
    let need = (run.def.rules.load_settle_s * fate_core::TICK_HZ as f32).round() as u32;
    if run.rest_ticks < need.max(1) {
        return false;
    }
    // Swap the loose body for a cargo item at the same pose in the bed.
    {
        let mut p = world.resource_mut::<Physics>();
        p.world.remove_body(body);
    }
    if let Some(mut t) = world.get_resource_mut::<crate::terrain::Terrain>() {
        t.focus.retain(|(b, _)| *b != body);
    }
    if world.get_entity(t.entity).is_ok() {
        world.despawn(t.entity);
    }
    world.resource_mut::<CargoQueue>().0.push(LoadCargo {
        vehicle: v,
        item_id: item,
        at: Some(local),
        strapped: false,
    });
    if let Some(x) = run.tags.get_mut(tag) {
        x.loaded = true;
        x.body = None;
    }
    true
}

/// Puts a picked-up cargo item of `item` back into vehicle `v`'s bed.
fn reload_collected(world: &mut World, v: usize, item: &str) {
    let taken = {
        let mut inv = world.resource_mut::<Inventory>();
        let i = inv
            .items
            .iter()
            .position(|x| x.archetype == item && x.flags & item_flags::CARGO != 0);
        i.map(|i| inv.items.remove(i))
    };
    if taken.is_some() {
        world.resource_mut::<CargoQueue>().0.push(LoadCargo {
            vehicle: v,
            item_id: item.to_string(),
            at: None,
            strapped: false,
        });
    }
}

fn run_action(world: &mut World, run: &mut MissionRun) {
    let Some(verb) = run.action.verb.clone() else {
        return;
    };
    let Some(o) = run.objective_def() else { return };
    let error = match (&o.kind, verb.as_str()) {
        (ObjectiveKind::Load(_), "reload") => {
            let (Some((e, _)), Some((body, half))) = (forklift_host(world), load_crate(world, run))
            else {
                return;
            };
            if let Some(at) = on_forks_pose(world, e, half) {
                let mut p = world.resource_mut::<Physics>();
                let mut c = p.world.body_state(body);
                c.pos = at.pos;
                c.rot = at.rot;
                c.lin_vel = Vec3::ZERO;
                c.ang_vel = Vec3::ZERO;
                c.sleeping = false;
                p.world.set_body_state(body, &c);
            }
            None
        }
        (ObjectiveKind::Craft(r), "craft") => {
            let Some(r) = craft::recipe(r) else { return };
            craft::start_craft_in(world, r, Station::Workbench)
                .err()
                .map(|e| e.to_string())
        }
        (ObjectiveKind::EquipPart(arch, _), "fit") => {
            let Some(v) = player_vehicle(world) else {
                return;
            };
            let ids: Vec<u64> = world
                .resource::<Inventory>()
                .items
                .iter()
                .filter(|i| &i.archetype == arch)
                .map(|i| i.instance_id)
                .take(4)
                .collect();
            let swaps: Vec<(&str, u64)> = WHEELS.iter().copied().zip(ids).collect();
            garage::fit(world, v, &swaps).err().map(|e| e.to_string())
        }
        _ => return,
    };
    emit(world, MissionEvent::Action { verb, error });
}

/// A flipped or broken vehicle respawns at the last checkpoint.
fn check_wreck(world: &mut World, run: &mut MissionRun) {
    if run.cutscene.is_some() || !in_home(world) {
        run.flipped_ticks = 0;
        run.stuck_ticks = 0;
        return;
    }
    let Some(v) = player_vehicle(world) else {
        return;
    };
    let Some(s) = player_frame(world) else { return };
    let rules = &run.def.rules;
    if (s.rot * Vec3::Y).y < rules.flip_up_y {
        // The player is getting it back up ([`crate::self_right`]).
        if world.resource::<Vehicles>().0[v].self_right.held == 0 {
            run.flipped_ticks += 1;
        }
    } else {
        run.flipped_ticks = 0;
    }
    let wheel_off = {
        let e = &world.resource::<Vehicles>().0[v];
        e.assembly
            .wheels
            .iter()
            .any(|w| !e.assembly.parts[w.part].attached)
    };
    // A vehicle damage wrecked (FATE-31) respawns here too, after damage's
    // own delay, so the mission keeps its checkpoint and fitted parts.
    let tick = world.resource::<Tick>().0;
    let entity = world.resource::<Vehicles>().0[v].entity;
    // Where wrecks are permanent, damage's own respawn hands over the scrap
    // loaner ([`crate::damage::WreckRespawn`], whose camp follows the
    // checkpoints) and the wreck stays.
    let permanent = run.def.wreck_mode == crate::damage::WreckMode::Permanent;
    let mode = world
        .get_resource::<crate::damage::DamageRules>()
        .map(|r| r.loaner_mode)
        .unwrap_or_default();
    let spark = world
        .get_resource::<crate::spark::SparkState>()
        .map_or((false, None), |s| {
            (s.flying_from(entity), s.ended_from(entity))
        });
    let damage_wreck = !permanent
        && world
            .get::<crate::damage::Wrecked>(entity)
            .is_some_and(|w| match mode {
                // The owner's rule (FATE-46): once the spark has ended.
                crate::damage::LoanerMode::AfterSpark => {
                    !w.respawned && !spark.0 && spark.1.is_some()
                }
                crate::damage::LoanerMode::Fixed => {
                    let after = world
                        .get_resource::<crate::damage::DamageRules>()
                        .map_or(0.0, |r| r.loaner_after_s);
                    !w.respawned
                        && tick >= w.tick + (after * fate_core::TICK_HZ as f32).round() as u32
                }
            });
    // Throttle held without moving (wedged on a bank, beached): stuck.
    let throttle = world
        .get_resource::<CurrentInputs>()
        .and_then(|i| i.0.first().copied())
        .map_or(0.0, |f| f.throttle_f32().abs());
    if throttle > 0.3 && s.lin_vel.length() < rules.stuck_mps {
        run.stuck_ticks += 1;
    } else {
        run.stuck_ticks = 0;
    }
    let stuck =
        run.stuck_ticks >= (rules.stuck_respawn_s * fate_core::TICK_HZ as f32).round() as u32;
    let flip = (rules.flip_respawn_s * fate_core::TICK_HZ as f32).round() as u32;
    if run.flipped_ticks < flip && !wheel_off && !damage_wreck && !stuck {
        return;
    }
    // A Fixed-mode rebuild ends a spark still flying (FATE-46).
    if damage_wreck && spark.0 {
        let slot = possess::first_slot(world);
        crate::spark::end(world, slot, crate::spark::SparkEnd::Replaced);
    }
    run.flipped_ticks = 0;
    run.stuck_ticks = 0;
    let area = run
        .checkpoint
        .as_ref()
        .map_or(run.def.start.area.clone(), |(_, a)| a.clone());
    respawn_at(world, run, v, &area);
    run.respawns += 1;
    emit(world, MissionEvent::Respawned);
}

/// Rebuilds vehicle `v` from its loadout at `area`, facing its way, at full
/// health.
fn respawn_at(world: &mut World, run: &MissionRun, v: usize, area: &str) {
    let origin = *world.resource::<WorldOrigin>();
    let a = run.areas[area];
    let Some(def) = world
        .resource::<Vehicles>()
        .0
        .get(v)
        .and_then(|e| garage::loadout_of(world, e.entity))
    else {
        return;
    };
    let at = start_pose(&a, &origin);
    let _ = garage::rebuild(world, v, &def, Some(at));
}

/// Where a vehicle goes in an area: its centre, a little above the ground,
/// facing its way.
pub fn start_pose(a: &Area, origin: &WorldOrigin) -> Isometry {
    Isometry {
        pos: a.local(origin) + Vec3::new(0.0, 0.3, 0.0),
        rot: Quat::from_rotation_y(a.yaw()),
    }
}

/// The starting vehicle of `def`: its tyres swapped and worn.
pub fn start_vehicle(def: &MissionDef) -> Result<VehicleDef, String> {
    let mut v = crate::content::vehicle(&def.start.vehicle).map_err(|e| e.to_string())?;
    for m in v
        .mounts
        .iter_mut()
        .filter(|m| WHEELS.contains(&m.anchor.as_str()))
    {
        m.part = def.start.tires.clone();
    }
    Ok(v)
}

/// Wears the starting tyres of vehicle `v` to the mission's tyre health.
pub fn wear_start_tires(world: &mut World, def: &MissionDef, v: usize) {
    let parts: Vec<Entity> = {
        let e = &world.resource::<Vehicles>().0[v];
        e.assembly
            .parts
            .iter()
            .zip(&e.parts)
            .filter(|(p, _)| p.part_id == def.start.tires)
            .map(|(_, e)| *e)
            .collect()
    };
    for p in parts {
        if let Some(mut h) = world.get_mut::<PartHealth>(p) {
            h.current = h.max * def.start.tire_health;
        }
    }
}

/// Materials the current objective still needs: what a Craft objective's
/// recipe lacks, or (for a Scavenge objective) what the next Craft in the
/// beat list needs. Empty when nothing is needed.
pub fn wanted_materials(world: &World, run: &MissionRun) -> Vec<String> {
    let recipe = run.def.beats[run.beat.min(run.def.beats.len() - 1)..]
        .iter()
        .flat_map(|b| &b.objectives)
        .find_map(|o| match &o.kind {
            ObjectiveKind::Craft(r) => craft::recipe(r),
            _ => None,
        });
    let (Some(r), Some(inv)) = (recipe, world.get_resource::<Inventory>()) else {
        return Vec::new();
    };
    craft::missing(inv, &r.inputs)
        .into_iter()
        .map(|(id, _, _)| id)
        .collect()
}

/// The salvage node with charges left nearest to `at` whose loot table can
/// drop one of `wanted` (any node when `wanted` is empty).
pub fn useful_node(world: &World, at: Vec3, wanted: &[String]) -> Option<SalvageNode> {
    // Most wanted materials first, then nearest.
    let mut best: Option<(usize, f32, &SalvageNode)> = None;
    for n in world.iter_entities().filter_map(|e| e.get::<SalvageNode>()) {
        if n.left() == 0 {
            continue;
        }
        let drops = {
            let m = crate::loot::materials(&n.table);
            if wanted.is_empty() {
                usize::from(!m.is_empty())
            } else {
                m.iter().filter(|x| wanted.contains(x)).count()
            }
        };
        if drops == 0 {
            continue;
        }
        let d = Vec3::new(n.pos.x - at.x, 0.0, n.pos.z - at.z).length() - n.reach;
        if best.is_none_or(|(c, b, _)| drops > c || (drops == c && d < b)) {
            best = Some((drops, d, n));
        }
    }
    best.map(|(_, _, n)| n.clone())
}

// ------------------------------------------------------------------- HUD --
/// An obstacle to drive round: centre (local) and radius.
#[derive(Clone, Copy, Debug)]
pub struct Obstacle {
    /// Centre, local coordinates.
    pub at: Vec3,
    /// Radius, m.
    pub r: f32,
}

/// Picks a point that skirts the first obstacle between `pos` and `target`.
pub fn around(pos: Vec3, target: Vec3, obstacles: &[Obstacle]) -> Vec3 {
    let to = Vec3::new(target.x - pos.x, 0.0, target.z - pos.z);
    let len = to.length();
    if len < 1e-3 {
        return target;
    }
    let dir = to / len;
    let side = Vec3::new(-dir.z, 0.0, dir.x);
    let mut best: Option<(f32, Vec3)> = None;
    for o in obstacles {
        let rel = Vec3::new(o.at.x - pos.x, 0.0, o.at.z - pos.z);
        let along = rel.dot(dir);
        let r = o.r + 3.0;
        if along < -1.0 || along > len.min(45.0) || rel.length() < 1e-3 {
            continue;
        }
        let off = rel.dot(side);
        if off.abs() >= r {
            continue;
        }
        // Inside the target's own circle: it is where we are going.
        if (Vec3::new(target.x - o.at.x, 0.0, target.z - o.at.z)).length() < o.r + 1.0 {
            continue;
        }
        if best.is_none_or(|(a, _)| along < a) {
            let s = if off > 0.0 { -1.0 } else { 1.0 };
            best = Some((along, o.at + side * s * (r + 1.5)));
        }
    }
    best.map_or(target, |(_, p)| Vec3::new(p.x, pos.y, p.z))
}

/// The prefabs to drive round: every fixed body of more than one shape
/// (a building, a wreck), as a circle.
pub fn obstacles(world: &World) -> Vec<Obstacle> {
    let Some(mut q) = world.try_query::<(&crate::physics::BodyShapes, &fate_core::Transform)>()
    else {
        return Vec::new();
    };
    q.iter(world)
        .filter(|(b, _)| b.kind == fate_sim::BodyKind::Fixed && b.shapes.len() > 1)
        .map(|(b, t)| {
            let r = b
                .shapes
                .iter()
                .map(|(s, iso)| match s {
                    fate_sim::Shape::Cuboid(h) => {
                        // Thin slabs (the forecourt) are driven over.
                        if h.y < 0.2 {
                            0.0
                        } else {
                            Vec3::new(iso.pos.x.abs() + h.x, 0.0, iso.pos.z.abs() + h.z).length()
                        }
                    }
                    _ => 1.0,
                })
                .fold(0.0f32, f32::max);
            Obstacle { at: t.pos, r }
        })
        .filter(|o| o.r > 0.0)
        .collect()
}

/// What the HUD shows for the mission this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MissionHud {
    /// Mission name.
    pub name: String,
    /// The objective line (with progress), if any.
    pub objective: Option<String>,
    /// The contextual prompt.
    pub hint: Option<String>,
    /// Where the waypoint points, local coordinates.
    pub waypoint: Option<Vec3>,
    /// The offered action and its hold progress, 0 to 1.
    pub action: Option<(String, f32)>,
    /// The subtitle showing.
    pub subtitle: Option<String>,
    /// A cutscene is playing: letterbox the frame.
    pub letterbox: bool,
    /// Skip hold progress, 0 to 1, while a cutscene plays.
    pub skip: f32,
    /// The mission is complete.
    pub complete: bool,
}

/// The mission HUD at `alpha` of the way through the current tick, or
/// `None` without a mission.
pub fn hud(world: &World, alpha: f32) -> Option<MissionHud> {
    let run = world.get_resource::<MissionRun>()?;
    let tick = world.resource::<Tick>().0;
    let origin = *world.resource::<WorldOrigin>();
    let mut h = MissionHud {
        name: run.def.name.clone(),
        complete: run.complete,
        ..Default::default()
    };
    if let Some(c) = &run.cutscene {
        let t = c.time(tick, alpha);
        h.letterbox = true;
        h.subtitle = c.timeline.subtitle_at(t).map(String::from);
        let need = (run.def.rules.skip_hold_s * fate_core::TICK_HZ as f32).max(1.0);
        h.skip = (c.skip_ticks as f32 / need).clamp(0.0, 1.0);
        return Some(h);
    }
    h.subtitle = run.subtitle.as_ref().map(|(s, _)| s.clone());
    if run.complete {
        h.objective = Some("Mission complete".into());
        return Some(h);
    }
    let Some(o) = run.objective_def().filter(|_| run.beat_started) else {
        return Some(h);
    };
    let mut line = o.text.clone();
    let mut hint = o.hint.clone();
    let mut waypoint = run.waypoint.as_ref().map(|a| run.areas[a].local(&origin));
    let player = player_frame(world).map(|s| s.pos);
    let wanted = wanted_materials(world, run);
    let nearest_node = |world: &World| {
        player
            .and_then(|p| useful_node(world, p, &wanted))
            .map(|n| n.pos)
    };
    match &o.kind {
        ObjectiveKind::DriveDistance(m) => {
            line = format!("{line} ({:.0} / {m:.0} m)", run.driven_m.min(*m));
        }
        ObjectiveKind::Scavenge(n) => {
            let done = world
                .get_resource::<ScavengeStats>()
                .map_or(0, |s| s.scavenged)
                .saturating_sub(run.scavenged_base);
            line = format!("{line} ({} / {n})", done.min(*n));
            if waypoint.is_none() {
                waypoint = nearest_node(world);
            }
            // Whether a node is in reach: the scavenge only starts there.
            if let Some(p) = player
                && let Some(node) = useful_node(world, p, &wanted)
            {
                let range = crate::items::ScavengeRules::builtin().scavenge_range_m;
                let gap = Vec3::new(node.pos.x - p.x, 0.0, node.pos.z - p.z).length() - node.reach;
                hint = Some(if gap <= range {
                    "In reach: stop and hold E to scavenge".to_string()
                } else {
                    format!("Drive {:.0} m closer, then stop and hold E", gap - range)
                });
            }
        }
        ObjectiveKind::ReachArea(a) => waypoint = Some(run.areas[a].local(&origin)),
        ObjectiveKind::Deliver(_, a) => waypoint = Some(run.areas[a].local(&origin)),
        ObjectiveKind::Hold(id) => {
            if let (Some(def), Some(st)) = (
                run.def.holds.iter().find(|h| &h.id == id),
                world.get_resource::<crate::waves::HoldState>(),
            ) {
                line = format!(
                    "{line} ({:.0} / {:.0} s, {} drones)",
                    st.elapsed_s.min(def.duration_s),
                    def.duration_s,
                    st.alive.len()
                );
                if !hold_running(world, run, def) {
                    hint = Some("Possess each pump station and switch it on (1)".to_string());
                }
                waypoint = Some(run.areas[&def.area].local(&origin));
            }
        }
        ObjectiveKind::Haul(item, n, to, depot) => {
            let carried = mission_vehicle_count(world, item);
            line = format!(
                "{line} ({} / {n} delivered, {carried} in the bed)",
                run.hauled.min(*n)
            );
            let target = if carried > 0 { to } else { depot };
            waypoint = Some(run.areas[target].local(&origin));
        }
        ObjectiveKind::Contribute(project, _) if crate::inventory_store::active(world) => {
            line = format!(
                "{line} ({})",
                crate::project::hud_line(&run.project, project)
            );
        }
        ObjectiveKind::DigChannel(id) => {
            if let Some(t) = world.get_resource::<crate::terrain::Terrain>() {
                let c = &run.channels[id];
                let pct = 100.0 * c.progress(&t.world);
                line = format!("{line} ({pct:.0} / {:.0} %)", 100.0 * c.done_frac);
                if let Some(p) = c.next_undug(&t.world, &origin) {
                    waypoint = Some(p);
                }
            }
        }
        ObjectiveKind::Craft(r) => {
            if let (Some(r), Some(inv)) = (craft::recipe(r), world.get_resource::<Inventory>()) {
                let queued = world.get_resource::<CraftQueue>().and_then(|q| {
                    q.jobs
                        .iter()
                        .find(|j| j.recipe == r.id)
                        .map(|j| j.done_tick)
                });
                if let Some(done) = queued {
                    let left = done.saturating_sub(tick) as f32 / fate_core::TICK_HZ as f32;
                    hint = Some(format!("Crafting... {left:.0} s"));
                } else if let Err(craft::CraftError::Missing(m)) =
                    craft::can_craft(inv, r, Station::Workbench)
                {
                    let need: Vec<String> = m
                        .iter()
                        .map(|(id, need, have)| {
                            format!(
                                "{:.1} kg {}",
                                (need - have) as f32 / 1000.0,
                                id.trim_start_matches("mat.").replace('_', " ")
                            )
                        })
                        .collect();
                    hint = Some(format!(
                        "Need {} more: scavenge another wreck",
                        need.join(", ")
                    ));
                    waypoint = nearest_node(world);
                }
            }
        }
        ObjectiveKind::Possess(_) | ObjectiveKind::Load(_) => {
            if let Some(f) = run.tags.get("forklift")
                && let Some(t) = world.get::<fate_core::Transform>(f.entity)
            {
                waypoint = Some(t.pos);
            }
        }
        ObjectiveKind::EquipPart(..) | ObjectiveKind::Contribute(..) => {}
    }
    if let Some(verb) = &run.action.verb {
        let need = (run.def.rules.action_hold_s * fate_core::TICK_HZ as f32).max(1.0);
        h.action = Some((
            verb.clone(),
            (run.action.ticks as f32 / need).clamp(0.0, 1.0),
        ));
    }
    // Throttle held without moving: say a respawn is coming.
    let stuck_after = run.def.rules.stuck_respawn_s * fate_core::TICK_HZ as f32;
    if run.stuck_ticks as f32 > stuck_after * 0.4 {
        let left = (stuck_after - run.stuck_ticks as f32) / fate_core::TICK_HZ as f32;
        hint = Some(format!(
            "Stuck? Back to the last checkpoint in {:.0} s",
            left.max(0.0).ceil()
        ));
    }
    h.objective = Some(line);
    h.hint = hint;
    // Round the first building in the way (playtest finding 15: from the
    // road checkpoint the ford is straight through the gas station).
    h.waypoint = match (waypoint, player) {
        (Some(w), Some(p)) => Some(around(p, w, &obstacles(world))),
        (w, _) => w,
    };
    Some(h)
}

/// The cutscene camera at `alpha` of the way through the tick, in local
/// coordinates, while one plays.
pub fn cutscene_shot(world: &World, alpha: f32) -> Option<Shot> {
    let run = world.get_resource::<MissionRun>()?;
    let c = run.cutscene.as_ref()?;
    let tick = world.resource::<Tick>().0;
    let origin = *world.resource::<WorldOrigin>();
    let t = c.time(tick, alpha);
    Some(c.frame.shot_local(&origin, c.timeline.camera_at(t)))
}

/// Mission 1 is done: the pickup the player drove becomes their first garage
/// vehicle (FATE-98), as it stands, unless the garage already has vehicles.
/// In store mode it always has: the pickup is the store's starter vehicle
/// from the start (`inventory_store::bind_player_vehicle`), so this grants
/// nothing (FATE-136 part 3b).
fn grant_story_vehicle(world: &mut World) {
    if crate::inventory_store::active(world) {
        return;
    }
    world.init_resource::<garage::Garage>();
    if !world.resource::<garage::Garage>().vehicles.is_empty() {
        return;
    }
    let Some(v) = player_vehicle(world) else {
        return;
    };
    let Some(loadout) = garage::loadout_from_world(world, v) else {
        return;
    };
    let cx = garage::roster::Context {
        rules: garage::GarageRules::builtin(),
        lib: garage::library(),
        tier: 0,
    };
    let entity = world.resource::<Vehicles>().0[v].entity;
    let granted = {
        let mut g = world.resource_mut::<garage::Garage>();
        garage::roster::grant(&mut g, cx, "Utility pickup", loadout)
    };
    if let Ok(id) = granted {
        world.entity_mut(entity).insert(garage::GarageId(id));
    }
}

// ------------------------------------------------------------ save/resume --

/// The save for the current state: the inventory, the profile flags, and
/// the mission at its last checkpoint.
pub fn save_file(world: &World) -> SaveFile {
    let inv = world
        .get_resource::<Inventory>()
        .cloned()
        .unwrap_or_default();
    let mut s = SaveFile::new(inv);
    // The garage rides in the same save (FATE-98).
    if let Some(g) = world.get_resource::<garage::Garage>() {
        s.garage = g.clone();
    }
    s.meta_imported = world
        .get_resource::<garage::store::MetaImported>()
        .is_some_and(|m| m.0);
    // The camp's utilities, and the player's world in the world store
    // (FATE-52, FATE-47).
    if let Some(st) = world.get_resource::<crate::settlement::Settlements>() {
        s.settlements = st.0.clone();
    }
    s.world = world
        .get_resource::<crate::terrain::Terrain>()
        .and_then(|t| t.world.saved.as_ref().map(|w| w.meta.id.clone()));
    // The player world's emptied loot caches and when (FATE-128), by its
    // terrain seed.
    if let (Some(l), Some(t)) = (
        world.get_resource::<crate::world_caches::LootedCaches>(),
        world.get_resource::<crate::terrain::Terrain>(),
    ) {
        l.write_save(&mut s, t.world.seed);
    }
    let Some(run) = world.get_resource::<MissionRun>() else {
        return s;
    };
    s.unlocks = run.unlocks.clone();
    let loadout = player_vehicle(world)
        .and_then(|v| garage::loadout_of(world, world.resource::<Vehicles>().0[v].entity))
        .map(|d| {
            d.mounts
                .iter()
                .map(|m| (m.anchor.clone(), m.part.clone()))
                .collect()
        })
        .unwrap_or_default();
    let (beat, area) = run
        .checkpoint
        .clone()
        .unwrap_or((0, run.def.start.area.clone()));
    s.missions.insert(
        run.def.id.clone(),
        MissionSave {
            checkpoint_beat: beat as u32,
            checkpoint_area: area,
            loadout,
            complete: run.complete,
            project: run.project.clone(),
        },
    );
    s
}

/// Resumes from `save`: the inventory and flags, then the mission at its
/// checkpoint beat with the state earlier beats left (spawns, the toolkit),
/// and the player's vehicle rebuilt in the checkpoint area with its saved
/// parts. Returns whether the save had this mission.
pub fn resume(app: &mut App, save: &SaveFile) -> bool {
    let found = resume_in(&mut app.world, save);
    // The camp's structures the save's progress calls for (FATE-52).
    crate::settlement::spawn_structures(&mut app.world);
    // The checkpoint may be far from where the scene was primed.
    if found && app.world.contains_resource::<crate::terrain::Terrain>() {
        crate::terrain::prime(app);
    }
    found
}

/// [`resume`] on a bare world, without priming the terrain.
pub fn resume_in(world: &mut World, save: &SaveFile) -> bool {
    *world.resource_mut::<Inventory>() = save.inventory.clone();
    world.insert_resource(save.garage.clone());
    world.insert_resource(garage::store::MetaImported(save.meta_imported));
    world.insert_resource(crate::settlement::Settlements(save.settlements.clone()));
    // The solo map is the player's world: its emptied loot caches carry
    // over and refill by the store's time (FATE-128).
    if let Some(seed) = world
        .get_resource::<crate::terrain::Terrain>()
        .map(|t| t.world.seed)
    {
        world.insert_resource(crate::world_caches::LootedCaches::from_save(save, seed));
    }
    let mut run = world.resource::<MissionRun>().clone();
    run.unlocks = save.unlocks.clone();
    let Some(m) = save.missions.get(&run.def.id).cloned() else {
        *world.resource_mut::<MissionRun>() = run;
        return false;
    };
    let beat = (m.checkpoint_beat as usize).min(run.def.beats.len());
    let upto = if m.complete {
        run.def.beats.len()
    } else {
        beat
    };
    for b in &run.def.beats[..upto] {
        for e in b.events.iter().chain(&b.done) {
            fire(world, &mut run, e, true);
        }
    }
    run.beat = upto;
    run.beat_started = false;
    run.complete = m.complete;
    run.checkpoint = Some((beat, m.checkpoint_area.clone()));
    run.project = m.project.clone().resumed();
    for t in run.tags.values_mut() {
        t.loaded = false;
    }
    if let Some(v) = player_vehicle(world) {
        let mut def = world
            .resource::<Vehicles>()
            .0
            .get(v)
            .and_then(|e| garage::loadout_of(world, e.entity));
        if let Some(d) = def.as_mut() {
            for mnt in d.mounts.iter_mut() {
                if let Some((_, p)) = m.loadout.iter().find(|(a, _)| *a == mnt.anchor) {
                    mnt.part = p.clone();
                }
            }
        }
        if let Some(d) = def {
            let origin = *world.resource::<WorldOrigin>();
            let at = start_pose(&run.areas[&m.checkpoint_area], &origin);
            let _ = garage::rebuild(world, v, &d, Some(at));
        }
    }
    // A save at a beat with a cutscene replays it; it can be skipped.
    *world.resource_mut::<MissionRun>() = run;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_parses_and_is_listed() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/missions");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("data/missions")
            .flatten()
            .map(|e| format!("data/missions/{}", e.file_name().to_string_lossy()))
            .collect();
        on_disk.sort();
        let listed: Vec<String> = MISSION_FILES.iter().map(|(p, _)| p.to_string()).collect();
        assert_eq!(on_disk, listed);
        assert_eq!(library().len(), MISSION_FILES.len());
    }

    #[test]
    fn mission_1_follows_the_spec_beats() {
        let m = get("m1_first_host").expect("mission 1");
        let ids: Vec<&str> = m.beats.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "spark_fall",
                "wake",
                "find_tires",
                "craft_tires",
                "fit_tires",
                "the_road",
                "crystal_seed",
                "possess",
                "deliver",
                "camp"
            ]
        );
        let unlocks: BTreeSet<&str> = m
            .beats
            .iter()
            .flat_map(|b| b.events.iter().chain(&b.done))
            .filter_map(|e| match e {
                EventDef::Unlock(f) => Some(f.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            unlocks,
            ["camp", "m1_complete", "possession", "workbench"]
                .into_iter()
                .collect()
        );
    }

    #[test]
    fn bad_missions_are_rejected() {
        let good = MISSION_FILES[0].1;
        assert!(MissionDef::parse(good).is_ok());
        for (from, to) in [
            (
                "Waypoint(Some(\"gas_station\"))",
                "Waypoint(Some(\"nowhere\"))",
            ),
            ("Cutscene(\"m1_seed\")", "Cutscene(\"m9\")"),
            ("Load(\"crate\")", "Load(\"box\")"),
            ("version: 1,\n    id: \"m1", "version: 3,\n    id: \"m1"),
        ] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good, "{from}");
            assert!(
                MissionDef::parse(&bad).is_err(),
                "{from} → {to} was accepted"
            );
        }
    }
}
