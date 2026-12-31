//! The demo's cameras: chase, the orbit rig with see-through, the garage
//! turntable and the possessed hosts' chase views.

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

/// The orbit view's aim rig, `data/orbit_camera.ron` (FATE-158).
pub fn orbit_rig() -> &'static fate_render::OrbitRig {
    fate_render::OrbitRig::builtin()
}

/// A collider's box in its own frame: (centre, half extents). Height
/// fields and empty hulls have none.
pub(super) fn shape_box(s: &Shape) -> Option<(fate_core::Vec3, fate_core::Vec3)> {
    use fate_core::Vec3;
    let hull = |pts: &[Vec3]| {
        let lo = pts.iter().copied().reduce(Vec3::min)?;
        let hi = pts.iter().copied().reduce(Vec3::max)?;
        Some(((lo + hi) * 0.5, (hi - lo) * 0.5))
    };
    match s {
        Shape::Ball(r) => Some((Vec3::ZERO, Vec3::splat(*r))),
        Shape::Cuboid(h) => Some((Vec3::ZERO, *h)),
        Shape::Capsule { half_h, r } => Some((Vec3::ZERO, Vec3::new(*r, half_h + r, *r))),
        Shape::Cylinder { half_h, r } => Some((Vec3::ZERO, Vec3::new(*r, *half_h, *r))),
        Shape::ConvexHull(p) => hull(p),
        Shape::TriMesh { verts, .. } => hull(verts),
        Shape::HeightField { .. } => None,
    }
}

/// The boxes of a body at pose `t` with collider `shapes`, world space.
pub fn rig_boxes(shapes: &BodyShapes, t: &Transform) -> Vec<fate_render::RigBox> {
    shapes
        .shapes
        .iter()
        .filter_map(|(s, iso)| {
            let (c, half) = shape_box(s)?;
            Some(fate_render::RigBox {
                centre: t.pos + t.rot * (iso.pos + iso.rot * c),
                rot: t.rot * iso.rot,
                half,
            })
        })
        .collect()
}

