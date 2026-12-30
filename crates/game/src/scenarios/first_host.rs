//! Mission 1, "First Host" (FATE-37), in the generated world.
//!
//! **`m1.first_host`** is the playable mission: the Dead Town with its
//! prefabs, the rusted pickup at the spawn, and the mission runner
//! ([`crate::mission`]) on `data/missions/m1_first_host.ron`. Clients play it
//! with `--play`; without it, the autopilot below drives.
//!
//! **`test.m1.autoplay`** is the same scene driven start to finish by
//! [`Autopilot`]: a closed-loop player that reads the mission state and the
//! world after every tick and picks the next tick's input, the way a person
//! would. Its inputs are recorded like anyone's, so the golden replay
//! (`tests/golden/test_m1_autoplay.fatereplay`) plays them back without it.
//!
//! | Beat | What the autopilot does |
//! | --- | --- |
//! | Spark fall | waits out the 25 s cutscene |
//! | Wake up | drives towards the gas station (50 m) |
//! | Find tyres | stops beside the gas station and holds Interact, twice |
//! | Craft, fit | holds Interact for the field toolkit's craft, waits 8 s, holds it again to fit |
//! | The road out | follows the dirt road through the ford to the site, around prefabs |
//! | The seed | waits out the 8 s cutscene |
//! | Possession | parks in the loading bay, holds Possess on the crane, magnets the crate, lifts it, slews and swings it out over the bed, drops it when the hook is still and raises the boom |
//! | Deliver | raises the boom, holds Possess to return to the truck, drives gently to the camp pad |

use std::sync::{Arc, Mutex};

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedPostUpdate, InputFrame, Tick, Vec2, Vec3, WorldOrigin};
use fate_sim::PhysicsWorld;
use fate_world::WorldData;
use fate_world::worldgen::Generator;

use super::Scenario;
use crate::items::Inventory;
use crate::mission::{self, Anchors, MissionRun, ObjectiveKind, Obstacle, around, obstacles};
use crate::physics::{self, Physics};
use crate::possess::{self, BUTTON_POSSESS, BUTTON_VERB_A, BUTTON_VERB_B, Possession};
use crate::scavenge::{self, BUTTON_INTERACT, Player, ScavengeState, ScavengeStats};
use crate::terrain::{self, Terrain};
use crate::vehicle::{self, BUTTON_HANDBRAKE, DriverInput, Vehicles};
use crate::{craft, crane, garage, origin};

/// The mission both scenes run.
pub const MISSION: &str = "m1_first_host";

/// Wrecks closer than this to the spawn are left out, so the pickup never
/// starts inside one, m.
const SPAWN_CLEAR_M: f32 = 8.0;

/// Builds Mission 1 into `app` for world `seed`: the generated terrain, the
/// Dead Town's prefabs, the starting pickup, possession and the mission.
pub fn build(app: &mut App, seed: u64) {
    build_mission(app, seed, mission::get(MISSION).expect("embedded mission"));
}

/// Builds the solo map for world `seed` with mission `def` running on it:
/// the generated terrain, the Dead Town's prefabs, the camp's slots, the
/// starting pickup at the mission's start area, possession, damage,
/// weapons and the mission (Mission 2 builds on it too, FATE-52).
pub fn build_mission(app: &mut App, seed: u64, def: &'static mission::MissionDef) {
    super::build_whole(app, &mut MissionBuild::new(seed, def));
}

/// [`build_mission`] in steps (FATE-65).
pub struct MissionBuild {
    seed: u64,
    def: &'static mission::MissionDef,
    g: Generator,
    stage: MapStage,
    gas: fate_core::WorldPos,
    priming: terrain::Priming,
    /// The autopilot's slot, for the scenes that have one.
    autopilot: Option<AutopilotSlot>,
}

/// What [`MissionBuild`] does next.
enum MapStage {
    /// The part library, which the web builds from the models it fetched.
    Library,
    Systems,
    /// The prefab placement to spawn.
    Prefab(usize),
    Vehicle,
    Terrain,
    Done,
}

impl MissionBuild {
    /// The build of world `seed` with mission `def`.
    pub fn new(seed: u64, def: &'static mission::MissionDef) -> Self {
        let g = Generator::new(seed);
        Self {
            seed,
            def,
            gas: g.spawn(),
            g,
            stage: MapStage::Library,
            priming: terrain::Priming::default(),
            autopilot: None,
        }
    }

