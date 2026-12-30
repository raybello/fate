//! The demo's cameras: chase, orbit, the garage turntable and the possessed
//! hosts' chase views.

use super::*;

/// How the demo camera moves.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CameraMode {
    /// Follows the scenario's first dynamic body.
    Chase,
    /// Circles the origin or the focus body; drag to turn, scroll to zoom.
    Orbit,
}

impl CameraMode {
    /// Every mode the camera key cycles through, in order.
    pub const ALL: [CameraMode; 2] = [CameraMode::Chase, CameraMode::Orbit];
}

/// The chase camera with the aim framing of `data/aim.ron` (FATE-143).
pub fn aim_chase_camera() -> ChaseCamera {
    let cfg = fate_game::aim::AimConfig::builtin();
    let mut c = ChaseCamera::default();
    c.distance = cfg.chase_distance_m;
    c.height = cfg.chase_height_m;
    c.side = cfg.chase_side_m;
    c.look_up = cfg.look_up_m;
    c.look_ahead = cfg.look_ahead_m;
    c
}

/// The orbit view's aim framing from `data/aim.ron` (FATE-158).
pub fn aim_orbit_framing() -> fate_render::OrbitFraming {
    let cfg = fate_game::aim::AimConfig::builtin();
    fate_render::OrbitFraming {
        look_up: cfg.orbit_look_up_m,
        look_ahead: cfg.orbit_look_ahead_m,
        clear: cfg.orbit_clear_m,
        clear_radius: cfg.orbit_clear_radius_m,
        min_distance: cfg.orbit_min_distance_m,
        min_pitch: cfg.orbit_min_pitch_rad,
        max_pitch: cfg.orbit_max_pitch_rad,
        min_eye: cfg.orbit_min_eye_m,
    }
}

/// The player's camera in `mode` following a vehicle at `pos`, `rot` (the
/// camera key's views, with their aim framing), without the chase view's
/// wall sweep: what [`Demo::frame`] draws in play on open ground.
pub fn play_camera(
    mode: CameraMode,
    chase: &mut ChaseCamera,
    orbit: &OrbitCamera,
    pos: fate_core::Vec3,
    rot: fate_core::Quat,
    dt: f32,
) -> Camera {
    match mode {
        CameraMode::Chase => chase.update(pos, rot, dt),
        CameraMode::Orbit => OrbitCamera {
            target: pos,
            ..*orbit
        }
        .framed(&aim_orbit_framing()),
    }
}

/// The garage screen's turntable (FATE-111): the camera circles the
/// player's vehicle, turning slowly by itself when left alone.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Turntable {
    /// Angle about +Y, radians.
    pub yaw: f32,
    /// Angle above the horizon, radians.
    pub pitch: f32,
    /// Distance from the vehicle, m.
    pub distance: f32,
    /// Seconds since the player last turned it.
    pub idle_s: f32,
}

impl Default for Turntable {
    fn default() -> Self {
        Self {
            yaw: 0.7,
            pitch: 0.28,
            distance: 8.0,
            idle_s: 0.0,
        }
    }
}

/// The chase camera's clearance from walls, m: the radius of the sphere it
/// sweeps, a little more than the near plane needs (playtest finding 12).
pub(super) const CHASE_CLEARANCE_M: f32 = 0.3;

/// The chase sweep's step past a host collider it starts in or meets, m,
/// and the most steps it takes (a machine's parts are a few metres across).
pub(super) const HOST_SWEEP_STEP_M: f32 = 0.25;

pub(super) const HOST_SWEEP_STEPS: usize = 48;

/// A possessed host's chase camera (`data/chase_camera.ron`, FATE-53 QA).
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HostCamera {
    /// Distance behind the target, m.
    pub(super) distance: f32,
    /// Height above the target, m.
    pub(super) height: f32,
}

/// `data/chase_camera.ron`: the chase camera per possessed host.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HostCameras {
    #[allow(dead_code)]
    pub(super) version: u32,
    /// By possessable id, then by vehicle id.
    pub(super) hosts: std::collections::BTreeMap<String, HostCamera>,
}

pub(super) fn host_cameras() -> &'static HostCameras {
    static C: std::sync::OnceLock<HostCameras> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        ron::from_str(include_str!("../../../data/chase_camera.ron"))
            .expect("data/chase_camera.ron is valid")
    })
}

/// Seconds of no input before the turntable turns by itself, and its rate.
pub(super) const TURNTABLE_IDLE_S: f32 = 2.0;

pub(super) const TURNTABLE_RAD_S: f32 = 0.3;

impl Demo {
    /// After a possession jump the camera follows the new host: a vehicle's
    /// frame part or the machine itself.
    pub(super) fn follow_host(&mut self) {
        let w = &self.app.world;
        let Some(p) = w.get_resource::<fate_game::possess::Possession>() else {
            return;
        };
        let host = p.host;
        let target = w
            .get_resource::<fate_game::vehicle::Vehicles>()
            .and_then(|v| v.0.iter().find(|x| x.entity == host))
            .and_then(|x| x.parts.first().copied())
            .unwrap_or(host);
        if self.focus.is_some()
            && self.focus != Some(target)
            && w.get::<Transform>(target).is_some()
        {
            self.focus = Some(target);
        }
    }

    /// The possessed host's id for `data/chase_camera.ron`: its
    /// possessable id, else its vehicle id.
    pub(super) fn host_camera(&self) -> Option<HostCamera> {
        let w = &self.app.world;
        let host = w.get_resource::<fate_game::possess::Possession>()?.host;
        let table = &host_cameras().hosts;
        let by_def = w
            .get::<fate_game::possess::Possessable>(host)
            .and_then(|p| table.get(&p.def));
        let by_vehicle = || {
            w.get_resource::<fate_game::vehicle::Vehicles>()
                .and_then(|v| v.0.iter().find(|x| x.entity == host))
                .and_then(|x| table.get(&x.assembly.id))
        };
        by_def.or_else(by_vehicle).copied()
    }

