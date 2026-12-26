//! The Phase 0 demo shared by both clients: a scenario from `fate-game`
//! stepped through [`App::run_frame`] and drawn with render interpolation.
//!
//! `fate-client-native` compiles this same file (`#[path]`), so the web and
//! native demos cannot drift apart. It moves into a shared client crate if it
//! grows past a demo.

use bevy_ecs::prelude::*;
use fate_core::{App, FrameTime, Mat4, PrevTransform, Tick, Transform, interp};
use fate_game::physics::BodyShapes;
use fate_game::scenarios;
use fate_render::{
    Camera, ChaseCamera, Frame, MaterialDesc, MaterialId, MeshData, MeshId, OrbitCamera, Renderer,
};
use fate_sim::{BodyKind, Shape};

#[path = "terrain_view.rs"]
pub mod terrain_view;

/// The meshes that draw one tracked body, each with its body-local offset.
#[derive(Component)]
struct Visual(Vec<(MeshId, MaterialId, Mat4)>);

/// How the demo camera moves.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CameraMode {
    /// Follows the scenario's first dynamic body.
    Chase,
    /// Circles the origin or the focus body; drag to turn, scroll to zoom.
    Orbit,
}

/// A running demo scene.
pub struct Demo {
    /// The ECS app stepping the scenario.
    pub app: App,
    /// Orbit controller, used in [`CameraMode::Orbit`].
    pub orbit: OrbitCamera,
    /// Current camera mode.
    pub mode: CameraMode,
    chase: ChaseCamera,
    focus: Option<Entity>,
    scenario: String,
    frame_ms: f64,
    /// The terrain of `terrain.*` scenes.
    pub terrain: Option<terrain_view::TerrainView>,
    /// The game's terrain, in scenarios that run it (`test.dig.drive`).
    game_terrain: Option<terrain_view::GameTerrainView>,
    /// Material for bodies spawned after the scene started (soil clumps).
    late_material: Option<MaterialId>,
}

const PAINT: [[f32; 3]; 6] = [
    [0.80, 0.30, 0.06],
    [0.10, 0.36, 0.70],
    [0.75, 0.62, 0.10],
    [0.20, 0.55, 0.25],
    [0.62, 0.16, 0.30],
    [0.45, 0.47, 0.50],
];

impl Demo {
    /// Builds scenario `id` with `seed` and uploads its meshes to `r`.
    pub fn new(r: &mut Renderer, id: &str, seed: u64) -> Result<Self, String> {
        if id.starts_with("terrain.") {
            return Self::terrain(r, id, seed);
        }
        let scenario = scenarios::make(id).ok_or_else(|| {
            let known: Vec<_> = scenarios::registry().iter().map(|s| s.0).collect();
            format!("unknown scene {id:?}; known: {}", known.join(", "))
        })?;
        let mut app = App::new();
        scenarios::run_scripted(&mut app, scenario, seed);

        let ground = r.upload_material(&MaterialDesc {
            base_color: [0.34, 0.38, 0.30, 1.0],
            roughness: 0.9,
            metallic: 0.0,
            checker: 2.0,
        });
        let rubber = r.upload_material(&MaterialDesc {
            base_color: [0.03, 0.03, 0.035, 1.0],
            roughness: 0.75,
            metallic: 0.0,
            checker: 0.0,
        });
        let paints: Vec<MaterialId> = PAINT
            .iter()
            .map(|c| {
                r.upload_material(&MaterialDesc {
                    roughness: 0.35,
                    ..MaterialDesc::solid(*c)
                })
            })
            .collect();

        let mut q = app.world.query::<(Entity, &BodyShapes)>();
        let bodies: Vec<(Entity, BodyShapes)> =
            q.iter(&app.world).map(|(e, b)| (e, b.clone())).collect();
        let mut focus = None;
        let mut painted = 0usize;
        for (e, b) in bodies {
            let mut parts = Vec::new();
            for (shape, iso) in &b.shapes {
                let Some(mesh) = MeshData::from_shape(shape) else {
                    continue;
                };
                let mat = match (b.kind, shape) {
                    (BodyKind::Fixed, _) => ground,
                    (_, Shape::Cylinder { .. }) => rubber,
                    _ => {
                        painted += 1;
                        paints[(painted - 1) % paints.len()]
                    }
                };
                let local = Mat4::from_rotation_translation(iso.rot, iso.pos);
                parts.push((r.upload_mesh(&mesh), mat, local));
            }
            if b.kind == BodyKind::Dynamic && focus.is_none() {
                focus = Some(e);
            }
            app.world.entity_mut(e).insert(Visual(parts));
        }

        let chase_scene = id.starts_with("smoke.pickup")
            || id.starts_with("test.pickup")
            || id == "test.dig.drive";
        let game_terrain = terrain_view::GameTerrainView::new(r, &mut app);
        let late_material = Some(r.upload_material(&MaterialDesc {
            roughness: 0.95,
            ..MaterialDesc::solid([0.30, 0.21, 0.13])
        }));
        Ok(Self {
            app,
            orbit: OrbitCamera::default(),
            mode: if chase_scene {
                CameraMode::Chase
            } else {
                CameraMode::Orbit
            },
            chase: {
                let mut c = ChaseCamera::default();
                if id == "test.dig.drive" {
                    // Higher and further back, to see the digs around the pickup.
                    c.distance = 15.0;
                    c.height = 9.0;
                }
                c
            },
            focus: chase_scene.then_some(focus).flatten(),
            scenario: id.to_string(),
            frame_ms: 16.7,
            terrain: None,
            game_terrain,
            late_material,
        })
    }