    fn next(&mut self, app: &mut App, slice: &fate_core::Slice) {
        self.stage = match self.stage {
            MapStage::Library if garage::prepare_library(slice) => MapStage::Systems,
            MapStage::Library => MapStage::Library,
            MapStage::Systems => {
                self.systems(app);
                MapStage::Prefab(0)
            }
            MapStage::Prefab(i) if i < self.g.placements().len() => {
                self.prefab(app, i);
                MapStage::Prefab(i + 1)
            }
            MapStage::Prefab(_) => MapStage::Vehicle,
            MapStage::Vehicle => {
                self.vehicle(app);
                MapStage::Terrain
            }
            MapStage::Terrain if terrain::prime_sliced(app, &mut self.priming, slice) => {
                if let Some(slot) = &self.autopilot {
                    app.world.insert_resource(slot.clone());
                    app.fixed
                        .add_systems(autopilot.in_set(FixedPostUpdate).before(crate::damage::DamagePost));
                }
                MapStage::Done
            }
            MapStage::Terrain => MapStage::Terrain,
            MapStage::Done => MapStage::Done,
        };
    }

    /// The terrain and the systems.
    fn systems(&self, app: &mut App) {
        physics::install(app);
        origin::install(app);
        terrain::install(app, Terrain::new(WorldData::new(self.seed, Box::new(self.g.clone()))));
        vehicle::install(app);
        crate::crane::install(app);
        scavenge::install(app, Inventory::default());
        craft::install(app);
        crate::stats::install(app);
        // The camp's garage bay door and the garage roster (FATE-98), for the
        // bay the camp places on its pad (FATE-52).
        crate::structure::install(app);
        crate::garage::roster::install(app);
    }

    /// The generator's placement `i`: the Dead Town's buildings and wrecks.
    fn prefab(&mut self, app: &mut App, i: usize) {
        let wo = *app.world.resource::<WorldOrigin>();
        let spawn = wo.to_local(self.g.spawn());
        let pl = &self.g.placements()[i];
        if pl.prefab_id == "gas_station" {
            self.gas = pl.pos;
        }
        let at = wo.to_local(pl.pos);
        if pl.prefab_id.starts_with("wreck")
            && Vec3::new(at.x - spawn.x, 0.0, at.z - spawn.z).length() < SPAWN_CLEAR_M
        {
            return;
        }
        if let Some(p) = fate_world::prefab::get(&pl.prefab_id) {
            scavenge::spawn_prefab(app, p, at, pl.rot, pl.seed);
        }
    }

    /// The camp, the starting vehicle and the mission.
    fn vehicle(&self, app: &mut App) {
        let (g, def, gas) = (&self.g, self.def, self.gas);
        let wo = *app.world.resource::<WorldOrigin>();
        let settle = g.settlement();
        let abs = |p: fate_core::WorldPos| p.chunk.as_vec3() * fate_core::CHUNK_SIZE + p.local;
        let s = abs(settle);
        let road = Vec2::new(s.x, s.z).normalize_or(Vec2::NEG_Y);
        let ground_gen = g.clone();
        let anchors = Anchors {
            spawn: g.spawn(),
            gas_station: gas,
            ford: g.ford(),
            settlement: settle,
            road,
            ground: Box::new(move |x, z| ground_gen.column(x, z).height),
        };
        let areas = mission::resolve_areas(def, &anchors);
        // The camp's slots, off the same anchor (FATE-52).
        app.world
            .insert_resource(crate::settlement::camp_site(s, road, &*anchors.ground));
        app.world.init_resource::<crate::settlement::Settlements>();

        let vdef = mission::start_vehicle(def).expect("starting vehicle");
        let at = mission::start_pose(&areas[&def.start.area], &wo);
        let e = vehicle::spawn_vehicle(app, &vdef, garage::library(), at).expect("assemble the pickup");
        app.world
            .entity_mut(e)
            .insert((DriverInput(0), garage::Assembled(vdef)));
        mission::wear_start_tires(&mut app.world, def, 0);
        possess::make_possessable_vehicle(app, e);
        possess::install(app, e);
        let (frame, wheels) = {
            let v = app.world.resource::<Vehicles>();
            (
                v.0[0].assembly.root,
                v.0[0]
                    .assembly
                    .wheels
                    .iter()
                    .map(|w| w.body)
                    .collect::<Vec<_>>(),
            )
        };
        {
            let mut t = app.world.resource_mut::<Terrain>();
            t.focus.push((frame, false));
            t.focus.extend(wheels.iter().map(|w| (*w, true)));
        }
        app.world.insert_resource(Player { body: frame });
        app.world.insert_resource(origin::Focus(frame));
        app.world.init_resource::<CurrentInputs>();
        // Damage and part loss (FATE-31). A wreck respawns at the last mission
        // checkpoint with its fitted parts (the mission does it); damage's own
        // respawn is the fallback, and the checkpoint events move its camp.
        crate::damage::install(app);
        app.world.insert_resource(crate::damage::WreckRespawn {
            camp: at,
            vehicle: def.start.vehicle.clone(),
            mode: def.wreck_mode,
        });
        // Weapons (FATE-49): any weapon fitted at a weapon mount fires on the
        // driver's Fire button and aims with the camera.
        crate::weapons::install(app);
        mission::install(app, def, &anchors);
        crate::settlement::spawn_structures(&mut app.world);
        // LOD tiers (§20): vehicles far from the player drop to cheaper tiers.
        // Mission 1's only other vehicle, the crane, stays within 40 m of the
        // player (and a crane stays at tier 1), so this changes nothing yet;
        // it is on for the vehicles later missions add.
        crate::lod::install(app);
    }
}

