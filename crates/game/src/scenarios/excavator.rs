//! Excavator scenes (FATE-52), on flat voxel ground with the player's
//! pickup as the home vehicle. In both, the alien possesses the excavator
//! from tick 30.
//!
//! **`test.excavator`**: an autopilot digs a 60 m channel straight ahead
//! of the excavator. It lowers the boom, runs a dig stroke, raises the boom
//! and drives 1.6 m forward, over and over, until the channel is dug to its
//! `done_frac` (70 %), then idles. The tracks straddle the ditch.
//!
//! **`test.excavator.swing`**: the pickup is parked broadside 6.5 m to the
//! excavator's right. The autopilot lowers the boom and slews the arm into
//! it. The hydraulic stall stops the arm at the pickup instead of pushing:
//! [`ExcavatorProbe::peak_pickup_mps`] is the pickup's peak speed.
//!
//! **`test.excavator.drive`** (FATE-135): the excavator drives forward,
//! turns on the spot one way and then the other, and backs up, so the
//! treads' belts can be seen running with the track speeds
//! ([`EXCAVATOR_DRIVE`]).

use std::sync::{Arc, Mutex};

use bevy_ecs::prelude::*;
use fate_core::{App, FixedPostUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::{BodyHandle, Isometry, PhysicsWorld};
use fate_world::source::LayeredFlatSource;
use fate_world::{Material, WorldData};

use super::{PICKUP, Scenario};
use crate::channel::Channel;
use crate::crane::BUTTON_VERB_D;
use crate::excavator::{self, Excavator, ExcavatorRules};
use crate::physics::{self, Physics, PhysicsStep};
use crate::possess::{self, BUTTON_POSSESS, BUTTON_VERB_A, BUTTON_VERB_B, Possession};
use crate::scavenge::BUTTON_INTERACT;
use crate::terrain::{self, Terrain};
use crate::vehicle::{self, BUTTON_HANDBRAKE, DriverInput, Vehicles};

/// Ground height, m.
pub const EXCAVATOR_GROUND: f32 = 4.25;
/// The channel's start and end (x, z): 60 m straight ahead, on the line
/// the teeth dig (the boom foot is 0.25 m right of centre).
pub const EXCAVATOR_CHANNEL: [(f32, f32); 2] = [(0.25, -6.5), (0.25, -66.5)];
/// Required channel depth, m.
pub const EXCAVATOR_CHANNEL_DEPTH: f32 = 1.0;
/// Share of the channel that completes it.
pub const EXCAVATOR_CHANNEL_DONE: f32 = 0.7;

/// Which scene.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ExcavatorTestKind {
    /// Dig the channel.
    Dig,
    /// Slew the arm into the parked pickup.
    Swing,
    /// Drive, turn on the spot both ways and back up (FATE-135).
    Drive,
}

/// `test.excavator.drive`'s schedule (FATE-135): from each tick on,
/// (throttle, steer).
pub const EXCAVATOR_DRIVE: [(u32, f32, f32); 5] = [
    (60, 1.0, 0.0),
    (240, 0.0, 1.0),
    (420, 0.0, -1.0),
    (600, -1.0, 0.0),
    (720, 0.0, 0.0),
];

/// The schedule's input at `tick`.
fn drive_input(tick: u32) -> InputFrame {
    let (_, throttle, steer) = EXCAVATOR_DRIVE
        .iter()
        .rev()
        .find(|(from, ..)| tick >= *from)
        .copied()
        .unwrap_or((0, 0.0, 0.0));
    InputFrame {
        throttle: InputFrame::axis(throttle),
        steer: InputFrame::axis(steer),
        ..Default::default()
    }
}

/// What a run recorded.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct ExcavatorProbe {
    /// The channel.
    pub channel: Channel,
    /// Its progress, sampled every second.
    pub progress: f32,
    /// The tick it reached `done_frac`.
    pub done_tick: Option<u32>,
    /// The pickup's frame body.
    pub pickup: BodyHandle,
    /// The pickup's peak speed after it settled (tick 30 on), m/s.
    pub peak_pickup_mps: f32,
    /// The excavator.
    pub excavator: Entity,
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Possess,
    Lower,
    Dig,
    Raise,
    Advance(Vec3),
    Slew,
    Drive,
    Idle,
}

/// The autopilot's state and its next input.
#[derive(Clone, Debug)]
struct Pilot {
    kind: ExcavatorTestKind,
    phase: Phase,
    next: InputFrame,
}

