//! Possession (FATE-36, spec 06b §16): the alien jumps from the machine it
//! inhabits to a nearby one.
//!
//! - **Targeting.** Every tick, the best [`Possessable`] within `range_m` of
//!   the host with a clear line of sight: the lowest
//!   `distance / range + angle_weight · angle / π`, where the angle is off the
//!   host's forward axis. Only static world geometry blocks the view.
//! - **Transfer.** Hold Possess ([`BUTTON_POSSESS`]) on the same target for
//!   `hold_s`. From a tool machine with no target in reach, the target is the
//!   home vehicle, wherever it is (a recall; FATE-52). A vehicle becomes the
//!   new home for good, and the old one parks with the handbrake on. A
//!   machine is controlled for its `duration_s`, then control returns home
//!   and machines are locked out for its `cooldown_s`.
//!   A `duration_s` of 0 makes the machine a tool (the forklift): controlled
//!   until the alien jumps back, with no limit.
//! - **Machines.** Their verbs map to inputs: Drive to throttle and steer;
//!   Lift / PumpOn / Rotate-left to [`BUTTON_VERB_A`]; Lower / PumpOff /
//!   Rotate-right to [`BUTTON_VERB_B`]. Phase 1 has the forklift, the pump
//!   and a turret stub.
//! - **Events.** [`PossessionEvent`]s for mission scripts, and `VfxEvent`s:
//!   `PossessSiphon` while charging, `PossessSpark` on the jump and
//!   `PossessGate` at the new host.

use std::collections::BTreeSet;
use std::ops::{Deref, DerefMut};
use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::presentation;
use fate_core::vfx::{VfxEvent, VfxKind};
use fate_core::{App, CurrentInputs, FixedUpdate, PrevTransform, Quat, Tick, Transform, Vec3};
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld,
    QueryFilter, Shape, groups,
};
use serde::Deserialize;

use crate::physics::{BodyShapes, Physics, PreStep, SimBody};
use crate::terrain::Terrain;
use crate::vehicle::{DriverInput, VehicleController, Vehicles};

/// `InputFrame::buttons` bit: Possess (hold).
pub const BUTTON_POSSESS: u32 = 1 << 6;
/// `InputFrame::buttons` bit: a machine's first verb (Lift, PumpOn, rotate left).
pub const BUTTON_VERB_A: u32 = 1 << 7;
/// `InputFrame::buttons` bit: a machine's second verb (Lower, PumpOff, rotate right).
pub const BUTTON_VERB_B: u32 = 1 << 8;

/// Every possessable file, compiled in: (repo path, text).
pub const POSSESSABLE_FILES: &[(&str, &str)] = &[
    (
        "data/possessables/crane.ron",
        include_str!("../../../data/possessables/crane.ron"),
    ),
    (
        "data/possessables/excavator.ron",
        include_str!("../../../data/possessables/excavator.ron"),
    ),
    (
        "data/possessables/forklift.ron",
        include_str!("../../../data/possessables/forklift.ron"),
    ),
    (
        "data/possessables/generator.ron",
        include_str!("../../../data/possessables/generator.ron"),
    ),
    (
        "data/possessables/pump.ron",
        include_str!("../../../data/possessables/pump.ron"),
    ),
    (
        "data/possessables/pump_station.ron",
        include_str!("../../../data/possessables/pump_station.ron"),
    ),
    (
        "data/possessables/turret.ron",
        include_str!("../../../data/possessables/turret.ron"),
    ),
    (
        "data/possessables/vehicle.ron",
        include_str!("../../../data/possessables/vehicle.ron"),
    ),
];

/// `data/possession.ron`, compiled in.
pub const POSSESSION: (&str, &str) = (
    "data/possession.ron",
    include_str!("../../../data/possession.ron"),
);

/// What possessing it gives.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum PossessKind {
    /// Full, permanent control.
    Vehicle,
    /// Timed control, then a cooldown.
    Machine,
}

/// A machine action mapped to an input.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum Verb {
    /// Throttle and steer.
    Drive,
    /// Raise the forks.
    Lift,
    /// Lower the forks.
    Lower,
    /// Switch the pump on.
    PumpOn,
    /// Switch the pump off.
    PumpOff,
    /// Turn the turret.
    Rotate,
    /// Raise and lower the excavator's boom (verbs 1 and 2; FATE-52).
    Boom,
    /// Slew the excavator's house (verbs 3 and 4; FATE-52).
    Slew,
    /// Hold Interact for a dig stroke (FATE-52).
    Dig,
}

/// One `data/possessables/*.ron` file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PossessableDef {
    /// Format version (1).
    pub version: u32,
    /// Id, `possess.<name>`.
    pub id: String,
    /// Vehicle or machine.
    pub kind: PossessKind,
    /// Verbs while possessed.
    pub verbs: Vec<Verb>,
    /// Control time for machines, s (0 for vehicles: permanent).
    pub duration_s: f32,
    /// Lock-out after a machine possession, s.
    pub cooldown_s: f32,
    /// Jumping in or out plays the possession effects (siphon, spark,
    /// gate). Off for a tool the alien just climbs into (the crane).
    #[serde(default = "effects_on")]
    pub effects: bool,
}

fn effects_on() -> bool {
    true
}