impl super::BuildSteps for MissionBuild {
    fn step(&mut self, app: &mut App, slice: &fate_core::Slice) -> bool {
        while !matches!(self.stage, MapStage::Done) {
            self.next(app, slice);
            if slice.over() {
                break;
            }
        }
        matches!(self.stage, MapStage::Done)
    }
}

/// The autopilot's memory between ticks.
#[derive(Clone, Debug, Default)]
pub struct Autopilot {
    /// The input for the next tick.
    pub next: InputFrame,
    /// Scavenges seen finished, to release Interact between them.
    seen_scavenges: u32,
    /// Ticks Interact has been released for.
    released: u32,
    /// Crane stage: 0 pick, 1 lift, 2 slew, 3 out over the bed, 4 drop,
    /// 5 boom up.
    crane_stage: u8,
    /// Ticks in the current crane stage.
    crane_ticks: u32,
    /// Route progress on the road: 0 town exit, 1 ford, 2 site, 3 arrived.
    leg: u8,
    /// Ticks pushing on throttle without moving.
    stuck: u32,
    /// Ticks left backing out after getting stuck.
    backing: u32,
    /// The point the road leg is skirting an obstacle by, kept until passed.
    skirt: Option<Vec3>,
    /// Going round to come into the loading bay facing it.
    round_bay: bool,
}

/// The shared slot between the scenario (which hands out inputs) and the
/// observing system (which decides them).
#[derive(Resource, Clone, Default)]
pub struct AutopilotSlot(pub Arc<Mutex<Autopilot>>);

pub(super) fn yaw_err(fwd: Vec3, to: Vec3) -> f32 {
    let right = Vec3::new(-fwd.z, 0.0, fwd.x);
    libm::atan2f(to.dot(right), to.dot(fwd))
}

/// Steers and drives towards `target` at up to `cruise` m/s, slowing to stop
/// at it.
pub(super) fn drive(pos: Vec3, fwd: Vec3, vel: Vec3, target: Vec3, cruise: f32, stop: bool) -> InputFrame {
    let to = Vec3::new(target.x - pos.x, 0.0, target.z - pos.z);
    let d = to.length();
    let ang = yaw_err(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or(Vec3::NEG_Z), to);
    // Ground speed, signed by the direction of travel: in a slide the
    // forward component alone reads low, and full throttle spins the truck.
    let along = vel.dot(fwd);
    let ground = Vec3::new(vel.x, 0.0, vel.z).length();
    let speed = if along >= 0.0 { ground } else { along };
    // Too close and too far round to make the turn: back up turning the
    // other way (a three-point turn).
    if ang.abs() > 1.2 && d < 9.0 {
        return InputFrame {
            throttle: InputFrame::axis(-0.5),
            steer: InputFrame::axis(-ang.signum()),
            ..Default::default()
        };
    }
    let want = if stop { (0.55 * d).min(cruise) } else { cruise }
        * (1.0 - 0.6 * (ang.abs() / 1.2).min(1.0));
    let (throttle, brake) = if speed < want - 0.5 {
        ((want - speed).clamp(0.0, 1.0).max(0.35), 0)
    } else if speed > want + 0.8 {
        (0.0, (((speed - want) * 60.0) as u32).min(255) as u8)
    } else {
        (0.15, 0)
    };
    InputFrame {
        throttle: InputFrame::axis(throttle),
        brake,
        steer: InputFrame::axis((ang * 1.6).clamp(-1.0, 1.0)),
        ..Default::default()
    }
}

