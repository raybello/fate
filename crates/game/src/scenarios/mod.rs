//! Scenario registry, shared by `fate-sim-run` and the clients.
//!
//! A scenario builds a world into an [`App`] and scripts its inputs. Scenario
//! code must stay bit-deterministic across platforms: draw randomness only
//! from `fate_core::rng`, and avoid transcendental functions (`sin`, `cos`,
//! `sqrt` of computed values), whose results can differ between libms. Use
//! exact constants for rotations instead.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedPreUpdate, InputFrame, Tick};

// Every `*.rs` file in this folder is a scenario module: the build script
// declares it, re-exports its public items (`pub use module::*`) and adds its
// `scenarios()` to the registry (FATE-134). A new scenario is a new file and
// nothing else.
include!(concat!(env!("OUT_DIR"), "/scenarios.rs"));

/// A runnable scenario.
pub trait Scenario: Send + Sync {
    /// Stable id, for example `smoke.drop`. Recorded in replays.
    fn id(&self) -> &'static str;
    /// One line for `--list`.
    fn description(&self) -> &'static str;
    /// Ticks run when `--ticks` is not given.
    fn default_ticks(&self) -> u32;
    /// Players per input frame.
    fn players(&self) -> u8 {
        1
    }
    /// Builds the world for `seed` into `app`.
    fn build(&mut self, app: &mut App, seed: u64);
    /// Scripted inputs for `tick`, one per player. Only used when not
    /// playing back a replay.
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame>;
    /// How a client frames it (FATE-134: each scenario says so itself, so
    /// the clients keep no per-scene table). By default the orbit camera.
    fn view(&self) -> SceneView {
        SceneView::default()
    }
}

/// How a client frames a scenario.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct SceneView {
    /// Follow the first dynamic body with the chase camera (else orbit).
    pub chase: bool,
    /// Chase camera distance behind, m (the client's default when `None`).
    pub chase_distance: Option<f32>,
    /// Chase camera height, m.
    pub chase_height: Option<f32>,
    /// Chase camera offset to the right, m.
    pub chase_side: Option<f32>,
    /// The orbit camera's start, when not the client's default.
    pub orbit: Option<OrbitView>,
    /// Plain ground: no debug tint on terrain colliders (the mission map).
    pub plain_ground: bool,
}

impl SceneView {
    /// The chase camera at its default offset.
    pub fn chase() -> Self {
        Self {
            chase: true,
            ..Self::default()
        }
    }

    /// The chase camera at `distance` behind, `height` up and `side` right.
    pub fn chase_at(distance: f32, height: f32, side: f32) -> Self {
        Self {
            chase: true,
            chase_distance: Some(distance),
            chase_height: Some(height),
            chase_side: Some(side),
            ..Self::default()
        }
    }
}

/// An orbit camera start: the point orbited, yaw (0 looks along −Z), pitch
/// and distance.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct OrbitView {
    /// Point orbited.
    pub target: fate_core::Vec3,
    /// Angle about +Y, radians.
    pub yaw: f32,
    /// Angle above the horizon, radians.
    pub pitch: f32,
    /// Distance from the target, m.
    pub distance: f32,
}

type Factory = fn() -> Box<dyn Scenario>;

/// Every registered scenario: id, description and factory, sorted by id.
/// Each scenario module lists its own in a `scenarios()` function; the
/// build script collects them (FATE-134).
pub fn registry() -> Vec<(&'static str, &'static str, Factory)> {
    let mut all: Vec<(&'static str, &'static str, Factory)> = discovered()
        .into_iter()
        .map(|f| {
            let s = f();
            (s.id(), s.description(), f)
        })
        .collect();
    all.sort_by_key(|(id, _, _)| *id);
    all
}

/// A new scenario by id.
pub fn make(id: &str) -> Option<Box<dyn Scenario>> {
    registry()
        .into_iter()
        .find(|(sid, _, _)| *sid == id)
        .map(|(_, _, f)| f())
}

/// The scenario whose script drives a live app (see [`run_scripted`]).
#[derive(Resource)]
pub struct Script(pub Box<dyn Scenario>);

fn scripted_inputs(tick: Res<Tick>, mut script: ResMut<Script>, mut inputs: ResMut<CurrentInputs>) {
    inputs.0 = script.0.inputs(*tick);
}

/// Builds `scenario` into `app` and feeds its scripted inputs every tick from
/// `FixedPreUpdate`, for clients that step through [`App::run_frame`]. The
/// headless runner sets [`CurrentInputs`] itself and does not use this.
pub fn run_scripted(app: &mut App, mut scenario: Box<dyn Scenario>, seed: u64) {
    scenario.build(app, seed);
    app.world.init_resource::<CurrentInputs>();
    app.world.insert_resource(Script(scenario));
    app.fixed
        .add_systems(scripted_inputs.in_set(FixedPreUpdate));
}

/// A uniform `f32` in `[lo, hi)` from 24 random bits. Exact on every platform.
pub(crate) fn uniform(bits: u64, lo: f32, hi: f32) -> f32 {
    let unit = (bits >> 40) as f32 / (1u32 << 24) as f32;
    lo + (hi - lo) * unit
}