/// `data/possession.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PossessionRules {
    /// Format version (1).
    pub version: u32,
    /// Targeting range, m.
    pub range_m: f32,
    /// Hold time to transfer, s.
    pub hold_s: f32,
    /// Camera transition after a transfer, s.
    pub camera_transition_s: f32,
    /// Weight of the angle term in the target score.
    pub angle_weight: f32,
    /// Ray start height above the host, m.
    pub eye_height_m: f32,
}

fn parse<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T, String> {
    ron::from_str(text).map_err(|e| e.to_string())
}

/// Parses a `data/possessables/*.ron` file (docs-gen reads them from disk).
pub fn parse_def(text: &str) -> Result<PossessableDef, String> {
    let d: PossessableDef = parse(text)?;
    if d.version != 1 {
        return Err(format!("unsupported version {}", d.version));
    }
    if d.duration_s < 0.0 || d.cooldown_s < 0.0 {
        return Err(format!("{}: negative duration or cooldown", d.id));
    }
    Ok(d)
}

/// Parses `data/possession.ron`.
pub fn parse_rules(text: &str) -> Result<PossessionRules, String> {
    let r: PossessionRules = parse(text)?;
    if r.version != 1 || r.range_m <= 0.0 || r.hold_s <= 0.0 {
        return Err("version 1, positive range and hold time".into());
    }
    Ok(r)
}

impl PossessionRules {
    /// The compiled-in rules.
    pub fn builtin() -> &'static Self {
        static R: OnceLock<PossessionRules> = OnceLock::new();
        R.get_or_init(|| {
            let r: Self = parse(POSSESSION.1).expect("data/possession.ron");
            assert!(
                r.version == 1 && r.range_m > 0.0 && r.hold_s > 0.0,
                "data/possession.ron"
            );
            r
        })
    }

    /// Ticks of holding Possess that transfer.
    pub fn hold_ticks(&self) -> u32 {
        (self.hold_s * fate_core::TICK_HZ as f32).round() as u32
    }
}

/// Every compiled-in possessable.
pub fn library() -> &'static [PossessableDef] {
    static L: OnceLock<Vec<PossessableDef>> = OnceLock::new();
    L.get_or_init(|| {
        POSSESSABLE_FILES
            .iter()
            .map(|(p, t)| {
                let d: PossessableDef = parse(t).unwrap_or_else(|e| panic!("{p}: {e}"));
                assert_eq!(d.version, 1, "{p}");
                assert!(
                    d.duration_s >= 0.0 && d.cooldown_s >= 0.0,
                    "{p}: negative duration or cooldown"
                );
                d
            })
            .collect()
    })
}

/// A possessable by id.
pub fn def(id: &str) -> Option<&'static PossessableDef> {
    library().iter().find(|d| d.id == id)
}

/// Something that can be possessed. For a vehicle it sits on the vehicle
/// entity; for a machine, on the machine's entity.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Possessable {
    /// Its `data/possessables/` id.
    pub def: String,
    /// The body whose pose is its position and forward axis.
    pub body: BodyHandle,
    /// Horizontal radius: a ray that stops within this of the centre has
    /// reached it.
    pub radius: f32,
}

/// A vehicle left behind: its controller is held at full brake with the
/// handbrake on.
#[derive(Component, Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Parked;

/// A machine's moving state.
#[derive(Component, Clone, Debug, PartialEq)]
pub enum Machine {
    /// Drives and lifts. Both bodies are kinematic.
    Forklift {
        /// The chassis.
        base: BodyHandle,
        /// The fork plate.
        fork: BodyHandle,
        /// Fork plate centre height above the base origin, m.
        fork_h: f32,
        /// Heading about +Y, rad (0 faces −Z).
        yaw: f32,
    },
    /// Pumps when on.
    Pump {
        /// Running.
        on: bool,
    },
    /// Turns (Phase 2 adds the weapon).
    Turret {
        /// Heading, rad.
        yaw: f32,
    },
}

/// Forklift tuning.
pub mod forklift {
    /// Base half-extents, m.
    pub const BASE_HALF: [f32; 3] = [0.6, 0.5, 1.0];
    /// Fork plate half-extents, m.
    pub const FORK_HALF: [f32; 3] = [0.45, 0.04, 0.55];
    /// Fork centre ahead of the base centre, m.
    pub const FORK_AHEAD: f32 = 1.55;
    /// Top speed, m/s.
    pub const SPEED_MPS: f32 = 2.5;
    /// Turn rate at full steer, rad/s.
    pub const YAW_RATE: f32 = 0.8;
    /// Fork speed, m/s.
    pub const LIFT_MPS: f32 = 0.5;
    /// Fork centre height range above the ground, m.
    pub const FORK_RANGE: (f32, f32) = (0.06, 2.4);
}

/// Who one player's alien inhabits.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerPossession {
    /// The player slot whose input controls it (an index into
    /// [`CurrentInputs`]).
    pub slot: usize,
    /// The vehicle it drives when not in a machine.
    pub home: Entity,
    /// What it inhabits now (the home vehicle or a machine).
    pub host: Entity,
    /// The best target this tick.
    pub target: Option<Entity>,
    /// Ticks Possess has been held on `target`.
    pub hold_ticks: u32,
    /// Tick a machine possession ends on.
    pub machine_until: Option<u32>,
    /// Machines can be possessed again from this tick.
    pub machine_ready_tick: u32,
    /// Possess must be released before the next hold counts.
    pub needs_release: bool,
    /// The last transfer: (host position before it, tick), for the camera.
    pub transition: Option<(Vec3, u32)>,
}