pub(super) fn hold(buttons: u32) -> InputFrame {
    InputFrame {
        brake: 255,
        buttons: buttons | BUTTON_HANDBRAKE,
        ..Default::default()
    }
}

/// Decides the next tick's input from the world (see the module docs).
pub fn autopilot(world: &mut World) {
    let Some(slot) = world.get_resource::<AutopilotSlot>().cloned() else {
        return;
    };
    let mut ap = slot.0.lock().expect("autopilot").clone();
    let mut f = decide(world, &mut ap);
    // Pushing into something: back out for a second and a half, steering
    // the other way, then try again.
    let speed = mission::player_vehicle(world).map_or(0.0, |v| {
        let root = world.resource::<Vehicles>().0[v].assembly.root;
        world
            .resource::<Physics>()
            .world
            .body_state(root)
            .lin_vel
            .length()
    });
    let home = world
        .get_resource::<Possession>()
        .is_none_or(|p| p.host == p.home);
    if ap.backing > 0 {
        ap.backing -= 1;
        f = InputFrame {
            throttle: InputFrame::axis(-0.8),
            steer: InputFrame::axis(-f.steer_f32().signum()),
            ..Default::default()
        };
    } else if home && f.throttle > 20 && speed < 0.3 {
        ap.stuck += 1;
        if ap.stuck > 120 {
            ap.stuck = 0;
            ap.backing = 180;
        }
    } else {
        ap.stuck = 0;
    }
    ap.next = f;
    *slot.0.lock().expect("autopilot") = ap;
}

fn decide(world: &mut World, ap: &mut Autopilot) -> InputFrame {
    let run = world.resource::<MissionRun>().clone();
    if run.cutscene.is_some() || run.complete || !run.beat_started {
        return hold(0);
    }
    let Some(o) = run.objective_def() else {
        return hold(0);
    };
    let origin = *world.resource::<WorldOrigin>();
    let p = world.resource::<Physics>();
    let Some(v) = mission::player_vehicle(world) else {
        return hold(0);
    };
    let root = world.resource::<Vehicles>().0[v].assembly.root;
    let s = p.world.body_state(root);
    let (pos, fwd, vel) = (s.pos, s.rot * Vec3::NEG_Z, s.lin_vel);
    let area = |id: &str| run.areas[id].local(&origin);
    let poss = world.resource::<Possession>().clone();
    // In a machine or in the crane (a vehicle, so it becomes the home).
    let in_crane = crane::is_crane(world, poss.host);
    let in_machine = poss.host != poss.home || in_crane;
    let obs = obstacles(world);
    let go = |target: Vec3, cruise: f32, stop: bool| {
        let wp = around(pos, target, &obs);
        drive(pos, fwd, vel, wp, cruise, stop && wp == target)
    };
    match &o.kind {
        ObjectiveKind::DriveDistance(_) => {
            // Along the town street that runs closest to the settlement road.
            let spawn = area("spawn");
            let to = area("site") - spawn;
            let axis = if to.x.abs() > to.z.abs() {
                Vec3::new(to.x.signum(), 0.0, 0.0)
            } else {
                Vec3::new(0.0, 0.0, to.z.signum())
            };
            go(spawn + axis * 70.0, 7.0, false)
        }
        ObjectiveKind::Scavenge(_) | ObjectiveKind::Craft(_)
            if run.action.verb.is_none()
                && !matches!(&o.kind, ObjectiveKind::Craft(r)
                    if world.resource::<craft::CraftQueue>().jobs.iter().any(|j| &j.recipe == r)) =>
        {
            scavenge_nearest(world, ap, pos, fwd, vel, &obs)
        }
        ObjectiveKind::Craft(_) | ObjectiveKind::EquipPart(..) => {
            if run.action.verb.is_some() && !run.action.needs_release {
                hold(BUTTON_INTERACT)
            } else {
                hold(0)
            }
        }
        ObjectiveKind::ReachArea(a) if a == "loading_bay" => {
            park_in_bay(ap, &run, &origin, pos, fwd, vel, &obs)
        }
        ObjectiveKind::ReachArea(_) => road(ap, &run, &origin, pos, fwd, vel, &obs),
        ObjectiveKind::Possess(_) if !in_machine => {
            // Lined up on the bay's centre first: the crane's reach is
            // measured from it. Turning round on the way in can cross the
            // bay sideways, which already meets ReachArea.
            if ap.leg < 5 {
                return park_in_bay(ap, &run, &origin, pos, fwd, vel, &obs);
            }
            if vel.length() > 0.2 {
                hold(0)
            } else {
                hold(BUTTON_POSSESS)
            }
        }
        ObjectiveKind::Possess(_) => hold(0),
        ObjectiveKind::Load(tag) => {
            if !in_crane {
                // Back in the truck: get into the crane again.
                ap.crane_stage = 0;
                ap.crane_ticks = 0;
                return if poss.needs_release {
                    hold(0)
                } else {
                    hold(BUTTON_POSSESS)
                };
            }
            crane_load(world, ap, &run, tag, poss.host)
        }
        ObjectiveKind::Deliver(_, a) => {
            if in_crane {
                // The boom up first, so the hook clears the truck's cab.
                if let Some(rig) = crane::rigs(world)
                    .into_iter()
                    .find(|r| r.entity == poss.host)
                    && crane::angles(world, &rig).1 < BOOM_PARKED
                {
                    return hold(BUTTON_VERB_A);
                }
            }
            if in_machine {
                return if poss.needs_release {
                    hold(0)
                } else {
                    hold(BUTTON_POSSESS)
                };
            }
            go(area(a), 3.5, true)
        }
        _ => hold(0),
    }
}