/// The player's camera in `mode` following the vehicle `body` (its root
/// at `body.root`) facing `rot` (the camera key's views, with their aim
/// framing), on flat ground under the vehicle and without the views' wall
/// sweeps: what [`Demo::frame`] draws in play on open ground.
pub fn play_camera(
    mode: CameraMode,
    chase: &mut ChaseCamera,
    orbit: &OrbitCamera,
    body: &fate_render::RigBody,
    rot: fate_core::Quat,
    dt: f32,
) -> Camera {
    match mode {
        CameraMode::Chase => chase.update(body.root, rot, dt),
        CameraMode::Orbit => {
            let floor = body.floor();
            let pose = fate_render::rig_pose(orbit_rig(), orbit, body, None, |_| Some(floor));
            pose.camera(pose.boom)
        }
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

    /// The orbit rig's change for the possessed host (FATE-158), looked up
    /// as [`Self::host_camera`] does.
    pub(super) fn rig_host(&self) -> Option<fate_core::orbit_rig::RigHost> {
        let w = &self.app.world;
        let host = w.get_resource::<fate_game::possess::Possession>()?.host;
        let table = &orbit_rig().hosts;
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

    /// The vehicle the camera follows as the orbit rig's boxes (FATE-158),
    /// at interpolation `alpha`, rooted at `root`: the focus vehicle's
    /// attached parts and any vehicle coupled to it (a trailer, its
    /// tractor), or the possessed machine's bodies. Also the entities that
    /// draw see-through.
    pub(crate) fn own_body(
        &self,
        root: fate_core::Vec3,
        alpha: f32,
    ) -> (fate_render::RigBody, Vec<Entity>) {
        let w = &self.app.world;
        let shown = |e: Entity| {
            let cur = w.get::<Transform>(e)?;
            let prev = w.get::<PrevTransform>(e)?;
            Some(interp(&prev.0, cur, alpha))
        };
        let mut ents: Vec<Entity> = Vec::new();
        if let (Some(vs), Some(focus)) =
            (w.get_resource::<fate_game::vehicle::Vehicles>(), self.focus)
            && let Some(v) = vs.0.iter().find(|v| v.parts.contains(&focus))
        {
            let mut own = vec![v.entity];
            if let Some(c) = w.get_resource::<fate_game::tow::Couplings>() {
                for k in &c.0 {
                    if k.tractor == v.entity {
                        own.push(k.trailer);
                    } else if k.trailer == v.entity {
                        own.push(k.tractor);
                    }
                }
            }
            for x in vs.0.iter().filter(|x| own.contains(&x.entity)) {
                ents.extend(
                    x.parts
                        .iter()
                        .copied()
                        .filter(|p| w.get::<fate_game::vehicle::DebrisOf>(*p).is_none()),
                );
            }
        } else {
            let bodies = self.host_bodies();
            if !bodies.is_empty() {
                let mut q = self
                    .app
                    .world
                    .try_query::<(Entity, &fate_game::physics::SimBody)>();
                if let Some(q) = q.as_mut() {
                    ents.extend(
                        q.iter(w)
                            .filter(|(_, b)| bodies.contains(&b.0))
                            .map(|(e, _)| e),
                    );
                }
            }
        }
        let mut boxes = Vec::new();
        for e in &ents {
            if let (Some(s), Some(t)) = (w.get::<BodyShapes>(*e), shown(*e)) {
                boxes.extend(rig_boxes(s, &t));
            }
        }
        (fate_render::RigBody { root, boxes }, ents)
    }

    /// The player's orbit view (FATE-158): the aim rig round the followed
    /// vehicle, kept above the ground and out of walls, its boom cut in at
    /// once and let back out smoothly.
    pub(super) fn orbit_rig_camera(&mut self, body: &fate_render::RigBody, dt: f32) -> Camera {
        use fate_sim::PhysicsWorld as _;
        let rig = orbit_rig();
        let (lo, hi) = rig.orbit_pitch_range();
        self.orbit.pitch = self.orbit.pitch.clamp(lo, hi);
        self.orbit.target = body.root;
        let host = self.rig_host();
        let host_bodies = self.host_bodies();
        let physics = self.app.world.get_resource::<fate_game::physics::Physics>();
        let filter = fate_sim::QueryFilter {
            groups: fate_sim::CollisionGroups::new(
                fate_sim::groups::ALL,
                fate_sim::groups::TERRAIN,
            ),
            exclude_body: None,
            exclude_sensors: true,
            exclude_fixed: false,
        };
        let floor = body.floor();
        let ground = |p: fate_core::Vec3| {
            let from = fate_core::Vec3::new(p.x, p.y.max(floor) + 2.0, p.z);
            let hit = physics.and_then(|ph| {
                ph.world
                    .raycast(from, fate_core::Vec3::NEG_Y, 200.0, filter)
                    .filter(|h| !host_bodies.contains(&h.body))
            });
            Some(hit.map_or(floor, |h| from.y - h.toi))
        };
        let pose = fate_render::rig_pose(rig, &self.orbit, body, host.as_ref(), ground);
        // Walls and roofs between the pivot and the eye (the chase view's
        // sweep, from the rig's pivot).
        let mut allowed = pose.boom;
        if self.chase_collision
            && let Some(ph) = physics
            && pose.boom > 0.0
        {
            let ball = fate_sim::Shape::Ball(CHASE_CLEARANCE_M);
            let back = -pose.dir;
            let mut start = 0.0;
            for _ in 0..HOST_SWEEP_STEPS {
                let Some(hit) = ph.world.shape_cast(
                    &ball,
                    pose.pivot + back * start,
                    fate_core::Quat::IDENTITY,
                    back,
                    pose.boom - start,
                    filter,
                ) else {
                    break;
                };
                if !host_bodies.contains(&hit.body) {
                    allowed = allowed.min(start + hit.toi);
                    break;
                }
                start += hit.toi + HOST_SWEEP_STEP_M;
                if start >= pose.boom {
                    break;
                }
            }
        }
        // Ease the cut, not the boom: the curves change it smoothly by
        // themselves, a wall or the ground cuts it at once and lets it back
        // out at the chase view's rate.
        let free = pose.boom_free.max(1e-3);
        let share = (allowed / free).clamp(0.0, 1.0);
        let k = 1.0 - (-fate_render::camera::CHASE_RELEASE_PER_S * dt.max(0.0)).exp();
        let shown = match self.orbit_boom {
            Some(s) if s < share => s + (share - s) * k,
            _ => share,
        };
        self.orbit_boom = Some(shown);
        pose.camera(shown * free)
    }

    /// Eases the own vehicle's fade round the reticle and the locked
    /// target (FATE-158): a circle fades in while the vehicle's boxes come
    /// between the eye and the aimed point anywhere inside it.
    pub(super) fn update_see_through(
        &mut self,
        cam: &Camera,
        body: &fate_render::RigBody,
        aspect: f32,
        h_px: f32,
        dt: f32,
    ) -> [fate_render::SeeThrough; 2] {
        let def = orbit_rig().see_through;
        let vp = cam.view_proj(aspect);
        let inv = vp.inverse();
        let ndc_r = |frac: f32| 2.0 * frac;
        // Whether the boxes cover any of five rays through a screen
        // circle (NDC centre, NDC radius) before `depth` m.
        let covered = |c: fate_core::Vec2, r: f32, depth: f32| {
            [(0.0, 0.0), (0.6, 0.0), (-0.6, 0.0), (0.0, 0.6), (0.0, -0.6)]
                .into_iter()
                .any(|(dx, dy)| {
                    let n = c + fate_core::Vec2::new(dx * r / aspect, dy * r);
                    let far = inv.project_point3(fate_core::Vec3::new(n.x, n.y, 1.0));
                    let Some(dir) = (far - cam.eye).try_normalize() else {
                        return false;
                    };
                    body.first_hit(cam.eye, dir, depth, 0.0).is_some()
                })
        };
        let aim_depth = (self.aim_hud.aim_point - cam.eye).length().max(1.0);
        let reticle = covered(fate_core::Vec2::ZERO, ndc_r(def.reticle_radius), aim_depth);
        let target = match self.aim_hud.aim_target {
            Some(fate_game::aim::AimTarget::Enemy(e)) => self
                .app
                .world
                .get::<fate_game::weapons::Hitbox>(e)
                .map(|h| h.pos),
            _ => None,
        };
        let target_ndc = target.and_then(|p| {
            let c = vp * p.extend(1.0);
            (c.w > 1e-3).then(|| (c.truncate().truncate() / c.w, (p - cam.eye).length()))
        });
        let on_target = target_ndc.is_some_and(|(n, d)| covered(n, ndc_r(def.target_radius), d));
        for (amt, on) in self.see_through.iter_mut().zip([reticle, on_target]) {
            let rate = if on {
                1.0 / def.fade_in_s.max(1e-3)
            } else {
                -1.0 / def.fade_out_s.max(1e-3)
            };
            *amt = (*amt + rate * dt).clamp(0.0, 1.0);
        }
        let w_px = h_px * aspect;
        let px = |n: fate_core::Vec2| [(n.x * 0.5 + 0.5) * w_px, (0.5 - n.y * 0.5) * h_px];
        let ease = |a: f32| a * a * (3.0 - 2.0 * a);
        [
            fate_render::SeeThrough {
                centre_px: px(fate_core::Vec2::ZERO),
                radius_px: def.reticle_radius * h_px,
                strength: def.strength * ease(self.see_through[0]),
            },
            fate_render::SeeThrough {
                centre_px: target_ndc.map_or([0.0; 2], |(n, _)| px(n)),
                radius_px: def.target_radius * h_px,
                strength: def.strength * ease(self.see_through[1]),
            },
        ]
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
    /// to is the aim rig (FATE-158, `data/orbit_camera.ron`) and starts
    /// behind the vehicle, where the chase view was looking, at the rig's
    /// start pitch and reference zoom.
    pub fn toggle_camera(&mut self) {
        self.mode = match self.mode {
            CameraMode::Chase => CameraMode::Orbit,
            CameraMode::Orbit => CameraMode::Chase,
        };
        if self.mode == CameraMode::Orbit && self.focus.is_some() {
            self.orbit_framed = true;
            let rig = orbit_rig();
            self.orbit.pitch = -rig.start_pitch_deg.to_radians();
            self.orbit.distance = rig.zoom_ref_m;
            self.orbit_boom = None;
            if let Some(yaw) = self.chase.heading() {
                // The chase heading faces (sin y, 0, −cos y); the orbit's eye
                // sits along (sin yaw, 0, cos yaw) from its target.
                self.orbit.yaw = -yaw;
            }
        }
    }

    /// Toggles Photo Mode (free camera + cinema lens sliders + hide HUD).
    pub fn toggle_photo_mode(&mut self) {
        if self.photo.active {
            self.photo.exit();
        } else {
            self.photo.enter(self.last_camera);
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