impl PlayerPossession {
    /// Player `slot` in its vehicle `home`.
    pub fn new(slot: usize, home: Entity) -> Self {
        Self {
            slot,
            home,
            host: home,
            target: None,
            hold_ticks: 0,
            machine_until: None,
            machine_ready_tick: 0,
            needs_release: false,
            transition: None,
        }
    }
}

/// Who each player's alien inhabits.
///
/// It dereferences to the first player's, which is the only one in story
/// missions and in the clients. Code that must serve everybody uses
/// [`Possession::players`].
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct Possession {
    first: PlayerPossession,
    /// Further players, by slot.
    more: Vec<PlayerPossession>,
}

impl From<PlayerPossession> for Possession {
    fn from(first: PlayerPossession) -> Self {
        Self {
            first,
            more: Vec::new(),
        }
    }
}

impl Deref for Possession {
    type Target = PlayerPossession;
    fn deref(&self) -> &PlayerPossession {
        &self.first
    }
}

impl DerefMut for Possession {
    fn deref_mut(&mut self) -> &mut PlayerPossession {
        &mut self.first
    }
}

impl Possession {
    /// Every player: the first, then the others by slot.
    pub fn players(&self) -> impl Iterator<Item = &PlayerPossession> {
        std::iter::once(&self.first).chain(&self.more)
    }

    /// Every player, to change.
    pub fn players_mut(&mut self) -> impl Iterator<Item = &mut PlayerPossession> {
        std::iter::once(&mut self.first).chain(&mut self.more)
    }

    /// The player in `slot`.
    pub fn of(&self, slot: usize) -> Option<&PlayerPossession> {
        self.players().find(|p| p.slot == slot)
    }

    /// The player inside machine `e` (not a home vehicle).
    pub fn in_machine(&self, e: Entity) -> Option<&PlayerPossession> {
        self.players().find(|p| p.host == e && p.host != p.home)
    }

    /// Adds a player, or replaces the one in the same slot.
    pub fn set(&mut self, player: PlayerPossession) {
        if let Some(p) = self.players_mut().find(|p| p.slot == player.slot) {
            *p = player;
            return;
        }
        self.more.push(player);
        self.more.sort_by_key(|p| p.slot);
    }
}

/// The slot of the first player: the one the story, the save and the client
/// follow. 0 without possession.
pub fn first_slot(world: &World) -> usize {
    world.get_resource::<Possession>().map_or(0, |p| p.slot)
}

/// What player `slot` cannot take because another player has it: their home
/// vehicles, their hosts and the vehicles they drive.
pub(crate) fn taken(world: &mut World, slot: usize) -> BTreeSet<Entity> {
    let mut out: BTreeSet<Entity> = world
        .query::<(Entity, &DriverInput)>()
        .iter(world)
        .filter(|(_, d)| d.0 != slot)
        .map(|(e, _)| e)
        .collect();
    if let Some(p) = world.get_resource::<Possession>() {
        for q in p.players().filter(|q| q.slot != slot) {
            out.extend([q.home, q.host]);
        }
    }
    out
}

/// Why a transfer was refused.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Machines are cooling down.
    Cooldown,
}

/// What mission scripts and the HUD hear.
#[derive(Clone, Debug, PartialEq)]
pub enum PossessionEvent {
    /// Control moved to `entity`.
    Possessed {
        /// The new host.
        entity: Entity,
        /// Vehicle or machine.
        kind: PossessKind,
    },
    /// A machine possession ended; control is back home.
    Released {
        /// The machine.
        entity: Entity,
    },
    /// A hold completed but the transfer was refused.
    Refused {
        /// The target.
        entity: Entity,
        /// Why.
        why: Refusal,
    },
}

/// Possession events. Cleared every tick unless `keep` is set.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct PossessionEvents {
    /// The first player's events, oldest first.
    pub events: Vec<PossessionEvent>,
    /// The other players', with their slots.
    pub more: Vec<(usize, PossessionEvent)>,
    /// Keep them across ticks (a client or mission drains them).
    pub keep: bool,
}

/// Adds player `slot`'s events.
fn tell(world: &mut World, slot: usize, events: Vec<PossessionEvent>) {
    let first = slot == first_slot(world);
    let mut ev = world.resource_mut::<PossessionEvents>();
    if first {
        ev.events.extend(events);
    } else {
        ev.more.extend(events.into_iter().map(|e| (slot, e)));
    }
}

/// The possession systems.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PossessSet;

