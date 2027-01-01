//! `vfx.<id>` scenes (FATE-105): one ported effect on a plain ground, cycled
//! through its whole lifecycle (start, loop, stop, end) for viewing and for
//! `--vfx-capture`.

use fate_core::{Mat4, Vec3};
use fate_render::vfx::impact::ImpactFrame;
use fate_render::vfx::{Phase, VfxHandle, VfxManager, preset};
use fate_render::{MaterialDesc, MaterialId, MeshData, MeshId, OrbitCamera, Renderer};

/// A single-effect scene.
pub struct VfxView {
    /// The effect manager.
    pub manager: VfxManager,
    handle: Option<VfxHandle>,
    /// Whether the first cycle is still waiting for the effect's geometry
    /// (web: it streams in, FATE-132).
    waiting: bool,
    /// Seconds since the current cycle began.
    pub cycle_t: f32,
    /// Seconds a looping effect runs before `stop`.
    pub loop_for: f32,
    ground: (MeshId, MaterialId),
    /// `vfx.impact-frame`: the post pass, over a fire explosion.
    pub impact: Option<ImpactFrame>,
    /// The effect spawned each cycle.
    shown: String,
}

impl VfxView {
    /// The scene for preset `id`, or `None` if it has no ported draws.
    pub fn new(r: &mut Renderer, id: &str) -> Option<(Self, OrbitCamera)> {
        let p = preset(id)?;
        let mut manager = VfxManager::new();
        let impact = (id == "impact-frame").then(ImpactFrame::default);
        let shown = if impact.is_some() {
            "fire-explosion"
        } else {
            id
        };
        fate_render::vfx::ported(&preset(shown)?.source.id)?;
        let handle = Self::spawn_shown(&mut manager, shown);
        let ground = (
            r.upload_mesh(&MeshData::cuboid(Vec3::new(40.0, 0.05, 40.0))),
            r.upload_material(&MaterialDesc {
                roughness: 0.95,
                checker: 1.0,
                ..MaterialDesc::solid([0.08, 0.085, 0.10])
            }),
        );
        let cam = if id == "meteor-strike" {
            // The meteor falls from 34 library units up and the blast spans
            // about 40 across: frame the whole fall and crater.
            OrbitCamera {
                target: Vec3::new(-1.0, 3.2, 0.0),
                yaw: 0.55,
                pitch: 0.16,
                distance: 17.0,
            }
        } else {
            OrbitCamera {
                target: Vec3::new(0.0, 1.3 * p.scale, 0.0),
                yaw: 0.55,
                pitch: 0.22,
                distance: 7.5 * p.scale,
            }
        };
        Some((
            Self {
                manager,
                waiting: handle.is_none(),
                handle,
                cycle_t: 0.0,
                loop_for: 2.5,
                ground,
                impact,
                shown: shown.to_string(),
            },
            cam,
        ))
    }

    /// Spawns `id` for a cycle: a projectile starts at the left and flies
    /// across the view (FATE-49); a hit on a drone (crimson-slash-hit,
    /// FATE-130) floats at the camera's target, as in the air; everything
    /// else stands at the origin.
    fn spawn_shown(manager: &mut VfxManager, id: &str) -> Option<fate_render::vfx::VfxHandle> {
        let p = preset(id)?;
        if p.source.id == fate_render::vfx::crimson::ID {
            let at = Vec3::new(0.0, 1.3 * p.scale, 0.0);
            return manager.spawn(id, Mat4::from_translation(at), 1.0);
        }
        if p.source.kind != 0 {
            return manager.spawn(id, Mat4::IDENTITY, 1.0);
        }
        let h = manager.spawn(id, Mat4::from_translation(Vec3::new(-2.6, 1.2, 0.0)), 1.0)?;
        if let Some(e) = manager.get_mut(h) {
            e.set_travel(Vec3::X, 2.0);
        }
        Some(h)
    }

    /// Seconds one full cycle lasts: a burst's duration, or loop then fade.
    pub fn cycle_len(&self) -> f32 {
        let p = preset(&self.shown).expect("view has a preset");
        match p.duration {
            Some(d) => d / p.speed,
            None => (self.loop_for + p.end) / p.speed + 0.05,
        }
    }

    /// Advances by `dt`: stops looping effects after `loop_for`, and starts a
    /// new cycle once the effect finishes.
    pub fn update(&mut self, dt: f32) {
        if self.waiting {
            self.handle = Self::spawn_shown(&mut self.manager, &self.shown);
            self.waiting = self.handle.is_none();
            if self.waiting {
                return;
            }
            self.cycle_t = 0.0;
        }
        let before = self.cycle_t;
        self.cycle_t += dt;
        self.manager.update(dt);
        if let Some(fx) = self.impact.as_mut() {
            // Hit at the explosion's flash, 0.15 s in.
            if before < 0.15 && self.cycle_t >= 0.15 {
                fx.trigger([0.5, 0.45], None);
            }
            fx.update(dt);
        }
        if let Some(h) = self.handle {
            let done = self
                .manager
                .get_mut(h)
                .is_none_or(|e| e.phase() == Phase::Finished);
            if !done && self.cycle_t >= self.loop_for {
                match self.manager.get_mut(h) {
                    // A projectile ends its flight on a hit: the impact shows.
                    Some(e) if preset(&self.shown).is_some_and(|p| p.source.kind == 0) => {
                        let at = e.transform.w_axis.truncate();
                        fate_render::vfx::Vfx::hit(e, at, Vec3::NEG_X);
                    }
                    _ => self.manager.stop(h),
                }
            }
            if done {
                self.handle = Self::spawn_shown(&mut self.manager, &self.shown);
                self.cycle_t = 0.0;
            }
        }
    }

    /// Removes the effect and stops respawning it (the empty baseline for
    /// GPU timing).
    pub fn clear(&mut self) {
        self.manager = VfxManager::new();
        self.handle = None;
        self.waiting = false;
    }

    /// Queues the ground.
    pub fn draw(&self, f: &mut fate_render::Frame) {
        f.draw(
            self.ground.0,
            self.ground.1,
            Mat4::from_translation(Vec3::new(0.0, -0.05, 0.0)),
        );
        if let Some(fx) = &self.impact {
            f.impact_frame(fx);
        }
    }
}
