//! `test.caves` (FATE-133): the generated world's caves. The pickup parks
//! on the downhill rim of the widest cave opening within 640 m of spawn
//! (else within 1.2 km), facing it, so the chase camera looks over the
//! bonnet into the cave. The CI visual check takes a frame of it
//! (`tests/visual/caves.png`).
//!
//! Seed 1's opening is a sinkhole about 20 m across on a hillside, 600 m
//! from spawn: a cavern whose roof thinned to nothing.

use fate_core::{App, CurrentInputs, InputFrame, Quat, Tick, Vec3, WorldPos};
use fate_sim::Isometry;
use fate_world::WorldData;
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::Generator;

use super::{PICKUP, Scenario, SceneModels, SceneView};
use crate::physics;
use crate::terrain::{self, Terrain};
use crate::vehicle::{self, DriverInput, Vehicles};
use crate::{content, origin};

/// How far from the opening's centre the pickup parks, m.
const BACK_M: f32 = 11.0;

/// True if the column at `(x, z)` is open to the sky into a cave.
fn open(g: &Generator, x: f32, z: f32) -> bool {
    let h = g.column(x, z).height;
    g.cave_air(Vec3::new(x, h - 0.75, z)) < 0.0
}

/// The widest cave opening within `radius_m` of spawn: the centre of its
/// open columns on a 1 m grid, on the ground, and how many there are.
pub fn widest_opening(g: &Generator, radius_m: f32) -> Option<(Vec3, usize)> {
    let n = (radius_m / 8.0) as i32;
    let mut best: Option<(Vec3, usize)> = None;
    for k in -n..=n {
        for i in -n..=n {
            let (x, z) = (i as f32 * 8.0, k as f32 * 8.0);
            if g.cave_strength(x, z) <= 0.0 || !open(g, x, z) {
                continue;
            }
            let (mut sum, mut count) = (Vec3::ZERO, 0usize);
            for b in -10..=10 {
                for a in -10..=10 {
                    let (px, pz) = (x + a as f32, z + b as f32);
                    if open(g, px, pz) {
                        sum += Vec3::new(px, 0.0, pz);
                        count += 1;
                    }
                }
            }
            if best.is_none_or(|(_, c)| count > c) {
                let c = sum / count as f32;
                best = Some((Vec3::new(c.x, g.column(c.x, c.z).height, c.z), count));
            }
        }
    }
    best
}

/// Where the pickup parks, facing the opening at `at`: on the lower side,
/// [`BACK_M`] from the centre, and its heading.
fn parking(g: &Generator, at: Vec3) -> (Vec3, f32) {
    let mut best = (f32::MAX, Vec3::ZERO, 0.0);
    for s in 0..16 {
        let a = s as f32 * core::f32::consts::TAU / 16.0;
        let dir = Vec3::new(libm::sinf(a), 0.0, libm::cosf(a));
        let p = at + dir * BACK_M;
        let h = g.column(p.x, p.z).height;
        if h < best.0 && !open(g, p.x, p.z) {
            // Facing the opening: forward is −Z, turned by the yaw.
            let to = at - p;
            best = (h, Vec3::new(p.x, h, p.z), libm::atan2f(-to.x, -to.z));
        }
    }
    (best.1, best.2)
}

/// The scene.
#[derive(Default)]
pub struct Caves;

impl Scenario for Caves {
    fn id(&self) -> &'static str {
        "test.caves"
    }
    fn description(&self) -> &'static str {
        "the pickup parked at the widest cave opening near spawn: generated caves (FATE-133)"
    }
    fn default_ticks(&self) -> u32 {
        120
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
            ..SceneView::chase_at(9.0, 3.5, 0.0)
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        let g = Generator::new(seed);
        // The nearest first: within 640 m, else within 1.2 km.
        let (at, _) = widest_opening(&g, 640.0)
            .or_else(|| widest_opening(&g, 1200.0))
            .expect("a cave opening within 1.2 km of spawn");
        let (park, yaw) = parking(&g, at);
        physics::install(app);
        origin::install(app);
        let world = WorldData::new(seed, Box::new(g));
        let mut tr = Terrain::new(world);
        tr.residency.config.rings = [96.0, 192.0, 384.0];
        terrain::install(app, tr);
        vehicle::install(app);
        let lib = content::library().expect("embedded part data");
        let def = content::vehicle(PICKUP).expect("embedded vehicle");
        let wo = *app.world.resource::<fate_core::WorldOrigin>();
        let local = wo.to_local(WorldPos::new(I64Vec3::ZERO, park + Vec3::Y * 0.6));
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
        terrain::prime(app);
        app.world.init_resource::<CurrentInputs>();
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame {
            buttons: vehicle::BUTTON_HANDBRAKE,
            ..Default::default()
        }]
    }
}

pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![|| Box::new(Caves)]
}
