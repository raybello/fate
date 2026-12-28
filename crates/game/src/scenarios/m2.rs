//! Mission 2 scenes (FATE-52): `m2.running_water`, Mission 2 "Running
//! Water" on the solo map after Mission 1 (its unlocks in place, the camp's
//! builds standing), and `test.m2.autoplay`, the same mission played start
//! to finish by a closed-loop autopilot:
//!
//! 1. skip the intro, drive behind the excavator and possess it;
//! 2. dig the channel with dig strokes (lower, stroke, raise, advance) until
//!    `DigChannel` completes, then recall to the pickup;
//! 3. drive down the road to the depot at the gas station, crawl through the
//!    six pipe pickups, and drive back to the pump yard by the ford, where
//!    stopping unloads them (`Haul`);
//! 4. possess pump A from the pickup and switch it on, possess pump B from A
//!    and switch it on, and wait out the 90 s hold (`Hold`);
//! 5. skip the outro.

use std::sync::{Arc, Mutex};

use bevy_ecs::prelude::*;
use fate_core::{App, FixedPostUpdate, InputFrame, Quat, Tick, Vec3, WorldOrigin};
use fate_sim::PhysicsWorld;

use super::Scenario;
use super::first_host::{build_mission, drive, hold};
use crate::excavator::Excavator;
use crate::mission::{self, MissionRun};
use crate::physics::Physics;
use crate::possess::{BUTTON_POSSESS, BUTTON_VERB_A, BUTTON_VERB_B, Possession};
use crate::scavenge::BUTTON_INTERACT;
use crate::vehicle::Vehicles;

/// Mission 2's id.
pub const M2: &str = "m2_running_water";
/// Ticks `test.m2.autoplay` runs: the mission completes before this (at
/// tick 19,376 with seed 1).
pub const M2_AUTOPLAY_TICKS: u32 = 21_000;

/// Mission 1's profile unlocks, in place when Mission 2 starts.
const AFTER_M1: [&str; 4] = ["camp", "workbench", "possession", "m1_complete"];

/// Builds Mission 2 on the solo map for world `seed`.
pub fn build_m2(app: &mut App, seed: u64) {
    build_mission(app, seed, mission::get(M2).expect("embedded mission 2"));
    crate::excavator::install(app);
    crate::pump::install(app);
    crate::ai::install(app);
    app.world
        .resource_mut::<MissionRun>()
        .unlocks
        .extend(AFTER_M1.iter().map(|s| (*s).to_string()));
    crate::settlement::spawn_structures(&mut app.world);
}

/// `m2.running_water`.
#[derive(Default)]
pub struct RunningWater;

impl Scenario for RunningWater {
    fn id(&self) -> &'static str {
        "m2.running_water"
    }
    fn description(&self) -> &'static str {
        "Mission 2 \"Running Water\" from the camp, after Mission 1: play it with --play (FATE-52)"
    }
    fn view(&self) -> super::SceneView {
        super::SceneView {
            plain_ground: true,
            ..super::SceneView::chase()
        }
    }
    fn default_ticks(&self) -> u32 {
        M2_AUTOPLAY_TICKS
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        build_m2(app, seed);
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame::default()]
    }
}

/// The autopilot's stage.
#[derive(Clone, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    ToExcavator,
    Possess,
    Lower,
    Dig,
    Raise,
    Advance(Vec3),
    Recall,
    Road(usize),
    Yard,
    PumpA,
    SwitchA(u32),
    PumpB,
    SwitchB(u32),
    Wait,
}

/// The autopilot's memory.
#[derive(Clone, Debug, Default)]
pub struct M2Pilot {
    /// The input for the next tick.
    pub next: InputFrame,
    stage: Stage,
    /// The road from the camp to the depot and back to the pump yard, in
    /// world positions (the floating origin moves under a long drive).
    route: Vec<(fate_core::WorldPos, f32, bool)>,
}

impl M2Pilot {
    /// The stage, for traces.
    pub fn stage(&self) -> String {
        format!("{:?}", self.stage)
    }
}

/// Shared between the scenario (which hands out inputs) and the system
/// (which decides them).
#[derive(Resource, Clone, Default)]
pub struct M2PilotSlot(pub Arc<Mutex<M2Pilot>>);

/// Dig-stroke boom angles, rad, and the drive between strokes, m (as
/// `test.excavator`).
const DIG_BOOM: f32 = 8.0 * std::f32::consts::PI / 180.0;
const RAISE_BOOM: f32 = 25.0 * std::f32::consts::PI / 180.0;
const ADVANCE_M: f32 = 1.6;

fn area(world: &World, run: &MissionRun, id: &str) -> Vec3 {
    run.areas[id].local(world.resource::<WorldOrigin>())
}

