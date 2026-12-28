//! `bench.vehicles30`: the FATE-13 physics benchmark scene (spec 06a §4), 30
//! part-level pickups with cargo on 512 m terrain. The scene and its scripted
//! inputs live in `fate_sim::bench`; this wraps them as a runner scenario with
//! one player per pickup.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Tick};
use fate_sim::bench::{self, Scene, SceneParams};

use super::Scenario;
use crate::physics::{self, Physics};

/// The built scene's handles, for the drive system.
#[derive(Resource)]
struct Bench(Scene);

fn drive(inputs: Res<CurrentInputs>, mut bench: ResMut<Bench>, mut p: ResMut<Physics>) {
    bench.0.apply(&mut p.world, &inputs.0);
}

/// See the module docs.
#[derive(Default)]
pub struct BenchVehicles30 {
    scene: Option<Scene>,
}

impl Scenario for BenchVehicles30 {
    fn id(&self) -> &'static str {
        "bench.vehicles30"
    }
    fn description(&self) -> &'static str {
        "physics benchmark: 30 jointed 25-body pickups, 300 cargo boxes, 512 m terrain"
    }
    fn default_ticks(&self) -> u32 {
        3600
    }
    fn players(&self) -> u8 {
        30
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        physics::install(app);
        let scene = {
            let mut p = app.world.resource_mut::<Physics>();
            let params = SceneParams {
                seed,
                ..SceneParams::default()
            };
            bench::vehicles30(&mut p.world, &params)
        };
        app.world.insert_resource(Bench(scene.clone()));
        app.world.init_resource::<CurrentInputs>();
        app.fixed
            .add_systems(drive.in_set(FixedUpdate).in_set(crate::physics::PreStep::Script));
        self.scene = Some(scene);
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        self.scene
            .as_mut()
            .expect("build runs before inputs")
            .script(tick.0)
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(BenchVehicles30::default()),
    ]
}
