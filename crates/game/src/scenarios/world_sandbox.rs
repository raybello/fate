//! `world.sandbox` (FATE-128): the open world. The pickup starts on the
//! settlement pad of the open-world generator (eroded uplands, valleys,
//! mesas; `data/worldgen.ron` layer 8) and drives off the pad into open
//! ground with a slow weave. The world's seed and the drive are in
//! `data/world_sandbox.ron`.
//!
//! Mission worlds use `Generator::new` and never see the shaping layer, so
//! their goldens are untouched.

use fate_core::{App, CurrentInputs, InputFrame, Quat, Tick, Vec3, WorldPos};
use fate_sim::Isometry;
use fate_world::WorldData;
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::Generator;
use serde::Deserialize;

use super::{PICKUP, Scenario, SceneModels, SceneView};
use crate::physics;
use crate::terrain::{self, Terrain};
use crate::vehicle::{self, DriverInput, Vehicles};
use crate::{content, origin};

/// `data/world_sandbox.ron`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxParams {
    /// Format version (1).
    pub version: u32,
    /// The world seed the default runner seed (1) plays.
    pub seed: u64,
    /// How far short of the pad's centre the pickup starts, m.
    pub start_back_m: f32,
    /// Handbrake until this tick.
    pub drive_from_tick: u32,
    /// Throttle while driving, of 127.
    pub throttle: i8,
    /// Weave steering, of 127.
    pub steer: i8,
    /// Ticks per weave direction.
    pub weave_ticks: u32,
    /// The world's enemy areas and loot caches (FATE-128 world lane step
    /// 5, `data/world_areas.ron`). Files without it have none.
    #[serde(default)]
    pub areas: bool,
}

impl SandboxParams {
    /// The compiled-in file.
    pub fn builtin() -> SandboxParams {
        let p: SandboxParams = ron::from_str(include_str!("../../../../data/world_sandbox.ron"))
            .expect("data/world_sandbox.ron is valid");
        assert_eq!(p.version, 1, "data/world_sandbox.ron: unsupported version");
        p
    }

    /// The world seed for runner seed `seed`: the file's seed for the
    /// default (1), else `seed` itself.
    pub fn world_seed(&self, seed: u64) -> u64 {
        if seed == 1 { self.seed } else { seed }
    }
}

fn abs(p: WorldPos) -> Vec3 {
    p.chunk.as_vec3() * fate_core::CHUNK_SIZE + p.local
}

/// Where the pickup starts in the open world of `seed`, on the ground, and
/// its yaw (forward is −Z turned by the yaw): on the settlement pad, facing
/// away from the town.
pub fn sandbox_start(g: &Generator, back_m: f32) -> (Vec3, f32) {
    let s = abs(g.settlement());
    let dir = Vec3::new(s.x, 0.0, s.z).normalize_or(Vec3::NEG_Z);
    let p = s - dir * back_m;
    let h = g.column(p.x, p.z).height;
    (Vec3::new(p.x, h, p.z), libm::atan2f(-dir.x, -dir.z))
}

/// The world's enemy areas and loot caches (FATE-128): the Hollow, the
/// scavenging the caches need (the pickup is the first player), and the
/// areas and caches placed from the world seed. `areas` in
/// `data/world_sandbox.ron` turns this on for this scene; every other scene
/// stays off (`enabled: false` in `data/world_areas.ron`).
fn install_areas(app: &mut App, world_seed: u64, frame: fate_sim::BodyHandle) {
    use crate::{world_areas, world_caches};
    crate::ai::install(app);
    crate::scavenge::install(app, crate::items::Inventory::default());
    app.world
        .insert_resource(crate::scavenge::Player { body: frame });
    world_caches::add_systems(app);
    world_areas::add_systems(app);
    let g = Generator::open_world(world_seed);
    let f = world_areas::areas();
    let pois = world_areas::generator_pois(&g);
    let areas = world_areas::place_in_world(f, world_seed, &g, &pois);
    let wo = *app.world.resource::<fate_core::WorldOrigin>();
    let settlement = wo.to_local(g.settlement());
    let caches = world_caches::place(
        f,
        world_seed,
        settlement,
        &areas,
        &pois,
        world_areas::worldgen_ground(&g),
    );
    world_caches::install(&mut app.world, f, &caches);
    world_areas::install(&mut app.world, areas);
}

/// The scene.
pub struct WorldSandbox {
    p: SandboxParams,
    fast: bool,
}

impl Default for WorldSandbox {
    fn default() -> Self {
        Self {
            p: SandboxParams::builtin(),
            fast: false,
        }
    }
}

