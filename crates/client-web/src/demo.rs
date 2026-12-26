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

        let chase_scene = id.starts_with("smoke.pickup");
        Ok(Self {
            app,
            orbit: OrbitCamera::default(),
            mode: if chase_scene {
                CameraMode::Chase
            } else {
                CameraMode::Orbit
            },
            chase: ChaseCamera::default(),
            focus: chase_scene.then_some(focus).flatten(),
            scenario: id.to_string(),
            frame_ms: 16.7,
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
            status
        );
        f.text(12.0, 12.0, 2.0, &text);
        f
    }
}