    /// A terrain-only scene (FATE-26, FATE-27): the test terrain around the
    /// origin, streamed by residency and meshed on the job pool.
    fn terrain(r: &mut Renderer, id: &str, seed: u64) -> Result<Self, String> {
        use fate_core::Vec3;
        // Rings smaller than the game's (256/512/1,024 m) keep the demo light
        // until the terrain shader and culling land (FATE-30).
        let small = [96.0, 192.0, 384.0];
        let (orbit, rings, tint, dig) = match id {
            "terrain.test" => (
                OrbitCamera {
                    target: Vec3::new(4.0, 0.0, 14.0),
                    yaw: 0.75,
                    pitch: 0.42,
                    distance: 75.0,
                },
                small,
                false,
                None,
            ),
            // Close on the crater, the trench and the rock pile.
            "terrain.crater" => (
                OrbitCamera {
                    target: Vec3::new(-2.0, 0.0, 14.0),
                    yaw: 0.35,
                    pitch: 0.55,
                    distance: 32.0,
                },
                small,
                false,
                None,
            ),
            // High above, chunks tinted by LOD: blue 0, green 1, orange 2.
            "terrain.lod" => (
                OrbitCamera {
                    target: Vec3::new(0.0, 0.0, 0.0),
                    yaw: 0.3,
                    pitch: 1.1,
                    distance: 480.0,
                },
                small,
                true,
                None,
            ),
            // A shovel dig every 6 frames, with edit-to-screen latency.
            "terrain.dig" => (
                OrbitCamera {
                    target: Vec3::new(4.0, 0.0, 6.0),
                    yaw: 0.5,
                    pitch: 0.6,
                    distance: 34.0,
                },
                small,
                false,
                Some(6),
            ),
            _ => {
                return Err(format!(
                    "unknown scene {id:?}; terrain scenes: terrain.test, terrain.crater, terrain.lod, terrain.dig"
                ));
            }
        };
        r.lighting.fog_density = if tint { 0.0004 } else { 0.0015 };
        let mut view = terrain_view::TerrainView::new(seed, rings, tint, dig);
        view.prime(r);
        Ok(Self {
            app: App::new(),
            orbit,
            mode: CameraMode::Orbit,
            chase: ChaseCamera::default(),
            focus: None,
            scenario: id.to_string(),
            frame_ms: 16.7,
            terrain: Some(view),
            game_terrain: None,
            late_material: None,
        })
    }