    /// Sets the chase camera's distance and height for the possessed host,
    /// or puts the scene's back when the host has none.
    pub(super) fn apply_host_camera(&mut self) {
        match self.host_camera() {
            Some(c) => {
                if self.chase_scene.is_none() {
                    self.chase_scene = Some((self.chase.distance, self.chase.height));
                }
                self.chase.distance = c.distance;
                self.chase.height = c.height;
            }
            None => {
                if let Some((d, h)) = self.chase_scene.take() {
                    self.chase.distance = d;
                    self.chase.height = h;
                }
            }
        }
    }

    /// The possessed host's own bodies, which the chase sweep skips: a
    /// vehicle's parts, or a machine's body (all five of the excavator's).
    pub(super) fn host_bodies(&self) -> Vec<fate_sim::BodyHandle> {
        let w = &self.app.world;
        let Some(host) = w
            .get_resource::<fate_game::possess::Possession>()
            .map(|p| p.host)
        else {
            return Vec::new();
        };
        if let Some(v) = w
            .get_resource::<fate_game::vehicle::Vehicles>()
            .and_then(|v| v.0.iter().find(|x| x.entity == host))
        {
            return v.assembly.parts.iter().map(|p| p.body).collect();
        }
        let mut out: Vec<fate_sim::BodyHandle> = w
            .get::<fate_game::possess::Possessable>(host)
            .map(|p| vec![p.body])
            .unwrap_or_default();
        if let Some(x) = w.get::<fate_game::excavator::Excavator>(host) {
            out.extend(x.bodies);
        }
        out
    }

    /// Whether the alien is in a machine rather than a vehicle: the host is
    /// not its home vehicle and not in `Vehicles`.
    pub(super) fn in_machine(&self) -> bool {
        let w = &self.app.world;
        let Some(p) = w.get_resource::<fate_game::possess::Possession>() else {
            return false;
        };
        p.host != p.home
            && !w
                .get_resource::<fate_game::vehicle::Vehicles>()
                .is_some_and(|v| v.0.iter().any(|x| x.entity == p.host))
    }

    /// Switches to chase camera mode, attaching to the player's vehicle if no
    /// chase focus was configured by the scene.
    pub fn set_chase_focus(&mut self) {
        self.mode = CameraMode::Chase;
        if self.focus.is_none() {
            let mut q = self.app.world.query::<(Entity, &BodyShapes)>();
            if let Some((e, _)) = q
                .iter(&self.app.world)
                .find(|(_, b)| b.kind == BodyKind::Dynamic)
            {
                self.focus = Some(e);
            }
        }
    }

    /// Opens (`true`) or closes the garage screen's turntable.
    pub fn set_turntable(&mut self, on: bool) {
        self.turntable = on.then(|| self.turntable.unwrap_or_default());
    }

    /// Turns the turntable by `(yaw, pitch)` radians.
    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        if let Some(tt) = self.turntable.as_mut() {
            tt.yaw += yaw;
            tt.pitch = (tt.pitch + pitch).clamp(-0.1, 1.2);
            tt.idle_s = 0.0;
        }
    }

    /// Zooms the turntable: positive is closer.
    pub fn zoom(&mut self, by: f32) {
        if let Some(tt) = self.turntable.as_mut() {
            tt.distance = (tt.distance * (1.0 - by)).clamp(4.0, 16.0);
            tt.idle_s = 0.0;
        }
    }

    /// Switches between chase and orbit. The orbit view the player switches
    /// to keeps the aim framing (FATE-158) and starts behind the vehicle,
    /// where the chase view was looking.
    pub fn toggle_camera(&mut self) {
        self.mode = match self.mode {
            CameraMode::Chase => CameraMode::Orbit,
            CameraMode::Orbit => CameraMode::Chase,
        };
        if self.mode == CameraMode::Orbit && self.focus.is_some() {
            self.orbit_framed = true;
            if let Some(yaw) = self.chase.heading() {
                // The chase heading faces (sin y, 0, −cos y); the orbit's eye
                // sits along (sin yaw, 0, cos yaw) from its target.
                self.orbit.yaw = -yaw;
            }
        }
    }
}

#[cfg(test)]
mod host_camera_tests {
    use super::*;

    /// Every host in `data/chase_camera.ron` is a real possessable or
    /// vehicle id, with a positive distance and height (FATE-53 QA).
    #[test]
    fn host_cameras_name_real_hosts() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data");
        let ids = |dir: &str| -> Vec<String> {
            std::fs::read_dir(format!("{root}/{dir}"))
                .expect("data dir")
                .filter_map(|e| std::fs::read_to_string(e.ok()?.path()).ok())
                .filter_map(|t| {
                    let at = t.find("id: \"")? + 5;
                    Some(t[at..at + t[at..].find('"')?].to_string())
                })
                .collect()
        };
        let possessables = ids("possessables");
        let vehicles = ids("vehicles");
        let table = &host_cameras().hosts;
        assert!(table.contains_key("possess.excavator"));
        for (id, c) in table {
            assert!(
                possessables.contains(id) || vehicles.contains(id),
                "{id} is not in data/possessables or data/vehicles"
            );
            assert!(c.distance > 0.0 && c.height > 0.0, "{id}: {c:?}");
        }
    }
}
