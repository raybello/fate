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
//! | Possession | parks in the loading bay, holds Possess, lifts the crate over the bed with the forklift and lowers it |
//! | Deliver | holds Possess to return, drives gently to the camp pad |

use std::sync::{Arc, Mutex};

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedPostUpdate, InputFrame, Tick, Vec2, Vec3, WorldOrigin};
use fate_sim::PhysicsWorld;
use fate_world::WorldData;
use fate_world::worldgen::Generator;

use super::Scenario;
use crate::items::Inventory;
use crate::mission::{self, Anchors, MissionRun, ObjectiveKind};
use crate::physics::{self, Physics};
use crate::possess::{self, BUTTON_POSSESS, BUTTON_VERB_A, BUTTON_VERB_B, Machine, Possession};
use crate::scavenge::{self, BUTTON_INTERACT, Player, ScavengeState, ScavengeStats};
use crate::terrain::{self, Terrain};
use crate::vehicle::{self, BUTTON_HANDBRAKE, DriverInput, Vehicles};
use crate::{craft, garage, origin};

/// The mission both scenes run.
pub const MISSION: &str = "m1_first_host";

/// Wrecks closer than this to the spawn are left out, so the pickup never
/// starts inside one, m.
const SPAWN_CLEAR_M: f32 = 8.0;

/// An obstacle the autopilot steers around: centre (local) and radius.
#[derive(Clone, Copy, Debug)]
struct Obstacle {
    at: Vec3,
    r: f32,
}

/// Builds Mission 1 into `app` for world `seed`: the generated terrain, the
/// Dead Town's prefabs, the starting pickup, possession and the mission.
pub fn build(app: &mut App, seed: u64) {
    let g = Generator::new(seed);
    let def = mission::get(MISSION).expect("embedded mission");
    physics::install(app);
    origin::install(app);
    terrain::install(app, Terrain::new(WorldData::new(seed, Box::new(g.clone()))));
    vehicle::install(app);
    scavenge::install(app, Inventory::default());
    craft::install(app);
    crate::stats::install(app);

    let wo = *app.world.resource::<WorldOrigin>();
    let spawn = wo.to_local(g.spawn());
    let mut gas = g.spawn();
    for pl in g.placements() {
        if pl.prefab_id == "gas_station" {
            gas = pl.pos;
        }
        let at = wo.to_local(pl.pos);
        if pl.prefab_id.starts_with("wreck")
            && Vec3::new(at.x - spawn.x, 0.0, at.z - spawn.z).length() < SPAWN_CLEAR_M
        {
            continue;
        }
        if let Some(p) = fate_world::prefab::get(&pl.prefab_id) {
            scavenge::spawn_prefab(app, p, at, pl.rot, pl.seed);
        }
    }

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

    let vdef = mission::start_vehicle(def).expect("starting vehicle");
    let at = mission::start_pose(&areas[&def.start.area], &wo);
    let e = vehicle::spawn_vehicle(app, &vdef, garage::library(), at).expect("assemble the pickup");
    app.world
        .entity_mut(e)
        .insert((DriverInput(0), garage::Loadout(vdef)));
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
    });
    mission::install(app, def, &anchors);
    terrain::prime(app);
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
    /// Forklift stage: 0 lift, 1 drive, 2 lower, 3 back off.
    fork_stage: u8,
    /// Ticks in the current forklift stage.
    fork_ticks: u32,
    /// Route progress on the road: 0 town exit, 1 ford, 2 site, 3 arrived.
    leg: u8,
    /// Ticks pushing on throttle without moving.
    stuck: u32,
    /// Ticks left backing out after getting stuck.
    backing: u32,
}

/// The shared slot between the scenario (which hands out inputs) and the
/// observing system (which decides them).
#[derive(Resource, Clone, Default)]
pub struct AutopilotSlot(pub Arc<Mutex<Autopilot>>);

fn yaw_err(fwd: Vec3, to: Vec3) -> f32 {
    let right = Vec3::new(-fwd.z, 0.0, fwd.x);
    libm::atan2f(to.dot(right), to.dot(fwd))
}