/// Starts possession with the player in vehicle `home` (an entity in
/// [`Vehicles`] with [`DriverInput`]), and schedules the systems. Call after
/// [`crate::vehicle::install`], and again for each further player.
pub fn install(app: &mut App, home: Entity) {
    fate_core::vfx::install(app);
    // The slot already driving the vehicle, or the first.
    let slot = app.world.get::<DriverInput>(home).map_or(0, |d| d.0);
    let player = PlayerPossession::new(slot, home);
    if let Some(mut p) = app.world.get_resource_mut::<Possession>() {
        p.set(player);
        return;
    }
    app.world.insert_resource(Possession::from(player));
    app.world.init_resource::<PossessionEvents>();
    app.fixed.add_systems(
        (
            possess.in_set(PossessSet).in_set(PreStep::Possess),
            hold_parked.in_set(PreStep::Override),
            drive_machines.in_set(PreStep::Machines),
        )
            .in_set(FixedUpdate),
    );
}

/// Makes vehicle entity `e` possessable (the `possess.vehicle` data).
pub fn make_possessable_vehicle(app: &mut App, e: Entity) {
    make_possessable_vehicle_in(&mut app.world, e);
}

/// [`make_possessable_vehicle`] on a bare world.
pub fn make_possessable_vehicle_in(world: &mut World, e: Entity) {
    let root = {
        let v = world.resource::<Vehicles>();
        v.0.iter().find(|x| x.entity == e).map(|x| x.assembly.root)
    };
    if let Some(body) = root {
        world.entity_mut(e).insert(Possessable {
            def: "possess.vehicle".into(),
            body,
            radius: 2.8,
        });
    }
}

fn track_kinematic(
    world: &mut World,
    pos: Vec3,
    rot: Quat,
    half: Vec3,
    filter: u32,
) -> (BodyHandle, Entity) {
    let body = {
        let mut p = world.resource_mut::<Physics>();
        let b = p.world.add_body(&BodyDesc {
            kind: BodyKind::Kinematic,
            pos,
            rot,
            ..Default::default()
        });
        let mut c = ColliderDesc::new(Shape::Cuboid(half));
        c.friction = 1.0;
        // Like world geometry to cargo, but never touching vehicles, so the
        // forks reach into a bed without shoving the truck.
        c.groups = CollisionGroups::new(groups::TERRAIN, filter);
        p.world.add_collider(b, &c);
        b
    };
    let e = crate::physics::track_in(
        world,
        body,
        BodyKind::Kinematic,
        vec![(Shape::Cuboid(half), Isometry::IDENTITY)],
    );
    (body, e)
}

/// Spawns the forklift at `pos` (on the ground) facing `yaw` (0 faces −Z),
/// forks down. Returns the possessable entity (the base).
pub fn spawn_forklift(app: &mut App, pos: Vec3, yaw: f32) -> Entity {
    spawn_forklift_in(&mut app.world, pos, yaw)
}

/// [`spawn_forklift`] on a bare world (exclusive systems: mission spawns).
pub fn spawn_forklift_in(world: &mut World, pos: Vec3, yaw: f32) -> Entity {
    use forklift::*;
    let rot = Quat::from_rotation_y(yaw);
    let not_vehicles = groups::ALL & !groups::VEHICLE;
    let base_half = Vec3::from(BASE_HALF);
    let (base, e) = track_kinematic(
        world,
        pos + Vec3::new(0.0, base_half.y, 0.0),
        rot,
        base_half,
        not_vehicles,
    );
    let fork_h = FORK_RANGE.0;
    let fork_pos = pos + rot * Vec3::new(0.0, fork_h, -FORK_AHEAD);
    let (fork, fe) = track_kinematic(world, fork_pos, rot, Vec3::from(FORK_HALF), not_vehicles);
    world
        .entity_mut(fe)
        .insert(crate::physics::Tint(vec![[0.30, 0.30, 0.32]]));
    world
        .entity_mut(e)
        .insert(crate::physics::Tint(vec![[0.85, 0.62, 0.08]]));
    world.entity_mut(e).insert((
        Possessable {
            def: "possess.forklift".into(),
            body: base,
            radius: 2.0,
        },
        Machine::Forklift {
            base,
            fork,
            fork_h,
            yaw,
        },
    ));
    e
}

/// Spawns a pump (or, with `turret`, a turret stub): a fixed box with a
/// machine state.
pub fn spawn_machine_stub(app: &mut App, pos: Vec3, turret: bool) -> Entity {
    let half = if turret {
        Vec3::new(0.6, 0.6, 0.6)
    } else {
        Vec3::new(0.5, 0.8, 0.5)
    };
    let body = {
        let mut p = app.world.resource_mut::<Physics>();
        let b = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: pos + Vec3::new(0.0, half.y, 0.0),
            ..Default::default()
        });
        p.world
            .add_collider(b, &ColliderDesc::new(Shape::Cuboid(half)));
        b
    };
    let e = crate::physics::track(
        app,
        body,
        BodyKind::Fixed,
        vec![(Shape::Cuboid(half), Isometry::IDENTITY)],
    );
    let (def, machine) = if turret {
        ("possess.turret", Machine::Turret { yaw: 0.0 })
    } else {
        ("possess.pump", Machine::Pump { on: false })
    };
    app.world.entity_mut(e).insert((
        Possessable {
            def: def.into(),
            body,
            radius: 1.0,
        },
        machine,
    ));
    e
}