#[derive(Resource, Clone)]
struct PilotSlot(Arc<Mutex<Pilot>>);

/// Boom angle the dig stroke starts at, rad (the teeth then reach about
/// 0.8 m below the ground mid-stroke).
const DIG_BOOM: f32 = 8.0 * std::f32::consts::PI / 180.0;
/// Boom angle to drive at, rad (the teeth clear of the ground).
const RAISE_BOOM: f32 = 25.0 * std::f32::consts::PI / 180.0;
/// Boom angle to slew at, rad.
const SLEW_BOOM: f32 = 12.0 * std::f32::consts::PI / 180.0;
/// Forward drive between strokes, m (a stroke digs about 1.8 m of channel
/// to depth, so the pits join up).
const ADVANCE_M: f32 = 1.6;

fn press(buttons: u32) -> InputFrame {
    InputFrame {
        buttons,
        ..Default::default()
    }
}

fn pilot(world: &mut World) {
    let Some(slot) = world.get_resource::<PilotSlot>().cloned() else {
        return;
    };
    let tick = world.resource::<Tick>().0;
    let e = world.resource::<ExcavatorProbe>().excavator;
    let x = world.get::<Excavator>(e).cloned().expect("excavator");
    let pos = world
        .resource::<Physics>()
        .world
        .body_state(x.bodies[0])
        .pos;
    let ours = world.resource::<Possession>().host == e;
    // The probe.
    let done = {
        let pickup = world.resource::<ExcavatorProbe>().pickup;
        let v = world
            .resource::<Physics>()
            .world
            .body_state(pickup)
            .lin_vel
            .length();
        let progress = if tick.is_multiple_of(60) {
            Some(
                world
                    .resource::<ExcavatorProbe>()
                    .channel
                    .progress(&world.resource::<Terrain>().world),
            )
        } else {
            None
        };
        let mut p = world.resource_mut::<ExcavatorProbe>();
        if tick >= 30 {
            p.peak_pickup_mps = p.peak_pickup_mps.max(v);
        }
        if let Some(f) = progress {
            p.progress = f;
            if f >= p.channel.done_frac && p.done_tick.is_none() {
                p.done_tick = Some(tick);
            }
        }
        p.done_tick.is_some()
    };
    let mut ap = slot.0.lock().expect("pilot");
    let (phase, next) = match ap.phase.clone() {
        Phase::Possess if ours => match ap.kind {
            ExcavatorTestKind::Dig => (Phase::Lower, press(0)),
            ExcavatorTestKind::Swing => (Phase::Slew, press(0)),
            ExcavatorTestKind::Drive => (Phase::Drive, press(0)),
        },
        Phase::Possess => (
            Phase::Possess,
            press(if tick >= 30 { BUTTON_POSSESS } else { 0 }),
        ),
        _ if done => (Phase::Idle, press(0)),
        Phase::Lower if x.boom <= DIG_BOOM => (Phase::Dig, press(BUTTON_INTERACT)),
        Phase::Lower => (Phase::Lower, press(BUTTON_VERB_B)),
        Phase::Dig if x.stroke >= 1.0 => (Phase::Raise, press(BUTTON_VERB_A)),
        Phase::Dig => (Phase::Dig, press(BUTTON_INTERACT)),
        Phase::Raise if x.boom >= RAISE_BOOM && x.stroke <= 0.0 => (
            Phase::Advance(pos),
            InputFrame {
                throttle: InputFrame::axis(1.0),
                ..Default::default()
            },
        ),
        Phase::Raise => (
            Phase::Raise,
            press(if x.boom < RAISE_BOOM {
                BUTTON_VERB_A
            } else {
                0
            }),
        ),
        Phase::Advance(from) if (pos - from).length() >= ADVANCE_M => {
            (Phase::Lower, press(BUTTON_VERB_B))
        }
        Phase::Advance(from) => (
            Phase::Advance(from),
            InputFrame {
                throttle: InputFrame::axis(1.0),
                ..Default::default()
            },
        ),
        // Swing: lower the boom to the pickup's height, then slew into it.
        Phase::Slew if x.boom > SLEW_BOOM => (Phase::Slew, press(BUTTON_VERB_B)),
        Phase::Slew => (Phase::Slew, press(BUTTON_VERB_D)),
        Phase::Drive => (Phase::Drive, drive_input(tick)),
        Phase::Idle => (Phase::Idle, press(0)),
    };
    ap.phase = phase;
    ap.next = next;
}