impl WorldSandbox {
    /// Full-throttle open-world drive (`world.fast_drive`) for streaming,
    /// meshing, upload and pipeline-compile spike profiling.
    fn fast_drive() -> Self {
        let mut p = SandboxParams::builtin();
        p.drive_from_tick = 15;
        p.throttle = 127;
        p.steer = 12;
        p.weave_ticks = 360;
        Self { p, fast: true }
    }
}

impl Scenario for WorldSandbox {
    fn id(&self) -> &'static str {
        if self.fast {
            "world.fast_drive"
        } else {
            "world.sandbox"
        }
    }
    fn description(&self) -> &'static str {
        if self.fast {
            "open-world fast drive: full-throttle traversal across hills, roads and enemy areas for frame-spike profiling"
        } else {
            "the open world: hills, valleys and mesas from the seed; the pickup drives off the settlement pad (FATE-128)"
        }
    }
    fn default_ticks(&self) -> u32 {
        1800
    }
    fn models(&self) -> Option<SceneModels> {
        Some(SceneModels {
            vehicles: vec![PICKUP],
            ..Default::default()
        })
    }
    fn view(&self) -> SceneView {
        SceneView {
            plain_ground: true,
            ..SceneView::chase()
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        let g = Generator::open_world(self.p.world_seed(seed));
        let (start, yaw) = sandbox_start(&g, self.p.start_back_m);
        physics::install(app);
        origin::install(app);
        let placements = g.placements().to_vec();
        let foliage_gen = g.clone();
        let world = WorldData::new(g.seed, Box::new(g));
        terrain::install(app, Terrain::new(world));
        vehicle::install(app);
        super::spawn_tunnel_portals(app, &placements);
        crate::foliage::install(app, foliage_gen);
        let lib = content::library().expect("embedded part data");
        let def = content::vehicle(PICKUP).expect("embedded vehicle");
        let wo = *app.world.resource::<fate_core::WorldOrigin>();
        let local = wo.to_local(WorldPos::new(I64Vec3::ZERO, start + Vec3::Y * 0.6));
        let e = vehicle::spawn_vehicle(
            app,
            &def,
            &lib,
            Isometry {
                pos: local,
                // About +Y, from libm so every platform agrees.
                rot: Quat::from_xyzw(0.0, libm::sinf(yaw * 0.5), 0.0, libm::cosf(yaw * 0.5)),
            },
        )
        .expect("assemble the pickup");
        app.world.entity_mut(e).insert(DriverInput(0));
        let (frame, wheels) = {
            let v = &app.world.resource::<Vehicles>().0[0];
            (
                v.assembly.root,
                v.assembly.wheels.iter().map(|w| w.body).collect::<Vec<_>>(),
            )
        };
        {
            let mut t = app.world.resource_mut::<Terrain>();
            t.focus.push((frame, false));
            t.focus.extend(wheels.into_iter().map(|w| (w, true)));
        }
        app.world.insert_resource(origin::Focus(frame));
        if self.p.areas {
            install_areas(app, self.p.world_seed(seed), frame);
        }
        terrain::prime(app);
        app.world.init_resource::<CurrentInputs>();
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let p = &self.p;
        if tick.0 < p.drive_from_tick {
            return vec![InputFrame {
                buttons: vehicle::BUTTON_HANDBRAKE,
                ..Default::default()
            }];
        }
        let leg = (tick.0 - p.drive_from_tick) / p.weave_ticks.max(1);
        let steer = if leg.is_multiple_of(2) { p.steer } else { -p.steer };
        vec![InputFrame {
            throttle: p.throttle,
            steer,
            ..Default::default()
        }]
    }
}

pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(WorldSandbox::default()),
        || Box::new(WorldSandbox::fast_drive()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_seed_plays_the_data_seed() {
        let p = SandboxParams::builtin();
        assert_eq!(p.world_seed(1), p.seed);
        assert_eq!(p.world_seed(7), 7);
    }

    #[test]
    fn start_is_on_the_pad_facing_away_from_town() {
        let p = SandboxParams::builtin();
        let g = Generator::open_world(p.seed);
        let (start, yaw) = sandbox_start(&g, p.start_back_m);
        let s = abs(g.settlement());
        assert!((Vec3::new(start.x, 0.0, start.z) - Vec3::new(s.x, 0.0, s.z)).length() < 21.0);
        // Forward (−Z turned by the yaw) points away from the town.
        let fwd = Vec3::new(-libm::sinf(yaw), 0.0, -libm::cosf(yaw));
        assert!(fwd.dot(Vec3::new(s.x, 0.0, s.z)) > 0.0);
    }
}