/// The best target for a host at `at` facing `fwd`: in range, visible, and
/// lowest in `distance / range + angle_weight · angle / π`.
pub fn best_target(
    world: &dyn PhysicsWorld,
    host: Entity,
    at: Vec3,
    fwd: Vec3,
    candidates: &[(Entity, Vec3, f32, BodyHandle)],
) -> Option<Entity> {
    let r = PossessionRules::builtin();
    let eye = at + Vec3::new(0.0, r.eye_height_m, 0.0);
    let flat_fwd = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
    // A fixed host (a pump station, FATE-52) is static geometry itself: its
    // own body must not block its view.
    let host_body = candidates.iter().find(|c| c.0 == host).map(|c| c.3);
    let mut best: Option<(f32, Entity)> = None;
    for &(e, pos, radius, body) in candidates {
        if e == host {
            continue;
        }
        let to = pos - at;
        let d = Vec3::new(to.x, 0.0, to.z).length();
        if d > r.range_m || d < 1e-3 {
            continue;
        }
        // Line of sight: only static world geometry blocks it.
        let aim = pos + Vec3::new(0.0, r.eye_height_m * 0.5, 0.0) - eye;
        let len = aim.length();
        let filter = QueryFilter {
            groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
            exclude_body: host_body,
            exclude_sensors: true,
            exclude_fixed: false,
        };
        if let Some(hit) = world.raycast(eye, aim / len, len, filter)
            && hit.body != body
            && hit.toi < len - radius
        {
            continue;
        }
        let dir = Vec3::new(to.x, 0.0, to.z) / d;
        let angle = libm::acosf(dir.dot(flat_fwd).clamp(-1.0, 1.0));
        let score = d / r.range_m + r.angle_weight * angle / core::f32::consts::PI;
        if best.is_none_or(|(s, be)| score < s || (score == s && e < be)) {
            best = Some((score, e));
        }
    }
    best.map(|(_, e)| e)
}

/// The body, position and forward axis of an entity that can host: a
/// vehicle's frame or a machine's body.
fn host_pose(world: &World, e: Entity) -> Option<(BodyHandle, Vec3, Vec3)> {
    let body = world.get::<Possessable>(e).map(|p| p.body).or_else(|| {
        world
            .get_resource::<Vehicles>()?
            .0
            .iter()
            .find(|v| v.entity == e)
            .map(|v| v.assembly.root)
    })?;
    let s = world.resource::<Physics>().world.body_state(body);
    Some((body, s.pos, s.rot * Vec3::NEG_Z))
}

/// The entity a looping effect follows: a vehicle's frame part, or the
/// machine itself.
fn fx_anchor(world: &World, e: Entity) -> Entity {
    world
        .get_resource::<Vehicles>()
        .and_then(|v| {
            v.0.iter()
                .find(|x| x.entity == e)
                .and_then(|x| x.parts.first().copied())
        })
        .unwrap_or(e)
}

fn vfx(
    world: &mut World,
    kind: VfxKind,
    pos: Vec3,
    normal: Vec3,
    intensity: f32,
    attach: Option<Entity>,
) {
    let tick = world.resource::<Tick>().0;
    presentation::send(
        world,
        VfxEvent {
            kind,
            pos,
            normal,
            intensity,
            attach,
            tick,
        },
    );
}

/// Moves player `slot` to vehicle `to` and parks `from`.
fn hand_over(world: &mut World, slot: usize, from: Entity, to: Entity) {
    if let Ok(mut e) = world.get_entity_mut(from) {
        e.remove::<DriverInput>();
        e.insert(Parked);
    }
    if let Ok(mut e) = world.get_entity_mut(to) {
        e.remove::<Parked>();
        e.insert(DriverInput(slot));
    }
}

/// Every player's possession, the first player first.
fn possess(world: &mut World) {
    let players: Vec<PlayerPossession> =
        world.resource::<Possession>().players().cloned().collect();
    {
        let mut ev = world.resource_mut::<PossessionEvents>();
        if !ev.keep {
            ev.more.clear();
        }
    }
    let first = players[0].slot;
    for mut st in players {
        let slot = st.slot;
        let events = possess_one(world, &mut st);
        world.resource_mut::<Possession>().set(st);
        let Some(events) = events else { continue };
        if slot == first {
            let mut ev = world.resource_mut::<PossessionEvents>();
            if !ev.keep {
                ev.events.clear();
            }
        }
        tell(world, slot, events);
    }
}