    /// Switches between chase and orbit.
    pub fn toggle_camera(&mut self) {
        self.mode = match self.mode {
            CameraMode::Chase => CameraMode::Orbit,
            CameraMode::Orbit => CameraMode::Chase,
        };
    }

    /// Smoothed frame time in milliseconds.
    pub fn frame_ms(&self) -> f64 {
        self.frame_ms
    }

    /// Advances real time by `dt` seconds (running whole sim ticks), then
    /// builds the frame: every body at its interpolated pose, plus the
    /// overlay with the backend, frame time and `status`. The caller passes
    /// it to [`Renderer::end_frame`] or [`Renderer::capture`].
    pub fn frame(&mut self, r: &mut Renderer, dt: f64, status: &str) -> Frame {
        self.frame_ms += (dt * 1e3 - self.frame_ms) * 0.1;
        self.app.run_frame(dt);
        if let Some(t) = self.terrain.as_mut() {
            t.frame(r);
        }
        if let Some(g) = self.game_terrain.as_mut() {
            g.frame(r, &mut self.app);
        }
        // Bodies spawned since the scene started (soil clumps) get meshes.
        if let Some(mat) = self.late_material {
            let mut q = self
                .app
                .world
                .query_filtered::<(Entity, &BodyShapes), Without<Visual>>();
            let new: Vec<(Entity, BodyShapes)> = q
                .iter(&self.app.world)
                .map(|(e, b)| (e, b.clone()))
                .collect();
            for (e, b) in new {
                let parts = b
                    .shapes
                    .iter()
                    .filter_map(|(shape, iso)| {
                        let mesh = MeshData::from_shape(shape)?;
                        Some((
                            r.upload_mesh(&mesh),
                            mat,
                            Mat4::from_rotation_translation(iso.rot, iso.pos),
                        ))
                    })
                    .collect();
                self.app.world.entity_mut(e).insert(Visual(parts));
            }
        }
        let alpha = self.app.world.resource::<FrameTime>().alpha;
        let tick = *self.app.world.resource::<Tick>();

        let shown = |world: &World, e: Entity| {
            let cur = world.get::<Transform>(e)?;
            let prev = world.get::<PrevTransform>(e)?;
            Some(interp(&prev.0, cur, alpha))
        };
        let focus = self.focus.and_then(|e| shown(&self.app.world, e));
        let cam: Camera = match (self.mode, focus) {
            (CameraMode::Chase, Some(t)) => self.chase.update(t.pos, t.rot, dt as f32),
            (_, f) => {
                if let Some(t) = f {
                    self.orbit.target = t.pos;
                }
                self.orbit.camera()
            }
        };

        let mut f = r.begin_frame(&cam);
        let mut q = self
            .app
            .world
            .query::<(&Transform, &PrevTransform, &Visual)>();
        for (cur, prev, vis) in q.iter(&self.app.world) {
            let t = interp(&prev.0, cur, alpha);
            let body = Mat4::from_rotation_translation(t.rot, t.pos);
            for (mesh, mat, local) in &vis.0 {
                f.draw(*mesh, *mat, body * *local);
            }
        }
        if let Some(t) = &self.terrain {
            t.draw(&mut f);
        }
        if let Some(g) = &self.game_terrain {
            g.draw(&mut f, &self.app);
        }
        let fps = if self.frame_ms > 0.0 {
            1e3 / self.frame_ms
        } else {
            0.0
        };
        let text = format!(
            "FATE  {}  {:.1} MS  {:.0} FPS  MSAA {}X\n{}  TICK {}  {}",
            r.backend(),
            self.frame_ms,
            fps,
            r.msaa_samples(),
            self.scenario,
            tick.0,
            match (&self.terrain, &self.game_terrain) {
                (Some(t), _) => format!("{status}\n{}", t.status()),
                (_, Some(g)) => format!("{status}\n{}", g.status(&self.app)),
                _ => status.to_string(),
            }
        );
        f.text(12.0, 12.0, 2.0, &text);
        f
    }
}