/// `test.excavator` and `test.excavator.swing`.
pub struct ExcavatorTest {
    kind: ExcavatorTestKind,
    slot: PilotSlot,
}

impl ExcavatorTest {
    /// The scene of `kind`.
    pub fn new(kind: ExcavatorTestKind) -> Self {
        Self {
            kind,
            slot: PilotSlot(Arc::new(Mutex::new(Pilot {
                kind,
                phase: Phase::Possess,
                next: InputFrame::default(),
            }))),
        }
    }
}

impl Scenario for ExcavatorTest {
    fn id(&self) -> &'static str {
        match self.kind {
            ExcavatorTestKind::Dig => "test.excavator",
            ExcavatorTestKind::Swing => "test.excavator.swing",
            ExcavatorTestKind::Drive => "test.excavator.drive",
        }
    }
    fn view(&self) -> super::SceneView {
        // The chase camera on plain ground (no collider debug tint).
        super::SceneView {
            plain_ground: true,
            ..super::SceneView::chase()
        }
    }
    fn description(&self) -> &'static str {
        match self.kind {
            ExcavatorTestKind::Dig => {
                "an autopilot digs a 60 m channel with the excavator until 70 % is dug (FATE-52)"
            }
            ExcavatorTestKind::Swing => {
                "the excavator slews its arm into a parked pickup; the hydraulic stall stops it (FATE-52)"
            }
            ExcavatorTestKind::Drive => {
                "the excavator drives, turns on the spot both ways and backs up: running treads (FATE-135)"
            }
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.kind {
            ExcavatorTestKind::Dig => 10_800,
            ExcavatorTestKind::Swing => 900,
            ExcavatorTestKind::Drive => 780,
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        physics::install(app);
        let world = WorldData::new(
            seed,
            Box::new(LayeredFlatSource {
                height: EXCAVATOR_GROUND,
                top: Material::Dirt,
                top_depth: 0.6,
                below: Material::Rock,
            }),
        );
        let mut tr = Terrain::new(world);
        tr.residency.config.rings = [96.0, 96.0, 96.0];
        tr.residency.config.loads_per_update = 8;
        terrain::install(app, tr);
        vehicle::install(app);
        let def = crate::content::vehicle(PICKUP).expect("embedded vehicle");
        let at = match self.kind {
            ExcavatorTestKind::Dig | ExcavatorTestKind::Drive => {
                Isometry::from_pos(Vec3::new(-7.0, EXCAVATOR_GROUND + 0.02, 5.0))
            }
            ExcavatorTestKind::Swing => Isometry {
                pos: Vec3::new(6.5, EXCAVATOR_GROUND + 0.02, -1.0),
                rot: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            },
        };
        let home =
            vehicle::spawn_vehicle(app, &def, crate::garage::library(), at).expect("the pickup");
        app.world.entity_mut(home).insert(DriverInput(0));
        possess::make_possessable_vehicle(app, home);
        let pickup = app
            .world
            .resource::<Vehicles>()
            .0
            .iter()
            .find(|v| v.entity == home)
            .map(|v| v.assembly.root)
            .expect("spawned");
        app.world
            .resource_mut::<Terrain>()
            .focus
            .push((pickup, false));
        possess::install(app, home);
        excavator::install(app);
        let e = excavator::spawn_in(&mut app.world, Vec3::new(0.0, EXCAVATOR_GROUND, 0.0), 0.0);
        app.world.insert_resource(ExcavatorProbe {
            channel: Channel::along(
                &EXCAVATOR_CHANNEL,
                &|_, _| EXCAVATOR_GROUND,
                EXCAVATOR_CHANNEL_DEPTH,
                EXCAVATOR_CHANNEL_DONE,
            ),
            progress: 0.0,
            done_tick: None,
            pickup,
            peak_pickup_mps: 0.0,
            excavator: e,
        });
        app.world.insert_resource(self.slot.clone());
        app.fixed
            .add_systems(pilot.in_set(FixedPostUpdate).after(PhysicsStep));
        terrain::prime(app);
        let _ = ExcavatorRules::builtin();
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        let mut f = self.slot.0.lock().expect("pilot").next;
        // The home pickup stays parked while the alien is away.
        f.buttons |= BUTTON_HANDBRAKE;
        vec![f]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(ExcavatorTest::new(ExcavatorTestKind::Dig)),
        || Box::new(ExcavatorTest::new(ExcavatorTestKind::Swing)),
        || Box::new(ExcavatorTest::new(ExcavatorTestKind::Drive)),
    ]
}