/// One player's possession for this tick. Returns its events, or `None` if
/// its host is gone.
fn possess_one(world: &mut World, st: &mut PlayerPossession) -> Option<Vec<PossessionEvent>> {
    let tick = world.resource::<Tick>().0;
    let rules = PossessionRules::builtin();
    let held = world
        .get_resource::<CurrentInputs>()
        .is_some_and(|i| i.slot(st.slot).buttons & BUTTON_POSSESS != 0);
    let mut events = Vec::new();

    // A machine possession running out sends control home.
    if let Some(until) = st.machine_until
        && tick >= until
    {
        let machine = st.host;
        st.host = st.home;
        st.machine_until = None;
        let cd = world
            .get::<Possessable>(machine)
            .and_then(|p| def(&p.def))
            .map_or(0.0, |d| d.cooldown_s);
        st.machine_ready_tick = tick + (cd * fate_core::TICK_HZ as f32).round() as u32;
        let home = st.home;
        if let Ok(mut e) = world.get_entity_mut(home) {
            e.remove::<Parked>();
            e.insert(DriverInput(st.slot));
        }
        events.push(PossessionEvent::Released { entity: machine });
    }

    // While the alien flies as a spark (FATE-46) the spark does the
    // targeting and the transfer ([`crate::spark`]).
    if crate::spark::flying(world, st.slot) {
        st.hold_ticks = 0;
        st.target = None;
        return Some(events);
    }
    let (_, at, fwd) = host_pose(world, st.host)?;
    let taken = taken(world, st.slot);
    let mut q = world.query::<(Entity, &Possessable)>();
    let candidates: Vec<(Entity, Vec3, f32, BodyHandle)> = q
        .iter(world)
        .map(|(e, p)| (e, p.body, p.radius))
        .collect::<Vec<_>>()
        .into_iter()
        .filter(|(e, b, _)| !taken.contains(e) && world.resource::<Physics>().world.body_exists(*b))
        .map(|(e, b, r)| (e, world.resource::<Physics>().world.body_state(b).pos, r, b))
        .collect();
    let mut target = best_target(
        &world.resource::<Physics>().world,
        st.host,
        at,
        fwd,
        &candidates,
    );
    // From a tool machine (no time limit: the forklift, the excavator, a
    // pump station) with nothing in reach, Possess recalls the alien to its
    // home vehicle wherever it is (FATE-52: the excavator ends its channel
    // far from the pickup).
    if target.is_none() && st.host != st.home {
        let tool = world
            .get::<Possessable>(st.host)
            .and_then(|p| def(&p.def))
            .is_some_and(|d| d.kind == PossessKind::Machine && d.duration_s == 0.0);
        if tool && candidates.iter().any(|c| c.0 == st.home) {
            target = Some(st.home);
        }
    }
    let anchor = fx_anchor(world, st.host);
    // A tool (the crane) is climbed into and out of quietly.
    let loud = |e: Option<Entity>| {
        e.and_then(|e| world.get::<Possessable>(e))
            .and_then(|p| def(&p.def))
            .is_none_or(|d| d.effects)
    };
    let quiet = !loud(target) || !loud(Some(st.host));
    let vfx = |world: &mut World, kind, at, dir, v, a| {
        if !quiet {
            vfx(world, kind, at, dir, v, a);
        }
    };

    if !held {
        st.needs_release = false;
    }
    let charging = held && !st.needs_release && target.is_some();
    if !charging || target != st.target {
        if st.hold_ticks > 0 {
            vfx(world, VfxKind::Stop, at, Vec3::Y, 0.0, Some(anchor));
        }
        st.hold_ticks = 0;
    }
    st.target = target;
    if charging {
        if st.hold_ticks == 0 {
            vfx(
                world,
                VfxKind::PossessSiphon,
                at,
                Vec3::Y,
                1.0,
                Some(anchor),
            );
        }
        st.hold_ticks += 1;
        if st.hold_ticks >= rules.hold_ticks()
            && let Some(t) = target
        {
            vfx(world, VfxKind::Stop, at, Vec3::Y, 0.0, Some(anchor));
            st.hold_ticks = 0;
            st.needs_release = true;
            let kind = world
                .get::<Possessable>(t)
                .and_then(|p| def(&p.def))
                .map_or(PossessKind::Machine, |d| d.kind);
            let to_pos = candidates.iter().find(|c| c.0 == t).map_or(at, |c| c.1);
            if kind == PossessKind::Machine && tick < st.machine_ready_tick {
                events.push(PossessionEvent::Refused {
                    entity: t,
                    why: Refusal::Cooldown,
                });
            } else {
                let dir = (to_pos - at).normalize_or_zero();
                let dist = (to_pos - at).length() / rules.range_m;
                vfx(world, VfxKind::PossessSpark, at, dir, dist.min(1.0), None);
                vfx(world, VfxKind::PossessGate, to_pos, Vec3::Y, 1.0, None);
                if !quiet {
                    st.transition = Some((at, tick));
                }
                match kind {
                    PossessKind::Vehicle => {
                        // From a machine, control goes straight to the new
                        // vehicle; the old home stays parked.
                        let old_home = st.home;
                        hand_over(world, st.slot, old_home, t);
                        let from_machine = st.host != st.home;
                        st.machine_until = None;
                        if from_machine {
                            // Leaving a machine early still starts its cooldown.
                            let cd = world
                                .get::<Possessable>(st.host)
                                .and_then(|p| def(&p.def))
                                .map_or(0.0, |d| d.cooldown_s);
                            st.machine_ready_tick =
                                tick + (cd * fate_core::TICK_HZ as f32).round() as u32;
                            events.push(PossessionEvent::Released { entity: st.host });
                        }
                        st.home = t;
                        st.host = t;
                        retarget_player(world, st.slot, t);
                    }
                    PossessKind::Machine => {
                        let home = st.home;
                        if let Ok(mut e) = world.get_entity_mut(home) {
                            e.remove::<DriverInput>();
                            e.insert(Parked);
                        }
                        let dur = world
                            .get::<Possessable>(t)
                            .and_then(|p| def(&p.def))
                            .map_or(20.0, |d| d.duration_s);
                        st.host = t;
                        // A duration of 0 is a tool: controlled until the
                        // alien jumps back (FATE-37 playtest).
                        st.machine_until = (dur > 0.0)
                            .then(|| tick + (dur * fate_core::TICK_HZ as f32).round() as u32);
                    }
                }
                events.push(PossessionEvent::Possessed { entity: t, kind });
                // A derelict generator's one top-up (FATE-97).
                let home = st.home;
                crate::power::on_possessed(world, t, home);
            }
        }
    }
    Some(events)
}