/// Steers and drives towards `target` at up to `cruise` m/s, slowing to stop
/// at it.
fn drive(pos: Vec3, fwd: Vec3, vel: Vec3, target: Vec3, cruise: f32, stop: bool) -> InputFrame {
    let to = Vec3::new(target.x - pos.x, 0.0, target.z - pos.z);
    let d = to.length();
    let ang = yaw_err(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or(Vec3::NEG_Z), to);
    let speed = vel.dot(fwd);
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

fn hold(buttons: u32) -> InputFrame {
    InputFrame {
        brake: 255,
        buttons: buttons | BUTTON_HANDBRAKE,
        ..Default::default()
    }
}

/// Picks a point that skirts the first obstacle between `pos` and `target`.
fn around(pos: Vec3, target: Vec3, obstacles: &[Obstacle]) -> Vec3 {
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

fn obstacles(world: &mut World) -> Vec<Obstacle> {
    let mut q = world.query::<(&crate::physics::BodyShapes, &fate_core::Transform)>();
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
    let in_machine = poss.host != poss.home;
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
            let bay = run.areas[a.as_str()];
            let pre = bay.local(&origin) - bay.frame.fwd * 12.0;
            let to_pre = Vec3::new(pre.x - pos.x, 0.0, pre.z - pos.z).length();
            if ap.leg < 4 && to_pre > 2.5 {
                go(pre, 5.0, false)
            } else {
                ap.leg = 4;
                drive(pos, fwd, vel, bay.local(&origin), 3.0, true)
            }
        }
        ObjectiveKind::ReachArea(_) => road(ap, &run, &origin, pos, fwd, vel, &obs),
        ObjectiveKind::Possess(_) => {
            // Stop on the bay's centre first: the forklift's lane is lined
            // up with it.
            let bay = area("loading_bay");
            let off = Vec3::new(bay.x - pos.x, 0.0, bay.z - pos.z);
            if ap.leg < 5 && off.length() > 0.6 && off.dot(fwd) > 0.0 {
                drive(pos, fwd, vel, bay, 1.5, true)
            } else if vel.length() > 0.2 {
                ap.leg = 5;
                hold(0)
            } else {
                ap.leg = 5;
                hold(BUTTON_POSSESS)
            }
        }
        ObjectiveKind::Load(tag) => {
            if !in_machine {
                // Timed out of the forklift: get back in once it cools down.
                ap.fork_stage = 0;
                ap.fork_ticks = 0;
                return if poss.needs_release {
                    hold(0)
                } else {
                    hold(BUTTON_POSSESS)
                };
            }
            forklift(world, ap, &run, tag)
        }
        ObjectiveKind::Deliver(_, a) => {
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
    let wp = around(pos, t, obs);
    let near_ford = Vec3::new(ford.x - pos.x, 0.0, ford.z - pos.z).length() < 40.0;
    let cruise = if near_ford { 7.0 } else { 14.0 };
    drive(pos, fwd, vel, wp, cruise, ap.leg >= 2 && wp == t)
}

/// Lifts the crate, drives it over the bed, lowers it and backs off.
fn forklift(world: &mut World, ap: &mut Autopilot, run: &MissionRun, _tag: &str) -> InputFrame {
    let host = world.resource::<Possession>().host;
    let Some(Machine::Forklift { base, fork_h, .. }) = world.get::<Machine>(host).cloned() else {
        return hold(0);
    };
    let Some(bed) = mission::bed_centre(world) else {
        return hold(0);
    };
    let crate_pos = run
        .tags
        .get("crate")
        .and_then(|t| t.body)
        .map(|b| world.resource::<Physics>().world.body_state(b).pos);
    // The crate fell off: put it back on the forks (hold Interact) and
    // start the lift again.
    if run.action.verb.as_deref() == Some("reload") {
        ap.fork_stage = 0;
        ap.fork_ticks = 0;
        return if run.action.needs_release {
            InputFrame::default()
        } else {
            InputFrame {
                buttons: BUTTON_INTERACT,
                ..Default::default()
            }
        };
    }
    let b = world.resource::<Physics>().world.body_state(base);
    let fwd = b.rot * Vec3::NEG_Z;
    ap.fork_ticks += 1;
    let idle = InputFrame::default();
    match ap.fork_stage {
        0 => {
            if fork_h >= 1.65 {
                ap.fork_stage = 1;
                ap.fork_ticks = 0;
            }
            InputFrame {
                buttons: BUTTON_VERB_A,
                ..idle
            }
        }
        1 => {
            let c = crate_pos.unwrap_or(b.pos);
            let to = Vec3::new(bed.x - c.x, 0.0, bed.z - c.z);
            let along = to.dot(fwd);
            if along < 0.05 || to.length() < 0.12 {
                ap.fork_stage = 2;
                ap.fork_ticks = 0;
                return idle;
            }
            // Nearly straight: turning under load slides the crate off the
            // forks, and the bed is long enough to take some offset. Only a
            // lateral miss of more than half a metre is corrected, gently.
            let right = Vec3::new(-fwd.z, 0.0, fwd.x);
            let lateral = to.dot(right);
            let steer = if lateral.abs() > 0.5 {
                (lateral * 0.08).clamp(-0.1, 0.1)
            } else {
                0.0
            };
            InputFrame {
                throttle: InputFrame::axis((along * 0.5).clamp(0.12, 0.3)),
                steer: InputFrame::axis(steer),
                ..idle
            }
        }
        2 => {
            if fork_h <= possess::forklift::FORK_RANGE.0 + 0.3 {
                ap.fork_stage = 3;
                ap.fork_ticks = 0;
            }
            InputFrame {
                buttons: BUTTON_VERB_B,
                ..idle
            }
        }
        _ => {
            if ap.fork_ticks < 120 {
                InputFrame {
                    throttle: InputFrame::axis(-0.4),
                    ..idle
                }
            } else {
                idle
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
pub const AUTOPLAY_TICKS: u32 = 12_600;

fn build_with_autopilot(app: &mut App, seed: u64, slot: &AutopilotSlot) {
    build(app, seed);
    app.world.insert_resource(slot.clone());
    app.fixed.add_systems(autopilot.in_set(FixedPostUpdate));
}

fn next(slot: &AutopilotSlot) -> Vec<InputFrame> {
    vec![slot.0.lock().expect("autopilot").next]
}

impl Scenario for FirstHost {
    fn id(&self) -> &'static str {
        "m1.first_host"
    }
    fn description(&self) -> &'static str {
        "Mission 1 \"First Host\" in the Dead Town: play it with --play (FATE-37)"
    }
    fn default_ticks(&self) -> u32 {
        AUTOPLAY_TICKS
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        build_with_autopilot(app, seed, &self.slot);
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        next(&self.slot)
    }
}

impl Scenario for M1Autoplay {
    fn id(&self) -> &'static str {
        "test.m1.autoplay"
    }
    fn description(&self) -> &'static str {
        "Mission 1 played start to finish by a closed-loop autopilot (FATE-37)"
    }
    fn default_ticks(&self) -> u32 {
        AUTOPLAY_TICKS
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        build_with_autopilot(app, seed, &self.slot);
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        next(&self.slot)
    }
}
