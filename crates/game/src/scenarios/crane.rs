//! `test.crane` (FATE-125): the K-51 mobile crane on flat ground, with a
//! crate under its magnet.
//!
//! | Ticks | Input |
//! | --- | --- |
//! | 0–179 | settle, brakes on |
//! | 180–239 | slew left (3): the hook starts to swing |
//! | 300–359 | slew right (4), back to the start (each ramps up and down over 1 s) |
//! | 360–899 | hold still: the pendulum swings freely |
//! | 900 | press E: the crate under the magnet sticks to it |
//! | 960–1259 | raise the boom (1) |
//! | 1300–1659 | slew right (4) |
//! | 1700–2219 | drive forward at half throttle with the crate on |
//! | 2300–2359 | hold E: the crate drops |
//!
//! [`CraneProbe`] records the hook, the crate, the rig angles and the magnet
//! events; the assertions are in `crates/game/tests/crane.rs`.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{BodyHandle, Isometry, PhysicsWorld};

use super::Scenario;
use super::pickup_tests::fixed_box;
use crate::crane::{self, BUTTON_VERB_C, BUTTON_VERB_D, MagnetEvent, MagnetEvents};
use crate::physics::{self, Physics};
use crate::possess::BUTTON_VERB_A;
use crate::scavenge::BUTTON_INTERACT;
use crate::vehicle::{self, BUTTON_HANDBRAKE, DriverInput};
use crate::{content, garage};

/// The crane's vehicle id.
pub const CRANE: &str = "vehicle.crane_k51";

/// What the run recorded, every tick.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct CraneProbe {
    /// The hook body's position.
    pub hook: Vec<Vec3>,
    /// The hook's down axis (its tilt is the swing; a spin about the
    /// vertical leaves it alone).
    pub hook_down: Vec<Vec3>,
    /// The rope's top (boom tip).
    pub tip: Vec<Vec3>,
    /// The crate's position.
    pub crate_pos: Vec<Vec3>,
    /// The frame's position.
    pub frame: Vec<Vec3>,
    /// The frame's up axis y (1 upright).
    pub frame_up: Vec<f32>,
    /// Slew and luff angles, rad.
    pub angles: Vec<(f32, f32)>,
    /// Magnet events with their tick.
    pub events: Vec<(u32, MagnetEvent)>,
}

#[derive(Resource)]
struct CrateBody(BodyHandle);

fn probe(world: &mut World) {
    let t = world.resource::<Tick>().0;
    let Some(rig) = crane::rigs(world).first().copied() else {
        return;
    };
    let (tip, _) = crane::rope_ends(world, &rig);
    let angles = crane::angles(world, &rig);
    let cb = world.resource::<CrateBody>().0;
    let (hook, down, crate_pos, frame, up) = {
        let p = &world.resource::<Physics>().world;
        let f = p.body_state(rig.frame);
        let h = p.body_state(rig.hook);
        (
            h.pos,
            h.rot * Vec3::NEG_Y,
            p.body_state(cb).pos,
            f.pos,
            (f.rot * Vec3::Y).y,
        )
    };
    let ev: Vec<MagnetEvent> = world.resource::<MagnetEvents>().events.clone();
    let mut pr = world.resource_mut::<CraneProbe>();
    pr.hook.push(hook);
    pr.hook_down.push(down);
    pr.tip.push(tip);
    pr.crate_pos.push(crate_pos);
    pr.frame.push(frame);
    pr.frame_up.push(up);
    pr.angles.push(angles);
    for e in ev {
        pr.events.push((t, e));
    }
}

/// Builds the crane on flat ground at the origin, facing −Z, with a crate
/// under where its magnet hangs. Returns the crane entity.
pub fn build_crane(app: &mut App) -> Entity {
    let def = content::vehicle(CRANE).expect("crane data");
    let e = vehicle::spawn_vehicle(
        app,
        &def,
        garage::library(),
        Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
    )
    .expect("assemble the crane");
    app.world.entity_mut(e).insert(DriverInput(0));
    crane::install(app);
    e
}

/// `test.crane`.
#[derive(Default)]
pub struct TestCrane;

impl Scenario for TestCrane {
    fn id(&self) -> &'static str {
        "test.crane"
    }
    fn description(&self) -> &'static str {
        "the mobile crane: pendulum, slew, luff, magnet a crate, drive with it, drop it (FATE-125)"
    }
    fn default_ticks(&self) -> u32 {
        2500
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(80.0, 0.5, 120.0),
            Vec3::new(0.0, -0.5, -40.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        build_crane(app);
        // Let the crane settle on its springs before placing the crate under
        // the hook (the hook hangs off the boom tip, about 6.8 m ahead).
        app.world.init_resource::<CurrentInputs>();
        app.world.init_resource::<CraneProbe>();
        let rig = crane::rigs(&app.world)[0];
        let (face, _) = crane::magnet_face(&app.world, &rig);
        let (body, _) = crate::possess::spawn_crate(
            app,
            // Low enough (0.3 m) that the magnet face (about 0.45 m up)
            // swings clear of it.
            Vec3::new(face.x, 0.15, face.z),
            Vec3::new(0.3, 0.15, 0.3),
            120.0,
        );
        app.world.insert_resource(CrateBody(body));
        app.fixed
            .add_systems(probe.in_set(crate::physics::PostStep::Observe).in_set(FixedUpdate));
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        let held = |buttons: u32| InputFrame {
            brake: 255,
            buttons: buttons | BUTTON_HANDBRAKE,
            ..Default::default()
        };
        vec![match t {
            180..240 => held(BUTTON_VERB_C),
            300..360 => held(BUTTON_VERB_D),
            900..903 => held(BUTTON_INTERACT),
            960..1260 => held(BUTTON_VERB_A),
            1300..1660 => held(BUTTON_VERB_D),
            1700..2220 => InputFrame {
                throttle: InputFrame::axis(0.5),
                ..Default::default()
            },
            2300..2360 => held(BUTTON_INTERACT),
            _ => held(0),
        }]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(TestCrane),
    ]
}