/// Puts player `slot`'s alien in `t` at once, as a completed Possess hold does (FATE-46:
/// the spark's transfer): a vehicle becomes home and host; a machine
/// becomes host for its duration, with the home vehicle parked. Returns the
/// kind, or `None` if it was refused (machines cooling down) or the player
/// has no [`Possession`] (then only a vehicle's driver input moves).
pub fn take_over(world: &mut World, slot: usize, t: Entity) -> Option<PossessKind> {
    let tick = world.resource::<Tick>().0;
    let kind = world
        .get::<Possessable>(t)
        .and_then(|p| def(&p.def))
        .map_or(PossessKind::Vehicle, |d| d.kind);
    let player = world
        .get_resource::<Possession>()
        .and_then(|p| p.of(slot).cloned());
    let Some(mut st) = player else {
        if kind == PossessKind::Vehicle {
            let from: Vec<Entity> = world
                .query::<(Entity, &DriverInput)>()
                .iter(world)
                .filter(|(_, d)| d.0 == slot)
                .map(|(e, _)| e)
                .collect();
            for f in from {
                world.entity_mut(f).remove::<DriverInput>();
            }
            world
                .entity_mut(t)
                .remove::<Parked>()
                .insert(DriverInput(slot));
            retarget_player(world, slot, t);
            return Some(kind);
        }
        return None;
    };
    let mut events = Vec::new();
    match kind {
        PossessKind::Machine if tick < st.machine_ready_tick => {
            events.push(PossessionEvent::Refused {
                entity: t,
                why: Refusal::Cooldown,
            });
            tell(world, slot, events);
            return None;
        }
        PossessKind::Vehicle => {
            let old_home = st.home;
            hand_over(world, st.slot, old_home, t);
            st.machine_until = None;
            st.home = t;
            st.host = t;
            retarget_player(world, slot, t);
        }
        PossessKind::Machine => {
            let home = st.home;
            if let Ok(mut e) = world.get_entity_mut(home) {
                e.remove::<DriverInput>();
                e.insert(Parked);
            }
            let dur = world
                .get::<Possessable>(t)
                .and_then(|p| def(&p.def))
                .map_or(20.0, |d| d.duration_s);
            st.host = t;
            st.machine_until =
                (dur > 0.0).then(|| tick + (dur * fate_core::TICK_HZ as f32).round() as u32);
        }
    }
    st.hold_ticks = 0;
    st.needs_release = true;
    events.push(PossessionEvent::Possessed { entity: t, kind });
    let home = st.home;
    world.resource_mut::<Possession>().set(st);
    tell(world, slot, events);
    // A derelict generator's one top-up (FATE-97), from a spark too.
    crate::power::on_possessed(world, t, home);
    Some(kind)
}

/// A vehicle was rebuilt as a new entity (a garage swap or a mission
/// respawn): possession follows it, and it stays possessable.
pub fn rehome(world: &mut World, old: Entity, new: Entity) {
    if world.get::<Possessable>(old).is_some() || world.get_entity(old).is_err() {
        make_possessable_vehicle_in(world, new);
    }
    if let Some(mut possession) = world.get_resource_mut::<Possession>() {
        for p in possession.players_mut() {
            if p.home == old {
                p.home = new;
            }
            if p.host == old {
                p.host = new;
            }
        }
    }
}

/// After a vehicle transfer by player `slot`: scavenging follows the new frame, and the
/// terrain colliders follow the new vehicle as well as the old one.
fn retarget_player(world: &mut World, slot: usize, vehicle: Entity) {
    let Some((root, wheels)) = world
        .get_resource::<Vehicles>()
        .and_then(|v| v.0.iter().find(|x| x.entity == vehicle))
        .map(|x| {
            (
                x.assembly.root,
                x.assembly.wheels.iter().map(|w| w.body).collect::<Vec<_>>(),
            )
        })
    else {
        return;
    };
    crate::scavenge::follow(world, slot, root);
    let first = slot == first_slot(world);
    if let Some(mut t) = world.get_resource_mut::<Terrain>() {
        if !t.focus.iter().any(|(b, _)| *b == root) {
            // The first focus centres residency: the first player's frame.
            let at = if first { 0 } else { t.focus.len() };
            t.focus.insert(at, (root, false));
            t.focus.extend(wheels.iter().map(|w| (*w, true)));
        } else if first && let Some(i) = t.focus.iter().position(|(b, _)| *b == root) {
            let f = t.focus.remove(i);
            t.focus.insert(0, f);
        }
    }
}

pub(crate) fn hold_parked(mut q: Query<&mut VehicleController, With<Parked>>) {
    for mut c in &mut q {
        *c = VehicleController {
            brake: 1.0,
            handbrake: true,
            ..Default::default()
        };
    }
}