/// Drives to the nearest salvage node with charges left and holds Interact
/// beside it until the scavenge finishes.
fn scavenge_nearest(
    world: &mut World,
    ap: &mut Autopilot,
    pos: Vec3,
    fwd: Vec3,
    vel: Vec3,
    obs: &[Obstacle],
) -> InputFrame {
    let done = world.resource::<ScavengeStats>().scavenged;
    if done != ap.seen_scavenges {
        ap.seen_scavenges = done;
        ap.released = 0;
    }
    let scav = world.resource::<ScavengeState>().clone();
    if scav.needs_release || ap.released < 10 {
        ap.released += 1;
        return hold(0);
    }
    let run = world.resource::<MissionRun>().clone();
    let wanted = mission::wanted_materials(world, &run);
    let Some(n) = mission::useful_node(world, pos, &wanted) else {
        return hold(0);
    };
    let gap = Vec3::new(n.pos.x - pos.x, 0.0, n.pos.z - pos.z).length() - n.reach;
    let range = crate::items::ScavengeRules::builtin().scavenge_range_m;
    if gap <= range - 1.0 && vel.length() < 0.6 {
        return hold(BUTTON_INTERACT);
    }
    if gap <= range - 1.0 {
        return hold(0);
    }
    // A point on the near side of its footprint, inside the range.
    let dir = Vec3::new(pos.x - n.pos.x, 0.0, pos.z - n.pos.z).normalize_or(Vec3::X);
    let target = n.pos + dir * (n.reach + range * 0.5);
    let wp = around(pos, target, obs);
    drive(pos, fwd, vel, wp, 5.0, wp == target)
}