fn press(buttons: u32) -> InputFrame {
    InputFrame {
        buttons,
        ..Default::default()
    }
}

/// The road from the camp to the depot (by the town end) and back to the
/// pump yard (by the ford): points along the straight settlement road, as
/// world positions.
fn plan_route(world: &World, run: &MissionRun) -> Vec<(fate_core::WorldPos, f32, bool)> {
    let origin = *world.resource::<WorldOrigin>();
    let camp = area(world, run, "camp_pad");
    let depot = area(world, run, "depot");
    let yard = area(world, run, "pump_yard");
    let mut out = Vec::new();
    let leg = |out: &mut Vec<(Vec3, f32, bool)>, a: Vec3, b: Vec3, cruise: f32| {
        let n = ((b - a).length() / 60.0).ceil().max(1.0) as usize;
        for k in 1..n {
            out.push((a + (b - a) * (k as f32 / n as f32), cruise, false));
        }
    };
    leg(&mut out, camp, depot, 14.0);
    // Crawl through the pipes: from 15 m before the row to 15 m past it.
    let dir = (depot - camp).normalize_or(Vec3::NEG_Z);
    out.push((depot - dir * 15.0, 6.0, false));
    out.push((depot + dir * 15.0, 4.0, false));
    leg(&mut out, depot + dir * 15.0, yard, 14.0);
    out.push((yard, 8.0, true));
    out.into_iter()
        .map(|(p, c, s)| (origin.to_world(p), c, s))
        .collect()
}

/// Decides the next tick's input from the world (see the module docs).
pub fn m2_autopilot(world: &mut World) {
    let Some(slot) = world.get_resource::<M2PilotSlot>().cloned() else {
        return;
    };
    let mut ap = slot.0.lock().expect("m2 pilot");
    let next = decide(world, &mut ap);
    ap.next = next;
}