/// Turns each machine's state from the possessing player's input (the
/// forklift drives and lifts, a pump switches, a turret turns).
pub fn drive_machines(
    st: Res<Possession>,
    inputs: Option<Res<CurrentInputs>>,
    mut physics: ResMut<Physics>,
    mut machines: Query<(Entity, &mut Machine)>,
) {
    let dt = physics.cfg.dt;
    for (e, mut m) in &mut machines {
        let player = st.in_machine(e);
        let ours = player.is_some();
        let input = inputs
            .as_ref()
            .zip(player)
            .map(|(i, p)| i.slot(p.slot))
            .unwrap_or_default();
        let a = ours && input.buttons & BUTTON_VERB_A != 0;
        let b = ours && input.buttons & BUTTON_VERB_B != 0;
        match &mut *m {
            Machine::Forklift {
                base,
                fork,
                fork_h,
                yaw,
            } => {
                use forklift::*;
                let (throttle, steer) = if ours {
                    (input.throttle_f32(), input.steer_f32())
                } else {
                    (0.0, 0.0)
                };
                let w = -steer * YAW_RATE;
                *yaw += w * dt;
                let rot = Quat::from_rotation_y(*yaw);
                let v = rot * Vec3::new(0.0, 0.0, -throttle * SPEED_MPS);
                let lift = (f32::from(u8::from(a)) - f32::from(u8::from(b))) * LIFT_MPS;
                let new_h = (*fork_h + lift * dt).clamp(FORK_RANGE.0, FORK_RANGE.1);
                let vy = (new_h - *fork_h) / dt;
                *fork_h = new_h;
                let mut bs = physics.world.body_state(*base);
                bs.pos += v * dt;
                bs.rot = rot;
                bs.lin_vel = v;
                bs.ang_vel = Vec3::new(0.0, w, 0.0);
                // A body copied while at rest reads `sleeping`; passing that
                // back would put the forklift to sleep again every tick.
                bs.sleeping = false;
                physics.world.set_body_state(*base, &bs);
                let ground = bs.pos - Vec3::new(0.0, BASE_HALF[1], 0.0);
                let mut fs = physics.world.body_state(*fork);
                fs.pos = ground + rot * Vec3::new(0.0, *fork_h, -FORK_AHEAD);
                fs.rot = rot;
                fs.lin_vel = v + Vec3::new(0.0, vy, 0.0);
                fs.ang_vel = bs.ang_vel;
                fs.sleeping = false;
                physics.world.set_body_state(*fork, &fs);
            }
            Machine::Pump { on } => {
                if a {
                    *on = true;
                } else if b {
                    *on = false;
                }
            }
            Machine::Turret { yaw } => {
                *yaw += (f32::from(u8::from(a)) - f32::from(u8::from(b))) * 1.0 * dt;
            }
        }
    }
}

/// A dynamic crate (cargo group) for scenes and tests: `half` extents, at `pos`.
pub fn spawn_crate(app: &mut App, pos: Vec3, half: Vec3, mass: f32) -> (BodyHandle, Entity) {
    spawn_crate_in(&mut app.world, pos, half, mass)
}

/// [`spawn_crate`] on a bare world.
pub fn spawn_crate_in(world: &mut World, pos: Vec3, half: Vec3, mass: f32) -> (BodyHandle, Entity) {
    let body = {
        let mut p = world.resource_mut::<Physics>();
        let b = p.world.add_body(&BodyDesc {
            pos,
            mass: Some(mass),
            ..Default::default()
        });
        let mut c = ColliderDesc::new(Shape::Cuboid(half));
        c.friction = 0.9;
        c.groups = CollisionGroups::new(groups::CARGO, groups::ALL);
        p.world.add_collider(b, &c);
        b
    };
    let tr = Transform {
        pos,
        rot: Quat::IDENTITY,
    };
    let e = world
        .spawn((
            SimBody(body),
            BodyShapes {
                shapes: vec![(Shape::Cuboid(half), Isometry::IDENTITY)],
                kind: BodyKind::Dynamic,
            },
            tr,
            PrevTransform(tr),
            crate::physics::Tint(vec![[0.55, 0.38, 0.20]]),
        ))
        .id();
    (body, e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_parses_and_every_file_is_listed() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/possessables");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("data/possessables")
            .flatten()
            .map(|e| format!("data/possessables/{}", e.file_name().to_string_lossy()))
            .collect();
        on_disk.sort();
        let listed: Vec<String> = POSSESSABLE_FILES
            .iter()
            .map(|(p, _)| p.to_string())
            .collect();
        assert_eq!(on_disk, listed);
        // The forklift is a tool (no limit, no cooldown); the pump is timed.
        let f = def("possess.forklift").expect("forklift");
        assert_eq!(
            (f.kind, f.duration_s, f.cooldown_s),
            (PossessKind::Machine, 0.0, 0.0)
        );
        let p = def("possess.pump").expect("pump");
        assert_eq!((p.duration_s, p.cooldown_s), (20.0, 30.0));
        assert_eq!(
            def("possess.vehicle").map(|d| d.kind),
            Some(PossessKind::Vehicle)
        );
        let r = PossessionRules::builtin();
        assert_eq!((r.range_m, r.hold_ticks()), (15.0, 60));
    }
}