/// Parks in the loading bay facing its way: out to a point 12 m short of
/// it, then straight in, stopping on its centre (`leg` 4, then 5 when
/// parked). Parked off the mark (more than 1 m out, or turned more than
/// 15° from the bay's way), it goes round again.
#[allow(clippy::too_many_arguments)]
fn park_in_bay(
    ap: &mut Autopilot,
    run: &MissionRun,
    origin: &WorldOrigin,
    pos: Vec3,
    fwd: Vec3,
    vel: Vec3,
    obs: &[Obstacle],
) -> InputFrame {
    let bay = run.areas["loading_bay"];
    let c = bay.local(origin);
    let pre = c - bay.frame.fwd * 12.0;
    let flat_fwd = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or(Vec3::NEG_Z);
    let off = Vec3::new(c.x - pos.x, 0.0, c.z - pos.z);
    if ap.leg >= 5 {
        return hold(0);
    }
    if ap.leg < 4 {
        // Reaching the pre-point facing away from the bay (after backing off
        // something, say) would park with the bay behind: go round through a
        // point further back first, then come in again.
        let round = c - bay.frame.fwd * 26.0;
        if ap.round_bay {
            if Vec3::new(round.x - pos.x, 0.0, round.z - pos.z).length() > 4.0 {
                let wp = around(pos, round, obs);
                return drive(pos, fwd, vel, wp, 5.0, false);
            }
            ap.round_bay = false;
        }
        if Vec3::new(pre.x - pos.x, 0.0, pre.z - pos.z).length() > 2.5 {
            let wp = around(pos, pre, obs);
            return drive(pos, fwd, vel, wp, 5.0, false);
        }
        if flat_fwd.dot(bay.frame.fwd) < 0.5 {
            ap.round_bay = true;
            return drive(pos, fwd, vel, round, 5.0, false);
        }
        ap.leg = 4;
    }
    if off.length() > 0.6 && off.dot(flat_fwd) > 0.0 {
        return drive(pos, fwd, vel, c, 3.0, true);
    }
    if vel.length() > 0.2 {
        return hold(0);
    }
    let lined_up = flat_fwd.dot(bay.frame.fwd) > 0.966 && off.length() < 1.0;
    ap.leg = if lined_up { 5 } else { 0 };
    hold(0)
}

/// The road to the site: the dirt road's start beyond town, the ford, then
/// the site, around any prefab in the way.
#[allow(clippy::too_many_arguments)]
fn road(
    ap: &mut Autopilot,
    run: &MissionRun,
    origin: &WorldOrigin,
    pos: Vec3,
    fwd: Vec3,
    vel: Vec3,
    obs: &[Obstacle],
) -> InputFrame {
    let spawn = run.areas["spawn"].local(origin);
    let site = run.areas["site"].local(origin);
    let ford = run.areas["ford"].local(origin);
    let dir = Vec3::new(site.x - spawn.x, 0.0, site.z - spawn.z).normalize_or(Vec3::NEG_Z);
    let exit = spawn + dir * 175.0;
    let legs = [exit, ford, site];
    while (ap.leg as usize) < legs.len() {
        let t = legs[ap.leg as usize];
        if Vec3::new(t.x - pos.x, 0.0, t.z - pos.z).length() < 12.0 {
            ap.leg += 1;
        } else {
            break;
        }
    }
    let t = legs[(ap.leg as usize).min(legs.len() - 1)];
    // Keep a skirting point until it is reached or passed: re-picking it
    // each tick flips between it and the target as the obstacle comes in
    // and out of the look-ahead, and the truck circles.
    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
    if let Some(sp) = ap.skirt
        && (flat(sp - pos).length() < 6.0 || flat(sp - pos).dot(flat(t - sp)) < 0.0)
    {
        ap.skirt = None;
    }
    let wp = ap.skirt.unwrap_or_else(|| around(pos, t, obs));
    if wp != t {
        ap.skirt = Some(wp);
    }
    let near_ford = Vec3::new(ford.x - pos.x, 0.0, ford.z - pos.z).length() < 40.0;
    let cruise = if near_ford { 7.0 } else { 14.0 };
    drive(pos, fwd, vel, wp, cruise, ap.leg >= 2 && wp == t)
}

/// The boom angle the autopilot leaves the crane at, rad: the hook well
/// clear of the truck.
const BOOM_PARKED: f32 = 0.85;

