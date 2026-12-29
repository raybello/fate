//! Platform mixer integration for the shared demo.

use super::Demo;
use fate_render::Camera;

impl Demo {
    /// Connects the platform's audio output (FATE-39): game events and the
    /// vehicles' engines, tyres and wind go to `mixer` every frame.
    pub fn attach_audio(&mut self, mixer: std::sync::Arc<std::sync::Mutex<fate_audio::Mixer>>) {
        // The game's sound events come from physics contacts: scenes without
        // physics (render.showcase, the VFX scenes) only get the mixer, or
        // the sound system panics on the missing resource.
        if self
            .app
            .world
            .get_resource::<fate_game::physics::Physics>()
            .is_some()
        {
            fate_game::sound::install(&mut self.app);
        }
        self.audio = Some(mixer);
    }

    /// Bus volumes from the settings menu: master, effects (also the UI
    /// clicks) and music.
    pub fn set_volumes(&mut self, master: f32, effects: f32, music: f32) {
        if let Some(m) = &self.audio
            && let Ok(mut m) = m.lock()
        {
            m.set_volumes(master, effects, music, effects);
        }
    }

    /// Plays a UI click (menus call it).
    pub fn ui_click(&self) {
        if let Some(m) = &self.audio
            && let Ok(mut m) = m.lock()
        {
            m.handle(&fate_core::audio::AudioEvent {
                kind: fate_core::audio::AudioEventKind::UiClick,
                pos: fate_core::Vec3::ZERO,
                intensity: 1.0,
                tick: 0,
            });
        }
    }

    /// This frame's sound: the listener at the camera, every vehicle's
    /// engine, tyres and speed, and the game's audio events.
    pub(super) fn feed_audio(&mut self, cam: &Camera) {
        let Some(mixer) = self.audio.clone() else {
            return;
        };
        use fate_audio::{Ground, Listener, Scene, VehicleSound};
        use fate_sim::PhysicsWorld;
        let w = &mut self.app.world;
        let events: Vec<fate_core::audio::AudioEvent> = w
            .get_resource_mut::<fate_core::bevy_ecs::message::Messages<fate_core::audio::AudioEvent>>()
            .map(|mut m| m.drain().collect())
            .unwrap_or_default();
        let mut scene = Scene {
            listener: Listener {
                pos: cam.eye,
                forward: (cam.target - cam.eye).normalize_or_zero(),
                up: cam.up,
            },
            ..Default::default()
        };
        let home = w
            .get_resource::<fate_game::possess::Possession>()
            .map(|p| p.home);
        if let (Some(vs), Some(p)) = (
            w.get_resource::<fate_game::vehicle::Vehicles>(),
            w.get_resource::<fate_game::physics::Physics>(),
        ) {
            for (i, v) in vs.0.iter().enumerate() {
                if !p.world.body_exists(v.assembly.root) {
                    continue;
                }
                let s = p.world.body_state(v.assembly.root);
                let load = w
                    .get::<fate_game::vehicle::VehicleController>(v.entity)
                    .map_or(0.0, |c| c.throttle.abs());
                let mut slip = 0.0f32;
                let mut grounds = [0u8; 5];
                for t in &v.tires {
                    let tel = &t.telemetry;
                    if !tel.contact {
                        continue;
                    }
                    slip = slip.max((tel.kappa * tel.kappa + tel.tan_alpha * tel.tan_alpha).sqrt());
                    use fate_sim::vehicle::Surface as S;
                    let g = match tel.surface {
                        Some(S::Dirt) => 1,
                        Some(S::Rock) => 2,
                        Some(S::Sand) => 3,
                        Some(S::Mud) => 4,
                        _ => 0,
                    };
                    grounds[g] += 1;
                }
                let ground = match (0..5).max_by_key(|&k| (grounds[k], 5 - k)).unwrap_or(0) {
                    1 => Ground::Dirt,
                    2 => Ground::Gravel,
                    3 => Ground::Sand,
                    4 => Ground::Mud,
                    _ => Ground::Asphalt,
                };
                let speed = s.lin_vel.length();
                if home.map_or(i == 0, |h| h == v.entity) {
                    scene.wind_speed = speed;
                }
                scene.vehicles.push(VehicleSound {
                    key: v.entity.to_bits(),
                    pos: s.pos,
                    rpm: v.drive_telemetry.rpm,
                    load,
                    slip,
                    ground,
                    speed,
                });
            }
        }
        if let Ok(mut m) = mixer.lock() {
            m.update(&scene);
            for e in &events {
                m.handle(e);
            }
        }
    }
}