fn decide(world: &mut World, ap: &mut M2Pilot) -> InputFrame {
    let run = world.resource::<MissionRun>();
    if run.complete && run.cutscene.is_none() {
        return hold(0);
    }
    // Cutscenes: hold Interact to skip.
    if run.cutscene.is_some() {
        return hold(BUTTON_INTERACT);
    }
    let beat = run.def.beats.get(run.beat).map(|b| b.id.clone()).unwrap_or_default();
    let tag = |t: &str| run.tags.get(t).map(|x| x.entity);
    let (excavator, pump_a, pump_b) = (tag("excavator"), tag("pump_a"), tag("pump_b"));
    if ap.route.is_empty() {
        ap.route = plan_route(world, run);
    }
    let p = world.resource::<Possession>().clone();
    let v = mission::player_vehicle(world);
    let frame = v.map(|v| world.resource::<Vehicles>().0[v].assembly.root);
    let st = frame.map(|f| world.resource::<Physics>().world.body_state(f));
    let car = |target: Vec3, cruise: f32, stop: bool| match st {
        Some(s) => drive(s.pos, s.rot * Vec3::NEG_Z, s.lin_vel, target, cruise, stop),
        None => hold(0),
    };
    // A beat change moves the plan on.
    match (beat.as_str(), &ap.stage) {
        ("pipes", Stage::ToExcavator | Stage::Possess | Stage::Lower | Stage::Dig | Stage::Raise | Stage::Advance(_)) => {
            ap.stage = Stage::Recall;
        }
        ("pumps", Stage::Road(_)) => ap.stage = Stage::Yard,
        _ => {}
    }
    match ap.stage.clone() {
        Stage::ToExcavator => {
            let Some(e) = excavator else { return hold(0) };
            let x = world.get::<Excavator>(e).cloned().expect("excavator");
            let ep = world.resource::<Physics>().world.body_state(x.bodies[0]).pos;
            // 9 m behind it.
            let behind = ep + Quat::from_rotation_y(x.yaw) * Vec3::new(0.0, 0.0, 9.0);
            let near = st.is_some_and(|s| Vec3::new(s.pos.x - behind.x, 0.0, s.pos.z - behind.z).length() < 2.5);
            if near && st.is_some_and(|s| s.lin_vel.length() < 0.3) {
                ap.stage = Stage::Possess;
                return hold(0);
            }
            car(behind, 8.0, true)
        }
        Stage::Possess => {
            if excavator.is_some_and(|e| p.host == e) {
                ap.stage = Stage::Lower;
                return press(0);
            }
            hold(BUTTON_POSSESS)
        }
        Stage::Lower | Stage::Dig | Stage::Raise | Stage::Advance(_) => {
            let Some(e) = excavator else { return press(0) };
            let x = world.get::<Excavator>(e).cloned().expect("excavator");
            let pos = world.resource::<Physics>().world.body_state(x.bodies[0]).pos;
            let (stage, f) = match ap.stage.clone() {
                Stage::Lower if x.boom <= DIG_BOOM => (Stage::Dig, press(BUTTON_INTERACT)),
                Stage::Lower => (Stage::Lower, press(BUTTON_VERB_B)),
                Stage::Dig if x.stroke >= 1.0 => (Stage::Raise, press(BUTTON_VERB_A)),
                Stage::Dig => (Stage::Dig, press(BUTTON_INTERACT)),
                Stage::Raise if x.boom >= RAISE_BOOM && x.stroke <= 0.0 => (
                    Stage::Advance(pos),
                    InputFrame {
                        throttle: InputFrame::axis(1.0),
                        ..Default::default()
                    },
                ),
                Stage::Raise => (Stage::Raise, press(if x.boom < RAISE_BOOM { BUTTON_VERB_A } else { 0 })),
                Stage::Advance(from) if (pos - from).length() >= ADVANCE_M => (Stage::Lower, press(BUTTON_VERB_B)),
                s @ Stage::Advance(_) => (
                    s,
                    InputFrame {
                        throttle: InputFrame::axis(1.0),
                        ..Default::default()
                    },
                ),
                s => (s, press(0)),
            };
            ap.stage = stage;
            f
        }
        Stage::Recall => {
            if p.host == p.home {
                ap.stage = Stage::Road(0);
                return hold(0);
            }
            press(BUTTON_POSSESS)
        }
        Stage::Road(i) => {
            let Some(&(at, cruise, stop)) = ap.route.get(i) else {
                ap.stage = Stage::Yard;
                return hold(0);
            };
            let target = world.resource::<WorldOrigin>().to_local(at);
            // Reached when close, or (for a waypoint on the way) once it is
            // behind the truck, so an overshoot never turns it back.
            let reached = st.is_some_and(|s| {
                let to = Vec3::new(target.x - s.pos.x, 0.0, target.z - s.pos.z);
                let close = to.length() < if stop { 3.0 } else { 6.0 };
                let passed = !stop && to.length() < 30.0 && to.dot(s.rot * Vec3::NEG_Z) < 0.0;
                close || passed
            });
            if reached && !stop {
                ap.stage = Stage::Road(i + 1);
            }
            car(target, cruise, stop)
        }
        Stage::Yard => {
            // Stopped in the pump yard: the Haul unloads; the pumps beat
            // spawns the stations.
            if beat == "pumps" && pump_a.is_some() {
                ap.stage = Stage::PumpA;
            }
            hold(0)
        }
        Stage::PumpA => {
            if pump_a.is_some_and(|e| p.host == e) {
                ap.stage = Stage::SwitchA(0);
                return press(0);
            }
            hold(BUTTON_POSSESS)
        }
        Stage::SwitchA(n) => {
            ap.stage = if n >= 30 { Stage::PumpB } else { Stage::SwitchA(n + 1) };
            press(if n < 20 { BUTTON_VERB_A } else { 0 })
        }
        Stage::PumpB => {
            if pump_b.is_some_and(|e| p.host == e) {
                ap.stage = Stage::SwitchB(0);
                return press(0);
            }
            press(BUTTON_POSSESS)
        }
        Stage::SwitchB(n) => {
            ap.stage = if n >= 30 { Stage::Wait } else { Stage::SwitchB(n + 1) };
            press(if n < 20 { BUTTON_VERB_A } else { 0 })
        }
        Stage::Wait => press(0),
    }
}

/// `test.m2.autoplay`.
#[derive(Default)]
pub struct M2Autoplay {
    slot: M2PilotSlot,
}

impl Scenario for M2Autoplay {
    fn id(&self) -> &'static str {
        "test.m2.autoplay"
    }
    fn description(&self) -> &'static str {
        "Mission 2 played start to finish by a closed-loop autopilot (FATE-52)"
    }
    fn view(&self) -> super::SceneView {
        super::SceneView {
            plain_ground: true,
            ..super::SceneView::chase()
        }
    }
    fn default_ticks(&self) -> u32 {
        M2_AUTOPLAY_TICKS
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        build_m2(app, seed);
        app.world.insert_resource(self.slot.clone());
        app.fixed.add_systems(
            m2_autopilot
                .in_set(FixedPostUpdate)
                .before(crate::damage::DamagePost),
        );
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![self.slot.0.lock().expect("m2 pilot").next]
    }
}

/// This module's scenarios, for the registry.
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![|| Box::new(RunningWater), || Box::new(M2Autoplay::default())]
}