/// Slew and luff buttons that bring the crane's magnet over `target`: slew
/// to its bearing from the slew axis, luff to its radius (or to `luff` if
/// given). The errors are taken against the crane's smooth target angles,
/// not the boom's actual ones (which a swinging load shakes), and a button
/// is let go early enough for the ramp to stop the target on the mark.
/// Returns the buttons, the slew error and the magnet face's horizontal miss.
fn aim(world: &World, rig: &crane::Rig, target: Vec3, luff: Option<f32>) -> (u32, f32, f32) {
    let rules = crane::CraneRules::builtin();
    let (slew_now, luff_now) = crane::angles(world, rig);
    let m = world.resource::<crane::Magnets>();
    let (slew_t, luff_t) = m
        .targets
        .get(&rig.entity)
        .copied()
        .unwrap_or((slew_now, luff_now));
    let (slew_w, luff_w) = m.rates.get(&rig.entity).copied().unwrap_or_default();
    let (tip, _) = crane::rope_ends(world, rig);
    let (face, _) = crane::magnet_face(world, rig);
    let p = &world.resource::<Physics>().world;
    let f = p.body_state(rig.frame).rot;
    let axis = p.body_state(rig.turntable).pos;
    let pivot = p.body_state(rig.boom).pos;
    let local = |v: Vec3| f.inverse() * v;
    let flat = |v: Vec3| {
        let l = local(v);
        Vec3::new(l.x, 0.0, l.z)
    };
    // +1 or −1 to move towards an error `e`, 0 when on the mark or when the
    // rate `w` already carries it there.
    let toward = |e: f32, w: f32, accel: f32, dead: f32| -> i8 {
        let stop = w * w / (2.0 * accel.max(1e-3));
        if e > dead && !(w > 0.0 && e <= stop) {
            1
        } else if e < -dead && !(w < 0.0 && -e <= stop) {
            -1
        } else {
            0
        }
    };
    let d = flat(target - axis);
    let wrap = |e: f32| e - core::f32::consts::TAU * libm::roundf(e / core::f32::consts::TAU);
    let e = wrap(libm::atan2f(-d.x, -d.z) - slew_now);
    let et = wrap(libm::atan2f(-d.x, -d.z) - slew_t);
    let mut b = match toward(et, slew_w, rules.slew_accel_rad_s2, 0.005) {
        1 => crane::BUTTON_VERB_C,
        -1 => crane::BUTTON_VERB_D,
        _ => 0,
    };
    // The luff for a reach: the tip is `len` from the pivot, which sits
    // `a` out from the slew axis; the boom's pitch is `luff` plus a fixed
    // offset.
    let want = luff.unwrap_or_else(|| {
        let a = flat(pivot - axis).length();
        let arm = local(tip - pivot);
        let len = arm.length().max(1.0);
        let pitch = libm::atan2f(arm.y, Vec3::new(arm.x, 0.0, arm.z).length());
        let c = ((d.length() - a) / len).clamp(-1.0, 1.0);
        libm::acosf(c) - (pitch - luff_now)
    });
    let want = want.clamp(rules.luff_limits.0, rules.luff_limits.1);
    b |= match toward(want - luff_t, luff_w, rules.luff_accel_rad_s2, 0.004) {
        1 => BUTTON_VERB_A,
        -1 => BUTTON_VERB_B,
        _ => 0,
    };
    (b, e, flat(face - target).length())
}

/// The hook's swing: its horizontal speed relative to the crane's frame.
fn swing(world: &World, rig: &crane::Rig) -> f32 {
    let p = &world.resource::<Physics>().world;
    let v = p.body_state(rig.hook).lin_vel - p.body_state(rig.frame).lin_vel;
    Vec3::new(v.x, 0.0, v.z).length()
}

/// In the crane: magnets the crate, lifts it, slews over the bed, swings it
/// out over the bed, drops it when the hook is still, and raises the boom.
fn crane_load(
    world: &mut World,
    ap: &mut Autopilot,
    run: &MissionRun,
    tag: &str,
    host: Entity,
) -> InputFrame {
    let Some(rig) = crane::rigs(world).into_iter().find(|r| r.entity == host) else {
        return hold(0);
    };
    let Some(bed) = mission::bed_centre(world) else {
        return hold(0);
    };
    let Some(item) = run
        .tags
        .get(tag)
        .and_then(|t| t.body)
        .filter(|b| world.resource::<Physics>().world.body_exists(*b))
        .map(|b| world.resource::<Physics>().world.body_state(b).pos)
    else {
        return hold(0);
    };
    let magnets = world.resource::<crane::Magnets>().clone();
    let held = magnets.held.contains_key(&host);
    let released = !magnets.needs_release.get(&host).copied().unwrap_or(false);
    let luff_now = crane::angles(world, &rig).1;
    let calm = swing(world, &rig) < 0.2;
    ap.crane_ticks += 1;
    let next = |ap: &mut Autopilot, stage: u8| {
        ap.crane_stage = stage;
        ap.crane_ticks = 0;
    };
    match ap.crane_stage {
        0 => {
            if held {
                next(ap, 1);
                return hold(0);
            }
            let (b, e, miss) = aim(world, &rig, item, None);
            let over = e.abs() < 0.03 && miss < 0.5 && calm;
            if over && released && crane::magnet_target(world, &rig).is_some() {
                hold(BUTTON_INTERACT)
            } else {
                hold(b)
            }
        }
        1 => {
            if luff_now > 0.5 {
                next(ap, 2);
            }
            hold(BUTTON_VERB_A)
        }
        2 => {
            let (b, e, _) = aim(world, &rig, bed, Some(0.55));
            if e.abs() < 0.03 && calm {
                next(ap, 3);
            }
            hold(b)
        }
        3 => {
            let (b, e, miss) = aim(world, &rig, bed, None);
            if e.abs() < 0.03 && miss < 0.3 && calm {
                if ap.crane_ticks > 30 {
                    next(ap, 4);
                }
            } else {
                ap.crane_ticks = 0;
            }
            hold(b)
        }
        4 => {
            if !held {
                next(ap, 5);
                return hold(0);
            }
            hold(BUTTON_INTERACT)
        }
        _ => {
            // Missed the bed: the crate is still loose after 8 s, so pick
            // it up again.
            if ap.crane_ticks > 480 {
                next(ap, 0);
            }
            if luff_now < BOOM_PARKED {
                hold(BUTTON_VERB_A)
            } else {
                hold(0)
            }
        }
    }
}

/// `m1.first_host`: Mission 1 to play.
#[derive(Default)]
pub struct FirstHost {
    slot: AutopilotSlot,
}

/// `test.m1.autoplay`: Mission 1 driven start to finish by the autopilot.
#[derive(Default)]
pub struct M1Autoplay {
    slot: AutopilotSlot,
}

/// Ticks `test.m1.autoplay` runs: the mission completes before this (the
/// acceptance test checks it).
pub const AUTOPLAY_TICKS: u32 = 13_200;

fn steps_with_autopilot(seed: u64, slot: &AutopilotSlot) -> MissionBuild {
    MissionBuild {
        autopilot: Some(slot.clone()),
        ..MissionBuild::new(seed, mission::get(MISSION).expect("embedded mission"))
    }
}

fn next(slot: &AutopilotSlot) -> Vec<InputFrame> {
    vec![slot.0.lock().expect("autopilot").next]
}

/// What Mission 1 can spawn (FATE-132): the mission's vehicles, the loaner,
/// and the camp's garage bay and parts shelf once the camp is built.
pub fn m1_models() -> super::SceneModels {
    super::SceneModels {
        missions: vec!["m1_first_host"],
        loaner: true,
        structures: vec!["structure.garage_bay", "structure.parts_shelf"],
        ..Default::default()
    }
}

impl Scenario for FirstHost {
    fn id(&self) -> &'static str {
        "m1.first_host"
    }
    fn models(&self) -> Option<super::SceneModels> {
        Some(m1_models())
    }
    fn view(&self) -> super::SceneView {
        // The mission shows plain ground, not the collider debug tint.
        super::SceneView {
            plain_ground: true,
            ..super::SceneView::chase()
        }
    }
    fn description(&self) -> &'static str {
        "Mission 1 \"First Host\" in the Dead Town: play it with --play (FATE-37)"
    }
    fn default_ticks(&self) -> u32 {
        AUTOPLAY_TICKS
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        super::build_whole(app, &mut steps_with_autopilot(seed, &self.slot));
    }
    fn steps(&mut self, seed: u64) -> Option<Box<dyn super::BuildSteps>> {
        Some(Box::new(steps_with_autopilot(seed, &self.slot)))
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        next(&self.slot)
    }
}

impl Scenario for M1Autoplay {
    fn id(&self) -> &'static str {
        "test.m1.autoplay"
    }
    fn models(&self) -> Option<super::SceneModels> {
        Some(m1_models())
    }
    fn view(&self) -> super::SceneView {
        // The mission shows plain ground, not the collider debug tint.
        super::SceneView {
            plain_ground: true,
            ..super::SceneView::chase()
        }
    }
    fn description(&self) -> &'static str {
        "Mission 1 played start to finish by a closed-loop autopilot (FATE-37)"
    }
    fn default_ticks(&self) -> u32 {
        AUTOPLAY_TICKS
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        super::build_whole(app, &mut steps_with_autopilot(seed, &self.slot));
    }
    fn steps(&mut self, seed: u64) -> Option<Box<dyn super::BuildSteps>> {
        Some(Box::new(steps_with_autopilot(seed, &self.slot)))
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        next(&self.slot)
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(FirstHost::default()),
        || Box::new(M1Autoplay::default()),
    ]
}
