//! The demo shared by both clients: a scenario from `fate-game` stepped
//! through [`App::run_frame`] and drawn with render interpolation, the
//! terrain scenes, and `render.showcase` (FATE-30). Art vehicles draw their
//! textured glb parts as an instanced part group with distance LOD.
//!
//! `fate-client-native` compiles this same file (`#[path]`), so the web and
//! native demos cannot drift apart. It moves into a shared client crate if it
//! grows past a demo.

use bevy_ecs::prelude::*;
use fate_core::{
    App, CurrentInputs, FrameTime, InputFrame, InputLog, Mat4, PrevTransform, Tick, Transform,
    interp,
};
use fate_game::items::Inventory;
use fate_game::mission;
use fate_game::physics::{BodyShapes, Tint};
use fate_game::save::SaveStore;
use fate_game::scenarios;
use fate_render::{
    Camera, ChaseCamera, Frame, MaterialDesc, MaterialId, MeshData, MeshId, OrbitCamera,
    PartGroupId, Renderer,
};
use fate_sim::{BodyKind, Isometry, Shape};

#[path = "activity_view.rs"]
pub mod activity_view;
#[path = "ambient_view.rs"]
pub mod ambient_view;
#[path = "assets.rs"]
pub mod assets;
#[path = "cue_view.rs"]
pub mod cue_view;
#[path = "demo_audio.rs"]
mod demo_audio;
#[path = "foliage_view.rs"]
pub mod foliage_view;
#[path = "game_ui.rs"]
pub mod game_ui;
#[path = "garage_roster.rs"]
pub mod garage_roster;
#[path = "garage_view.rs"]
pub mod garage_view;
#[path = "map_view.rs"]
pub mod map_view;
#[path = "online.rs"]
pub mod online;
#[path = "persist.rs"]
pub mod persist;
#[path = "roadside_view.rs"]
pub mod roadside_view;
#[path = "showcase.rs"]
pub mod showcase;
#[path = "solo_meta.rs"]
pub mod solo_meta;
#[path = "stats.rs"]
pub mod stats;
#[path = "terrain_view.rs"]
pub mod terrain_view;
#[path = "vfx_view.rs"]
pub mod vfx_view;
#[path = "workbench_view.rs"]
pub mod workbench_view;

/// The meshes that draw one tracked body, each with its body-local offset.
#[derive(Component)]
struct Visual(Vec<(MeshId, MaterialId, Mat4)>);

/// Which of a body's [`Visual`] meshes are treads (FATE-135): per mesh, the
/// track it follows (0 left, 1 right), and how far each track has run, m.
/// `wheel`, per mesh, is the track a running-gear wheel turns with and its
/// radius, m: it spins about its node's x axis by the distance over that.
#[derive(Component)]
struct Treads {
    track: Vec<Option<usize>>,
    wheel: Vec<Option<(usize, f32)>>,
    scroll_m: [f32; 2],
}

/// A wheel node's largest radius about its x axis (its axle), m.
fn wheel_radius(node: &fate_render::glb::GlbNode) -> f32 {
    node.primitives
        .iter()
        .flat_map(|(m, _)| m.positions.iter())
        .map(|p| p[1].hypot(p[2]))
        .fold(0.0, f32::max)
}

/// The plasma dart's length at its preset scale, m: a tracer's stretch is
/// the path covered in a tick over this (FATE-49).
const TRACER_LIBRARY_LEN_M: f32 = 1.2;

/// A HUD weapon slot from a fitted weapon's live state (FATE-49).
fn weapon_slot(
    label: &str,
    w: &fate_game::weapons::Mount,
    s: &fate_game::weapons::SharedStats,
    rarity: String,
) -> fate_ui::hud::WeaponSlot {
    let name = match w.profile.archetype.as_str() {
        "mg.rapid" => "Rapid MG",
        "mg.balanced" => "Balanced MG",
        "mg.heavy" => "Heavy MG",
        other => other,
    };
    fate_ui::hud::WeaponSlot {
        label: label.to_string(),
        icon: "weapon.mg_light".into(),
        name: name.to_string(),
        mag: w.rounds,
        reserve: 0,
        rarity,
        capacity: w.profile.magazine,
        heat: (w.heat / s.heat_capacity.max(1e-3)).clamp(0.0, 1.0),
        cool_wait: if s.cool_delay_s > 0.0 {
            (1.0 - w.idle_s / s.cool_delay_s).clamp(0.0, 1.0)
        } else {
            0.0
        },
        lock: if s.overheat_lock_s > 0.0 {
            (w.lock_left / s.overheat_lock_s).clamp(0.0, 1.0)
        } else {
            0.0
        },
        reload: (w.reload_left > 0.0 && w.profile.reload_s > 0.0)
            .then(|| (1.0 - w.reload_left / w.profile.reload_s).clamp(0.0, 1.0)),
    }
}

/// On a structure entity whose glb draws replaced its boxes (FATE-98).
#[derive(Component)]
struct StructureDrawn;

/// On a world loot cache (FATE-128) once drawn: for each moving part's
/// draw, its index in the `Visual`, the part and its rest pose.
#[derive(Component)]
struct CacheDrawn(Vec<(usize, fate_game::world_caches::CachePart, Mat4)>);

/// On a Hollow drone whose glb replaced its ball (FATE-50 part 2): each
/// node's rest pose and its draws, posed every frame by
/// [`fate_game::ai::anim::node_poses`].
#[derive(Component)]
struct DroneDrawn {
    nodes: Vec<(String, Mat4)>,
    draws: Vec<(usize, MeshId, MaterialId)>,
}

/// Where the VFX prewarm is (FATE-37).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum VfxWarm {
    /// The first frame has not been drawn.
    FirstFrame,
    /// Building, a slice per frame.
    Warming,
    /// Everything the event table can start is built.
    Done,
}

/// A part drawn by its vehicle's [`VehicleGroup`], not by its own [`Visual`].
#[derive(Component)]
struct GroupMember;

/// An art vehicle's part that sits hidden inside the body (no colliders
/// while attached) and has no glb node: its placeholder box is not drawn
/// until it breaks off (playtest finding 13: the core chip's magenta box
/// showed in the pickup's bed).
#[derive(Component)]
struct HiddenWhileAttached;

/// An art vehicle's textured parts as one part group (FATE-30).
#[derive(Component)]
struct VehicleGroup {
    group: PartGroupId,
    /// Per primitive: the part entity, its body-local offset, mesh, material.
    members: Vec<(Entity, Mat4, MeshId, MaterialId)>,
    /// How far its colour is still the loading primer (FATE-119): 1 when
    /// its glb arrives after the vehicle was shown, easing to 0.
    fade: f32,
    /// The frame entity and the inverse of its rest pose in vehicle space.
    frame: Entity,
    frame_inv: Mat4,
    /// Per member: its weapon joint, for a turret's yoke and gun (FATE-49).
    turrets: Vec<Option<Turret>>,
}

/// A weapon's moving node (FATE-49): the yoke yaws about the mount's up
/// axis, and the gun yaws with it and pitches about its hinge, by the
/// mount's live `yaw` and `pitch` (`fate_game::weapons::Mount`).
#[derive(Clone, Copy, Debug)]
struct Turret {
    /// The weapon part.
    part: Entity,
    /// The gun (pitches) or the yoke.
    gun: bool,
    /// The weapon glb's space to the part's frame.
    frame_inv: Mat4,
    /// The node's rest pose in the weapon glb.
    node: Mat4,
    /// The hinge the gun pitches about, weapon space; the yoke yaws about
    /// the vertical through it.
    pivot: fate_core::Vec3,
}

impl Turret {
    /// The node's pose in the part's frame at `yaw` and `pitch`, rad.
    fn pose(&self, yaw: f32, pitch: f32) -> Mat4 {
        let p = self.pivot;
        let up = fate_core::Vec3::new(p.x, 0.0, p.z);
        let about = |at: fate_core::Vec3, r: Mat4| {
            Mat4::from_translation(at) * r * Mat4::from_translation(-at)
        };
        // As fate_game::weapons aims: the turret turns by -yaw about +Y,
        // the barrel by +pitch about +X.
        let mut r = about(up, Mat4::from_rotation_y(-yaw));
        if self.gun {
            r *= about(p, Mat4::from_rotation_x(pitch));
        }
        self.frame_inv * r * self.node
    }
}

fn iso_mat(i: &Isometry) -> Mat4 {
    Mat4::from_rotation_translation(i.rot, i.pos)
}

/// The colour of a modelled weapon-mount base: dark gunmetal, linear RGB.
const MOUNT_RGB: [f32; 3] = [0.06, 0.065, 0.07];

/// An empty weapon mount (playtest finding 13), in the space of its
/// placeholder box of half extents `half`: a bolted base plate on the box's
/// floor, a pedestal and a turntable plate on top, about half the box's
/// height so it does not crowd the bed.
fn mount_base_mesh(half: fate_core::Vec3) -> MeshData {
    use fate_core::Vec3;
    let (w, h) = (half.x.min(half.z), half.y);
    let at = |y: f32| Isometry::from_pos(Vec3::new(0.0, y - h, 0.0));
    let mut m = MeshData::default();
    // Base plate, pedestal, turntable plate, stacked from the box's floor.
    m.append(
        &MeshData::cuboid(Vec3::new(w * 1.1, h * 0.12, w * 1.1)),
        at(h * 0.12),
    );
    m.append(&MeshData::cylinder(h * 0.35, w * 0.32, 20), at(h * 0.59));
    m.append(&MeshData::cylinder(h * 0.08, w * 0.7, 24), at(h * 1.02));
    m
}

/// The chase look-at height above the body in scenes with their own chase
/// view (the framing before FATE-143's aim look-ahead), m.
const SHOWCASE_LOOK_UP_M: f32 = 0.8;

/// Gives every art vehicle (parts with a glb `visual`) a [`VehicleGroup`]
/// drawn from the textured glb meshes instead of its render shapes.
fn art_vehicles(r: &mut Renderer, app: &mut App) {
    use fate_game::vehicle::Vehicles;
    let mut models: std::collections::BTreeMap<String, Option<showcase::UploadedModel>> =
        Default::default();
    let mut plans = Vec::new();
    if let Some(vs) = app.world.get_resource::<Vehicles>() {
        for v in &vs.0 {
            // Already drawn as a group (a garage swap or respawn makes a new
            // vehicle entity, which needs its own).
            if app.world.get::<VehicleGroup>(v.entity).is_some() {
                continue;
            }
            // (entity, the frame its node is drawn against, glb, node, whole
            // glb): a part from its own glb (a weapon, FATE-49) draws every
            // mesh node of that glb, its moving parts included.
            let parts: Vec<(Entity, Isometry, Isometry, String, String, bool, String)> = v
                .assembly
                .parts
                .iter()
                .zip(&v.parts)
                .filter_map(|(p, e)| {
                    let (path, node) = p.visual.clone()?;
                    let own_glb = p.visual_frame != p.pose_vs;
                    Some((
                        *e,
                        p.pose_vs,
                        p.visual_frame,
                        path,
                        node,
                        own_glb,
                        p.part_id.clone(),
                    ))
                })
                .collect();
            if parts.is_empty() {
                continue;
            }
            let hidden: Vec<Entity> = v
                .assembly
                .parts
                .iter()
                .zip(&v.parts)
                .filter(|(p, _)| p.visual.is_none() && !p.kind.collides_attached())
                .map(|(_, e)| *e)
                .collect();
            // Weapon mounts with no glb node: a modelled base instead of the
            // placeholder box (playtest finding 13).
            let mounts: Vec<(Entity, fate_core::Vec3, Isometry)> = v
                .assembly
                .parts
                .iter()
                .zip(&v.parts)
                .filter(|(p, _)| {
                    p.visual.is_none() && p.kind == fate_sim::vehicle::PartKind::WeaponMount
                })
                .filter_map(|(p, e)| match p.render_shapes.first() {
                    Some((Shape::Cuboid(h), iso)) => Some((*e, *h, *iso)),
                    _ => None,
                })
                .collect();
            let finish = app
                .world
                .get::<fate_game::garage::Finish>(v.entity)
                .copied();
            plans.push((
                v.entity,
                v.parts[0],
                v.assembly.parts[0].pose_vs,
                parts,
                hidden,
                mounts,
                finish,
            ));
        }
    }
    let gunmetal = (!plans.is_empty()).then(|| {
        r.upload_material(&MaterialDesc {
            roughness: 0.45,
            metallic: 0.8,
            ..MaterialDesc::solid(MOUNT_RGB)
        })
    });
    for (vehicle, frame, frame_pose, parts, hidden, mounts, finish) in plans {
        let mut members = Vec::new();
        // A finish (the scrap loaner, FATE-98) draws tinted copies of the
        // glb's materials; the textures stay, so the detail shows through.
        let mut finished: std::collections::BTreeMap<u32, MaterialId> = Default::default();
        let mut finish_mat = |r: &mut Renderer, mat: MaterialId| -> MaterialId {
            let Some(f) = finish else { return mat };
            *finished.entry(mat.0).or_insert_with(|| {
                let Some(mut d) = r.material(mat) else {
                    return mat;
                };
                let (rgb, rough) = f.apply(
                    [d.base_color[0], d.base_color[1], d.base_color[2]],
                    d.roughness,
                );
                d.base_color = [rgb[0], rgb[1], rgb[2], d.base_color[3]];
                d.roughness = rough;
                r.upload_material(&d)
            })
        };
        let mut group_parts: Vec<(MeshId, MeshData, MaterialId, Mat4)> = Vec::new();
        let mut turrets: Vec<Option<Turret>> = Vec::new();
        for (e, pose, frame, path, node, own_glb, part_id) in &parts {
            let pivot = fate_game::garage::library()
                .part(part_id)
                .and_then(|d| d.weapon())
                .map(|w| fate_core::Vec3::from(w.pitch_pivot_m));
            let m = models
                .entry(path.clone())
                .or_insert_with(|| showcase::UploadedModel::load(r, path));
            let Some(m) = m.as_ref() else { continue };
            let names: Vec<&String> = if *own_glb {
                m.model
                    .nodes
                    .keys()
                    .filter(|n| !n.starts_with("COL_") && !n.starts_with("ANCHOR_"))
                    .collect()
            } else {
                vec![node]
            };
            for name in names {
                let (Some(draws), Some(gn)) = (m.draws.get(name), m.model.nodes.get(name)) else {
                    continue;
                };
                let rel = iso_mat(frame).inverse() * gn.world;
                // Vehicle space (the node's own pose for the vehicle's model).
                let vs = if *own_glb {
                    iso_mat(pose) * rel
                } else {
                    gn.world
                };
                let turret = match (pivot, name.as_str()) {
                    (Some(pivot), "yoke" | "gun") if *own_glb => Some(Turret {
                        part: *e,
                        gun: name == "gun",
                        frame_inv: iso_mat(frame).inverse(),
                        node: gn.world,
                        pivot,
                    }),
                    _ => None,
                };
                for ((mesh, mat), (data, _)) in draws.iter().zip(&gn.primitives) {
                    let mat = finish_mat(r, *mat);
                    members.push((*e, rel, *mesh, mat));
                    turrets.push(turret);
                    group_parts.push((*mesh, data.clone(), mat, vs));
                }
            }
            app.world.entity_mut(*e).insert(GroupMember);
        }
        for e in &hidden {
            app.world.entity_mut(*e).insert(HiddenWhileAttached);
        }
        if let Some(mat) = gunmetal {
            for (e, half, iso) in &mounts {
                let mesh = r.upload_mesh(&mount_base_mesh(*half));
                app.world
                    .entity_mut(*e)
                    .insert(Visual(vec![(mesh, mat, iso_mat(iso))]));
            }
        }
        if members.is_empty() {
            continue;
        }
        let refs: Vec<(MeshId, &MeshData, MaterialId, Mat4)> = group_parts
            .iter()
            .map(|(a, b, c, d)| (*a, b, *c, *d))
            .collect();
        let group = r.register_part_group(&refs);
        app.world.entity_mut(vehicle).insert(VehicleGroup {
            group,
            fade: 0.0,
            members,
            frame,
            frame_inv: iso_mat(&frame_pose).inverse(),
            turrets,
        });
    }
}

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
fn shape_box(s: &Shape) -> Option<(fate_core::Vec3, fate_core::Vec3)> {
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
const CHASE_CLEARANCE_M: f32 = 0.3;

/// The chase sweep's step past a host collider it starts in or meets, m,
/// and the most steps it takes (a machine's parts are a few metres across).
const HOST_SWEEP_STEP_M: f32 = 0.25;
const HOST_SWEEP_STEPS: usize = 48;

/// A possessed host's chase camera (`data/chase_camera.ron`, FATE-53 QA).
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HostCamera {
    /// Distance behind the target, m.
    distance: f32,
    /// Height above the target, m.
    height: f32,
}

/// `data/chase_camera.ron`: the chase camera per possessed host.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HostCameras {
    #[allow(dead_code)]
    version: u32,
    /// By possessable id, then by vehicle id.
    hosts: std::collections::BTreeMap<String, HostCamera>,
}

fn host_cameras() -> &'static HostCameras {
    static C: std::sync::OnceLock<HostCameras> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        ron::from_str(include_str!("../../../data/chase_camera.ron"))
            .expect("data/chase_camera.ron is valid")
    })
}

/// Seconds of no input before the turntable turns by itself, and its rate.
const TURNTABLE_IDLE_S: f32 = 2.0;
const TURNTABLE_RAD_S: f32 = 0.3;

/// Client-side aim ray, enemy lock/nameplate linger and world-anchored damage
/// number tracker (FATE-143). Never mutates simulation state.
#[derive(Default)]
struct AimHudTracker {
    aim_point: fate_core::Vec3,
    aim_target: Option<fate_game::aim::AimTarget>,
    last_cam: Option<Camera>,
    last_aspect: f32,
    time_s: f32,
    tracked: std::collections::BTreeMap<Entity, TrackedEnemy>,
    hits: Vec<FloatingHit>,
    hit_seq: u32,
    last_hit_tick: u32,
}

struct TrackedEnemy {
    name: String,
    hp: f32,
    max_hp: f32,
    tier: u8,
    elite: bool,
    boss: bool,
    pos: fate_core::Vec3,
    top_y: f32,
    linger_s: f32,
    killed_age: Option<f32>,
}

struct FloatingHit {
    pos: fate_core::Vec3,
    value: u32,
    crit: bool,
    age: f32,
    drift_x: f32,
}

impl AimHudTracker {
    fn project(cam: &Camera, aspect: f32, pos: fate_core::Vec3) -> Option<(f32, f32)> {
        let vp = cam.view_proj(aspect);
        let c = vp * pos.extend(1.0);
        if c.w <= 0.01 {
            return None;
        }
        let ndc = c.truncate() / c.w;
        if ndc.x < -1.15 || ndc.x > 1.15 || ndc.y < -1.15 || ndc.y > 1.15 {
            return None;
        }
        Some((0.5 + 0.5 * ndc.x, 0.5 - 0.5 * ndc.y))
    }

    fn update(
        &mut self,
        world: &World,
        cam: &Camera,
        aspect: f32,
        dt: f32,
        player_vehicle: Option<Entity>,
    ) {
        let cfg = fate_game::aim::AimConfig::builtin();
        self.time_s += dt;
        self.last_cam = Some(*cam);
        self.last_aspect = aspect;

        let dir = (cam.target - cam.eye).normalize_or_zero();
        let mut excluded = Vec::new();
        if let Some(ve) = player_vehicle {
            excluded.push(ve);
        }
        let mut hit = fate_game::aim::cast_aim_ray(world, cam.eye, dir, cfg.aim_max_m, &excluded);

        // Client-side Sync aim-assist preview so lock/reticle follows the
        // deterministic sim snap when the alien has Sync chips.
        if !matches!(hit.target, fate_game::aim::AimTarget::Enemy(_))
            && let (Some(p), Some(aliens)) = (
                world.get_resource::<fate_game::physics::Physics>(),
                world.get_resource::<fate_game::ability_systems::Aliens>(),
            )
            && let Some(alien) = aliens.0.get(&0)
        {
            let cone = fate_game::ability_systems::sync_aim_cone_rad(&alien.totals);
            if cone > 0.0 {
                let mut living = Vec::new();
                for arch in world.archetypes().iter() {
                    for ae in arch.entities() {
                        let e = ae.id();
                        if let Some(hb) = world.get::<fate_game::weapons::Hitbox>(e)
                            && world
                                .get::<fate_game::ai::Drone>(e)
                                .is_none_or(|d| d.hp > 0.0)
                        {
                            living.push((e, hb));
                        }
                    }
                }
                if let Some((snapped, e)) = fate_game::aim::apply_sync_aim_assist(
                    p,
                    cam.eye,
                    dir,
                    cfg.aim_max_m,
                    cone,
                    living.into_iter(),
                ) {
                    hit.point = snapped;
                    hit.distance = snapped.distance(cam.eye);
                    hit.target = fate_game::aim::AimTarget::Enemy(e);
                }
            }
        }
        self.aim_point = hit.point;
        self.aim_target = Some(hit.target);

        for h in &mut self.hits {
            h.age += dt;
        }
        self.hits.retain(|h| h.age < cfg.hit_fade_s);

        let mut max_tick = self.last_hit_tick;
        let mut damaged_enemies: Vec<Entity> = Vec::new();
        if let Some(msgs) =
            world.get_resource::<bevy_ecs::message::Messages<fate_game::weapons::TargetHit>>()
        {
            for ev in msgs.iter_current_update_messages() {
                if ev.tick <= self.last_hit_tick {
                    continue;
                }
                max_tick = max_tick.max(ev.tick);
                damaged_enemies.push(ev.target);
                self.push_hit(ev.pos, ev.damage, false);
            }
        }
        if let Some(msgs) =
            world.get_resource::<bevy_ecs::message::Messages<fate_game::weapons::HitEvent>>()
        {
            for ev in msgs.iter_current_update_messages() {
                if ev.tick <= self.last_hit_tick {
                    continue;
                }
                max_tick = max_tick.max(ev.tick);
                self.push_hit(ev.pos, ev.damage, ev.damage >= 35.0);
            }
        }
        self.last_hit_tick = max_tick;

        let views = fate_game::aim::enemy_views(world);
        let locked_enemy = match hit.target {
            fate_game::aim::AimTarget::Enemy(e) => Some(e),
            _ => None,
        };
        let mut alive_set = std::collections::HashSet::new();
        for v in views {
            if v.hp > 0.0 {
                alive_set.insert(v.entity);
            }
            let is_locked = locked_enemy == Some(v.entity);
            let was_hit = damaged_enemies.contains(&v.entity);
            if is_locked || was_hit || self.tracked.contains_key(&v.entity) {
                let entry = self.tracked.entry(v.entity).or_insert(TrackedEnemy {
                    name: v.name.clone(),
                    hp: v.hp,
                    max_hp: v.max_hp,
                    tier: v.tier,
                    elite: v.elite,
                    boss: v.boss,
                    pos: v.pos,
                    top_y: v.top_y,
                    linger_s: cfg.lock_linger_s,
                    killed_age: None,
                });
                entry.hp = v.hp;
                entry.max_hp = v.max_hp;
                entry.pos = v.pos;
                entry.top_y = v.top_y;
                if is_locked || was_hit {
                    entry.linger_s = cfg.lock_linger_s;
                }
                if v.hp <= 0.0 && entry.killed_age.is_none() {
                    entry.killed_age = Some(0.0);
                }
            }
        }
        self.tracked.retain(|e, tr| {
            if !alive_set.contains(e) && tr.killed_age.is_none() {
                tr.hp = 0.0;
                tr.killed_age = Some(0.0);
            }
            if let Some(ka) = tr.killed_age.as_mut() {
                *ka += dt;
                *ka < cfg.kill_fade_s
            } else {
                if locked_enemy != Some(*e) {
                    tr.linger_s -= dt;
                }
                tr.linger_s > 0.0
            }
        });
    }

    fn push_hit(&mut self, pos: fate_core::Vec3, damage: f32, crit: bool) {
        let value = damage.round().max(1.0) as u32;
        const OFFSETS: [f32; 6] = [-0.022, 0.022, -0.012, 0.012, -0.032, 0.032];
        let drift_x = OFFSETS[(self.hit_seq as usize) % OFFSETS.len()];
        self.hit_seq = self.hit_seq.wrapping_add(1);
        self.hits.push(FloatingHit {
            pos,
            value,
            crit,
            age: 0.0,
            drift_x,
        });
        if self.hits.len() > 32 {
            self.hits.remove(0);
        }
    }
}

/// Systems installed on a built scenario, in place of its script.
pub type Install = Box<dyn FnOnce(&mut App)>;

/// A running demo scene.
pub struct Demo {
    /// The ECS app stepping the scenario.
    pub app: App,
    /// The garage roster's last view (FATE-98).
    roster_cache: garage_roster::ViewCache,
    /// Orbit controller, used in [`CameraMode::Orbit`].
    pub orbit: OrbitCamera,
    /// Current camera mode.
    pub mode: CameraMode,
    /// Chase camera controller (exposed for headless aiming captures, FATE-143).
    pub chase: ChaseCamera,
    /// The scene's chase distance and height while a possessed host's
    /// camera (`data/chase_camera.ron`) replaces them; `None` otherwise.
    chase_scene: Option<(f32, f32)>,
    /// The orbit view is the player's (switched to with the camera key):
    /// it keeps the chase view's aim framing (FATE-158). Scenes and
    /// captures that set the orbit themselves leave it off.
    pub orbit_framed: bool,
    /// The share of the orbit rig's boom shown (FATE-158): cut in at once
    /// when the world or the ground comes in, let back out smoothly.
    orbit_boom: Option<f32>,
    /// How far the own vehicle is faded round the reticle and round the
    /// locked target, 0..1 (FATE-158, eased).
    see_through: [f32; 2],
    pub(crate) focus: Option<Entity>,
    /// Draw tread meshes (FATE-135); off, they are left out as before the
    /// tread nodes were drawn (for the tread capture's cost comparison).
    pub(crate) draw_treads: bool,
    scenario: String,
    pub(crate) lighting_clock: Option<fate_render::day_night::Clock>,
    irradiance: Option<fate_render::irradiance::Grid>,
    /// The save, the solo store and the world store (FATE-136).
    persist: persist::ClientPersist,
    frame_ms: f64,
    /// The camera's forward on the last drawn frame: where the player aims
    /// the weapons (FATE-49).
    aim: fate_core::Vec3,
    /// Client-side aim ray, enemy lock/nameplates and floating damage numbers
    /// (FATE-143).
    aim_hud: AimHudTracker,
    /// The terrain of `terrain.*` scenes.
    pub terrain: Option<terrain_view::TerrainView>,
    /// The game's terrain, in scenarios that run it (`test.dig.drive`).
    pub game_terrain: Option<terrain_view::GameTerrainView>,
    /// The open world's foliage (FATE-128), in scenes that have it.
    pub foliage: foliage_view::FoliageView,
    /// The power cables between the open world's pylons (FATE-128).
    pub roadside: roadside_view::RoadsideView,
    /// The open world's ambient life (FATE-128): dust, leaves, birds and
    /// night glow, the client's alone.
    pub ambient: ambient_view::AmbientView,
    /// Last frame's camera eye, local (foliage gathers around it).
    last_eye: fate_core::Vec3,
    /// The open world's grass (FATE-128).
    pub grass: foliage_view::GrassView,
    /// Material for bodies spawned after the scene started (soil clumps).
    late_material: Option<MaterialId>,
    /// The `render.showcase` scene.
    pub showcase: Option<showcase::Showcase>,
    /// A `vfx.<id>` scene.
    pub vfx_view: Option<vfx_view::VfxView>,
    /// Effects from game `VfxEvent`s.
    pub vfx: fate_render::vfx::VfxManager,
    /// Building the scene's effects ahead of their first use (FATE-37).
    vfx_warm: VfxWarm,
    /// The baked meteor textures handed to the renderer (or failed).
    vfx_textures_given: Vec<fate_render::vfx::meteor::MeteorTexture>,
    /// For reports: when the VFX prewarm finished ([`clock_ms`]).
    pub vfx_warm_done_ms: Option<f64>,
    /// For reports: the VFX prewarm's longest frame, ms.
    pub vfx_warm_max_ms: f64,
    /// Draw the text overlay (off for captures).
    pub show_overlay: bool,
    /// The garage screen's camera, while it is open.
    pub turntable: Option<Turntable>,
    /// Draw panel dents (FATE-31); off only for before/after captures.
    pub dents: bool,
    /// Vehicles shown last frame without their glb yet (FATE-119): their
    /// part group fades in from primer when it arrives.
    model_waiting: std::collections::BTreeSet<Entity>,
    /// The impact-frame pass events trigger (FATE-49).
    impact_fx: fate_render::vfx::impact::ImpactFrame,
    /// Interactive Photo Mode (free camera, focal length & f-stop sliders, hide HUD).
    pub photo: fate_render::PhotoMode,
    /// Last rendered camera pose (used to seed Photo Mode on entry).
    pub last_camera: Camera,
    /// Real seconds of the frame being built.
    frame_dt: f32,
    /// Tracer effects (FATE-49), one per tracer round in flight, reused,
    /// with where each one's round was last frame.
    tracers: Vec<(fate_render::vfx::VfxHandle, Option<fate_core::Vec3>)>,
    /// Weapon parts whose gun is overheated, venting steam (FATE-49).
    venting: std::collections::BTreeSet<Entity>,
    /// Structures' glbs (FATE-98), loaded once each.
    structure_models: std::collections::BTreeMap<String, showcase::UploadedModel>,
    /// The mission completed during play since the client last asked
    /// ([`Demo::take_mission_finished`], FATE-53). A save that resumes a
    /// finished mission does not set it.
    mission_finished: bool,
    /// Keep the chase camera out of walls (playtest finding 12); off only
    /// for before/after captures.
    pub chase_collision: bool,
    /// The garage screen's stat deltas, kept between frames.
    garage_cache: garage_view::DeltaCache,
    /// Textured vehicle models by vehicle entity, to free them when a swap
    /// replaces the vehicle.
    art_groups: Vec<(Entity, PartGroupId)>,
    /// The audio mixer the platform's output pulls from (FATE-39).
    audio: Option<std::sync::Arc<std::sync::Mutex<fate_audio::Mixer>>>,
    /// Materials for [`Tint`] colours, by colour.
    tints: std::collections::BTreeMap<[u8; 3], MaterialId>,
    /// A unit cube with the rope and target-marker materials (FATE-125).
    crane_art: Option<(MeshId, MaterialId, MaterialId)>,
    /// Objective cues in the world (FATE-158): the targets, the ground
    /// rings and the dig path.
    pub cues: cue_view::CueView,
    /// `fate-tools cutscene-preview`: a timeline scrubbed over the frozen
    /// scene (FATE-37).
    pub preview: Option<CutscenePreview>,
    /// Letterbox bars, 0..1, eased in and out around cutscenes.
    letterbox: f32,
    /// The cutscene layer for the UI, updated every frame (FATE-37).
    pub cinema: fate_ui::cinema::CinemaState,
    /// Play mode with a menu open (title, pause, garage): the scene does not
    /// step, so the intro cutscene waits for Continue (FATE-37 playtest).
    pub paused: bool,
    /// A networked match (FATE-57 part 3): the scene steps under the
    /// session's prediction instead of the frame clock.
    pub net: Option<NetSession>,
}

/// A networked match: the protocol glue and the link to the server.
pub struct NetSession {
    /// Prediction, interpolation and the overlay's numbers.
    pub play: fate_net::netplay::NetPlay,
    /// WebTransport or the WebSocket fallback.
    pub link: Box<dyn fate_transport::Transport>,
    /// Why the link closed, once it has.
    pub closed: Option<String>,
    start_ms: f64,
}

impl NetSession {
    /// The server closed the link: the match is over, or the player was
    /// let go.
    pub fn is_closed(&self) -> bool {
        self.closed.is_some()
    }

    /// A session for a scene with `players` slots over `link`.
    pub fn new(players: usize, link: Box<dyn fate_transport::Transport>) -> Self {
        Self {
            play: fate_net::netplay::NetPlay::new(players, NET_HOLD),
            link,
            closed: None,
            start_ms: clock_ms(),
        }
    }

    /// The overlay lines, with the link's numbers.
    #[cfg(any(
        not(target_arch = "wasm32"),
        debug_assertions,
        feature = "net-diagnostics"
    ))]
    pub fn overlay(&self) -> String {
        let s = self.link.stats();
        let mut t = format!(
            "{}
link {:?} | {} KB in | loss {:.1} %",
            self.play.overlay().lines(),
            s.kind,
            s.bytes_in / 1000,
            s.loss * 100.0
        );
        if let Some(c) = &self.closed {
            t.push_str(&format!(
                "
closed: {c}"
            ));
        }
        t
    }
}

/// The input the activity server applies to every vehicle while the match
/// is not playing (`fate_server_activity::server::HOLD`).
pub const NET_HOLD: InputFrame = InputFrame {
    throttle: 0,
    brake: 255,
    steer: 0,
    buttons: fate_game::vehicle::BUTTON_HANDBRAKE,
    aim_yaw: 0,
    aim_pitch: 0,
    aim_range: 0,
};

/// A cutscene scrubbed by hand: the scene does not step, the camera and
/// subtitles follow the scrub time.
pub struct CutscenePreview {
    /// The timeline.
    pub timeline: &'static fate_game::cutscene::Timeline,
    /// Its anchor area.
    pub frame: fate_game::cutscene::AreaFrame,
    /// Scrub time, s.
    pub t: f32,
    /// Advancing in real time.
    pub playing: bool,
}

/// Play mode (FATE-38): the player's input for the next tick.
#[derive(Resource, Default)]
pub struct LiveInput(pub InputFrame);

/// Hands the renderer each ported effect's geometry as it arrives
/// (FATE-132: `assets/vfx/<id>.vfxgeo` streams like the vehicle models; on
/// native the renderer reads it from disk itself).
fn stream_vfx_geometry() {
    for id in fate_render::vfx::geometry_missing() {
        let Some(src) = fate_render::vfx::ported(id) else {
            continue;
        };
        if let assets::Fetch::Ready(bytes) = assets::file(&src.geometry_path()) {
            fate_render::vfx::provide_geometry(id, bytes.to_vec());
        }
    }
}

/// Milliseconds on a monotonic clock, for the start-up timeline (FATE-124):
/// `performance.now()` in a browser, time since first use natively.
pub fn clock_ms() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.performance())
            .map_or(0.0, |p| p.now())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        T0.get_or_init(std::time::Instant::now)
            .elapsed()
            .as_secs_f64()
            * 1e3
    }
}

/// Web per-frame budgets after the first frame, ms (FATE-124): terrain
/// chunks loaded beyond the synchronous ring, chunks meshed, and terrain
/// texture detail built. Slow devices then stream the world in over more
/// frames instead of dropping them.
#[cfg(target_arch = "wasm32")]
pub const WEB_LOAD_BUDGET_MS: f32 = 4.0;
/// See [`WEB_LOAD_BUDGET_MS`].
#[cfg(target_arch = "wasm32")]
pub const WEB_MESH_BUDGET_MS: f64 = 4.0;
/// See [`WEB_LOAD_BUDGET_MS`].
#[cfg(target_arch = "wasm32")]
pub const WEB_TEXTURE_BUDGET_MS: f64 = 4.0;

/// Wall-clock deadline from frame start for all web streaming work (far
/// chunk loads, glb preparation/upload, chunk meshing, terrain texture
/// detail), ms (FATE-131): leaves headroom for render encode/submit and
/// browser compositing so steady frames stay within the 16.7 ms budget.
#[cfg(target_arch = "wasm32")]
pub const WEB_FRAME_STREAM_DEADLINE_MS: f64 = 9.0;

#[cfg(target_arch = "wasm32")]
thread_local! {
    static FRAME_DEADLINE_MS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    static STREAM_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STREAM_STARVED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Records the start of a frame for the shared web streaming deadline.
#[cfg(target_arch = "wasm32")]
pub fn begin_frame_budget(t0: f64) {
    FRAME_DEADLINE_MS.with(|c| c.set(t0 + WEB_FRAME_STREAM_DEADLINE_MS));
}

/// Stops (or lets go on) all streaming, for frames that have one longer step
/// to do: attaching the save (FATE-65).
#[cfg(target_arch = "wasm32")]
pub fn hold_streaming(hold: bool) {
    STREAM_HELD.with(|h| h.set(hold));
}

/// Remaining streaming budget in this frame, capped at `cap_ms` (ms).
/// Returns `0.0` once the frame's wall-clock deadline has passed, except
/// after 15 consecutive starved frames where a 0.5 ms slice is allowed so
/// slow devices still make forward progress.
#[cfg(target_arch = "wasm32")]
pub fn stream_budget(cap_ms: f64) -> f64 {
    if STREAM_HELD.with(|h| h.get()) {
        return 0.0;
    }
    let left = FRAME_DEADLINE_MS.with(|c| c.get()) - clock_ms();
    if left > 0.0 {
        STREAM_STARVED.with(|s| s.set(0));
        left.min(cap_ms)
    } else {
        STREAM_STARVED.with(|s| {
            let n = s.get() + 1;
            if n >= 15 {
                s.set(0);
                0.5_f64.min(cap_ms)
            } else {
                s.set(n);
                0.0
            }
        })
    }
}

/// When a frame's work outside its callback stops, from the frame's start,
/// ms (FATE-65): building a scene behind the menu, unpacking assets. A menu
/// frame costs a few ms, so most of this is work.
#[cfg(target_arch = "wasm32")]
pub const WEB_FRAME_TASK_DEADLINE_MS: f64 = 11.5;

/// When this frame started; 0 before the first.
#[cfg(target_arch = "wasm32")]
pub fn frame_start() -> f64 {
    let deadline = FRAME_DEADLINE_MS.with(|c| c.get());
    (deadline - WEB_FRAME_STREAM_DEADLINE_MS).max(0.0)
}

/// Resolves in the next animation frame, after its callbacks.
#[cfg(target_arch = "wasm32")]
pub async fn next_frame() {
    let drawn = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.request_animation_frame(&resolve);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(drawn).await;
}

/// The rest of this frame for work outside its callback. Before the first
/// frame there is nothing to hold up: all of it.
#[cfg(target_arch = "wasm32")]
pub fn task_slice() -> fate_core::Slice {
    match frame_start() {
        0.0 => fate_core::Slice::WHOLE,
        t => fate_core::Slice::until(clock_ms, t + WEB_FRAME_TASK_DEADLINE_MS),
    }
}

/// Play mode: every tick's input and the state hash every 60 ticks, for
/// `fate-sim-run --inputs`.
#[derive(Resource)]
pub struct InputRecorder(pub InputLog);

fn live_inputs(
    live: Res<LiveInput>,
    tick: Res<Tick>,
    mut inputs: ResMut<CurrentInputs>,
    mut rec: ResMut<InputRecorder>,
) {
    rec.0.record(tick.0, live.0);
    inputs.0 = vec![live.0];
}

/// Records the runner's state hash (`fate_game::sim_host::tick_hash`) every
/// 60 ticks, at the end of the tick.
fn record_hashes(world: &mut World) {
    let tick = world.resource::<Tick>().0 + 1;
    if !tick.is_multiple_of(60) {
        return;
    }
    let hash = fate_game::sim_host::tick_hash(world, tick);
    world
        .resource_mut::<InputRecorder>()
        .0
        .hashes
        .push((tick, hash));
}

const PAINT: [[f32; 3]; 6] = [
    [0.80, 0.30, 0.06],
    [0.10, 0.36, 0.70],
    [0.75, 0.62, 0.10],
    [0.20, 0.55, 0.25],
    [0.62, 0.16, 0.30],
    [0.45, 0.47, 0.50],
];

/// A scene being built (FATE-65): what [`Demo::with_mode`] does in one go,
/// in steps, so that the web client can load it behind its title menu a few
/// milliseconds per frame. Whatever the slices, the steps and their order are
/// the same.
pub struct SceneLoad {
    id: String,
    seed: u64,
    play: bool,
    app: App,
    stage: LoadStage,
    scenario: Option<Box<dyn scenarios::Scenario>>,
    view: scenarios::SceneView,
    focus: Option<Entity>,
    tints: std::collections::BTreeMap<[u8; 3], MaterialId>,
    /// The match on the network it joins (FATE-57), if any.
    net: Option<NetSession>,
    /// What drives it instead of its script, if not the player (FATE-64).
    custom: Option<Install>,
    /// Time spent on the simulation's scene, the vehicles and props, and the
    /// terrain meshes, ms.
    spent: [f64; 3],
}

/// What [`SceneLoad`] does next.
enum LoadStage {
    /// The simulation's scene.
    Build(Option<Box<dyn scenarios::BuildSteps>>),
    /// The bodies still without a mesh.
    Bodies(Box<BodyMeshes>),
    Vehicles,
    /// The simulation's schedule, on the web: natively the first tick does it.
    #[cfg(target_arch = "wasm32")]
    Schedule,
    /// The terrain near the view; `None` in a scene without any.
    Terrain(Option<Box<terrain_view::GameTerrainView>>),
    /// Not one of the scenario registry's: [`Demo::with_mode`] makes it.
    #[cfg(target_arch = "wasm32")]
    Other,
}

/// The bodies to make meshes for, and the materials they share.
struct BodyMeshes {
    left: std::vec::IntoIter<(Entity, BodyShapes, Option<Tint>)>,
    art_parts: std::collections::BTreeSet<Entity>,
    ground: MaterialId,
    rubber: MaterialId,
    primer: MaterialId,
    paints: Vec<MaterialId>,
    painted: usize,
}

impl SceneLoad {
    /// Scene `id`; [`Demo::with_mode`] says what the others mean.
    #[cfg(target_arch = "wasm32")]
    pub fn new(id: &str, seed: u64, play: bool) -> Result<Self, String> {
        // A registered scenario with one of these prefixes (`world.sandbox`,
        // FATE-128) loads as a scenario.
        let other = ["terrain.", "world.", "vfx."]
            .iter()
            .any(|p| id.starts_with(p))
            && fate_game::scenarios::make(id).is_none();
        if other || id == "render.showcase" {
            return Ok(Self::at(id, seed, play, LoadStage::Other));
        }
        Self::scenario(id, seed, play)
    }

    fn at(id: &str, seed: u64, play: bool, stage: LoadStage) -> Self {
        Self {
            id: id.to_string(),
            seed,
            play,
            app: App::new(),
            stage,
            scenario: None,
            view: Default::default(),
            focus: None,
            tints: Default::default(),
            net: None,
            custom: None,
            spent: [0.0; 3],
        }
    }

    fn scenario(id: &str, seed: u64, play: bool) -> Result<Self, String> {
        let mut scenario = scenarios::make(id).ok_or_else(|| {
            let known: Vec<_> = scenarios::registry().iter().map(|s| s.0).collect();
            format!("unknown scene {id:?}; known: {}", known.join(", "))
        })?;
        let steps = scenario.steps(seed);
        Ok(Self {
            // How the scene frames itself (FATE-134: no per-scene table here).
            view: scenario.view(),
            scenario: Some(scenario),
            ..Self::at(id, seed, play, LoadStage::Build(steps))
        })
    }

    /// The scene of a networked match, stepped by `net`'s prediction.
    pub fn networked(id: &str, seed: u64, net: NetSession) -> Result<Self, String> {
        Ok(Self {
            net: Some(net),
            ..Self::scenario(id, seed, true)?
        })
    }

    /// All of it in one go.
    fn whole(mut self, r: &mut Renderer) -> Result<Demo, String> {
        loop {
            if let Some(demo) = self.step(r, &fate_core::Slice::WHOLE)? {
                return Ok(demo);
            }
        }
    }

    /// Goes on until `slice` is over; the demo once the scene is built.
    pub fn step(
        &mut self,
        r: &mut Renderer,
        slice: &fate_core::Slice,
    ) -> Result<Option<Demo>, String> {
        loop {
            let t0 = clock_ms();
            let phase = match self.stage {
                LoadStage::Build(_) => 0,
                LoadStage::Bodies(_) | LoadStage::Vehicles => 1,
                #[cfg(target_arch = "wasm32")]
                LoadStage::Schedule | LoadStage::Other => 0,
                LoadStage::Terrain(_) => 2,
            };
            let demo = self.next(r, slice)?;
            self.spent[phase] += clock_ms() - t0;
            if let Some(demo) = demo {
                if phase == 2 {
                    self.log(&demo);
                }
                return Ok(Some(demo));
            }
            if slice.over() {
                return Ok(None);
            }
        }
    }

    /// One stage, or what of it fits in `slice`.
    fn next(&mut self, r: &mut Renderer, slice: &fate_core::Slice) -> Result<Option<Demo>, String> {
        match &mut self.stage {
            #[cfg(target_arch = "wasm32")]
            LoadStage::Other => {
                return Demo::with_mode(r, &self.id, self.seed, self.play).map(Some);
            }
            LoadStage::Build(steps) => {
                let done = match (steps, self.scenario.as_mut()) {
                    (Some(s), _) => s.step(&mut self.app, slice),
                    (None, Some(s)) => {
                        s.build(&mut self.app, self.seed);
                        true
                    }
                    (None, None) => true,
                };
                if done {
                    self.built();
                    self.stage = LoadStage::Bodies(Box::new(self.bodies(r)));
                }
            }
            LoadStage::Bodies(l) => {
                let Some((e, b, tint)) = l.left.next() else {
                    self.stage = LoadStage::Vehicles;
                    return Ok(None);
                };
                let mut parts = Vec::new();
                for (k, (shape, iso)) in b.shapes.iter().enumerate() {
                    let Some(mesh) = MeshData::from_shape(shape) else {
                        continue;
                    };
                    let tinted = tint
                        .as_ref()
                        .and_then(|t| t.0.get(k).or(t.0.last()).copied())
                        .map(|c| tint_material(r, &mut self.tints, c));
                    let mat = match (b.kind, shape) {
                        _ if l.art_parts.contains(&e) => l.primer,
                        _ if tinted.is_some() => tinted.unwrap_or(l.ground),
                        (BodyKind::Fixed, _) => l.ground,
                        (_, Shape::Cylinder { .. }) => l.rubber,
                        _ => {
                            l.painted += 1;
                            l.paints[(l.painted - 1) % l.paints.len()]
                        }
                    };
                    let local = Mat4::from_rotation_translation(iso.rot, iso.pos);
                    parts.push((r.upload_mesh(&mesh), mat, local));
                }
                if b.kind == BodyKind::Dynamic && self.focus.is_none() {
                    self.focus = Some(e);
                }
                self.app.world.entity_mut(e).insert(Visual(parts));
            }
            LoadStage::Vehicles => {
                art_vehicles(r, &mut self.app);
                #[cfg(target_arch = "wasm32")]
                {
                    self.stage = LoadStage::Schedule;
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.look_at_terrain();
            }
            #[cfg(target_arch = "wasm32")]
            LoadStage::Schedule => {
                self.app.prepare();
                self.look_at_terrain();
            }
            LoadStage::Terrain(view) => {
                #[cfg(target_arch = "wasm32")]
                if view.is_some() && !r.prepare_terrain(slice) {
                    return Ok(None);
                }
                if let Some(v) = view.as_mut()
                    && !v.prime(r, &self.app, slice)
                {
                    return Ok(None);
                }
                let view = view.take();
                return Ok(Some(self.demo(r, view.map(|v| *v))));
            }
        }
        Ok(None)
    }

    fn look_at_terrain(&mut self) {
        let view = terrain_view::GameTerrainView::queued(&mut self.app);
        self.stage = LoadStage::Terrain(view.map(Box::new));
    }

    /// The scene is built: who drives it, and how the rest of its terrain
    /// loads.
    fn built(&mut self) {
        let app = &mut self.app;
        if self.play {
            app.world.init_resource::<CurrentInputs>();
            app.world.insert_resource(LiveInput::default());
            app.world
                .insert_resource(InputRecorder(InputLog::new(&self.id, self.seed)));
            // Networked, the session writes every player's inputs itself.
            if self.net.is_none() {
                app.fixed.add_systems((
                    live_inputs.in_set(fate_core::FixedPreUpdate),
                    record_hashes.after(fate_core::FixedPostUpdate),
                ));
            }
        } else if let Some(install) = self.custom.take() {
            self.scenario = None;
            install(app);
        } else if let Some(s) = self.scenario.take() {
            scenarios::script(app, s);
        }
        // On the web the rest of the 1 km terrain set loads within a time
        // budget per update; it only feeds rendering, so the simulation is
        // the same as a headless run (FATE-124).
        #[cfg(target_arch = "wasm32")]
        if let Some(mut t) = app.world.get_resource_mut::<fate_game::terrain::Terrain>() {
            t.residency.config.loads_per_update = usize::MAX;
            t.residency.config.far_budget = Some((clock_ms, WEB_LOAD_BUDGET_MS));
        }
        // Natively too (FATE-128): far loads and new columns' layers within
        // `client_budget_ms` per update, so streaming never stalls a frame.
        // Headless captures load everything, so a frame never depends on
        // how fast the machine streams.
        #[cfg(not(target_arch = "wasm32"))]
        if !showcase::WAIT_FOR_MODELS.load(std::sync::atomic::Ordering::Relaxed)
            && let Some(mut t) = app.world.get_resource_mut::<fate_game::terrain::Terrain>()
        {
            t.residency.config.far_budget =
                Some((clock_ms, fate_world::residency::client_budget().native));
        }
    }

    /// The bodies to make meshes for.
    fn bodies(&mut self, r: &mut Renderer) -> BodyMeshes {
        let app = &mut self.app;
        let ground = r.upload_material(&MaterialDesc {
            base_color: [0.34, 0.38, 0.30, 1.0],
            roughness: 0.9,
            metallic: 0.0,
            checker: 2.0,
            ..MaterialDesc::default()
        });
        let rubber = r.upload_material(&MaterialDesc {
            base_color: [0.03, 0.03, 0.035, 1.0],
            roughness: 0.75,
            metallic: 0.0,
            checker: 0.0,
            ..MaterialDesc::default()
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

        // Parts drawn from a glb wait for it in flat primer grey, as their
        // render shapes (FATE-119: the glb streams in on the web).
        let primer = r.upload_material(&MaterialDesc {
            roughness: 0.8,
            ..MaterialDesc::solid(fate_render::GraphicsTable::builtin().loading_primer)
        });
        let art_parts = art_part_set(&app.world);
        let mut q = app.world.query::<(Entity, &BodyShapes, Option<&Tint>)>();
        let bodies: Vec<(Entity, BodyShapes, Option<Tint>)> = q
            .iter(&app.world)
            .map(|(e, b, t)| (e, b.clone(), t.cloned()))
            .collect();
        BodyMeshes {
            left: bodies.into_iter(),
            art_parts,
            ground,
            rubber,
            primer,
            paints,
            painted: 0,
        }
    }

    fn log(&self, demo: &Demo) {
        let chunks = demo
            .app
            .world
            .get_resource::<fate_game::terrain::Terrain>()
            .map_or(0, |t| t.world.loaded());
        let [build, props, meshes] = self.spent;
        tracing::info!(
            "scene {} (ms): build {build:.0}, vehicles and props {props:.0}, terrain meshes {meshes:.0} ({chunks} chunks loaded)",
            self.id
        );
    }

    /// The demo, with everything built.
    fn demo(
        &mut self,
        r: &mut Renderer,
        mut game_terrain: Option<terrain_view::GameTerrainView>,
    ) -> Demo {
        let (id, view, focus) = (self.id.as_str(), &self.view, self.focus);
        let app = std::mem::replace(&mut self.app, App::new());
        let tints = std::mem::take(&mut self.tints);
        let chase_scene = view.chase;
        // The collider tint is a debug view; the mission shows plain ground.
        if let Some(g) = game_terrain.as_mut() {
            g.tint_colliders = !view.plain_ground;
        }
        let late_material = Some(r.upload_material(&MaterialDesc {
            roughness: 0.95,
            ..MaterialDesc::solid([0.30, 0.21, 0.13])
        }));
        Demo {
            app,
            roster_cache: Default::default(),
            orbit: view
                .orbit
                .map_or_else(OrbitCamera::default, |o| OrbitCamera {
                    target: o.target,
                    yaw: o.yaw,
                    pitch: o.pitch,
                    distance: o.distance,
                }),
            mode: if chase_scene {
                CameraMode::Chase
            } else {
                CameraMode::Orbit
            },
            chase: {
                let mut c = aim_chase_camera();
                if let Some(d) = view.chase_distance {
                    c.distance = d;
                }
                if let Some(h) = view.chase_height {
                    c.height = h;
                }
                if let Some(s) = view.chase_side {
                    c.side = s;
                }
                // A scene that places its own chase view (`SceneView::chase_at`,
                // the test and showcase scenes) looks at the body, as before
                // the aim framing: the look-ahead from a tall three-quarter
                // eye cuts the vehicle off at the frame's bottom (FATE-143).
                if view.chase_distance.is_some()
                    || view.chase_height.is_some()
                    || view.chase_side.is_some()
                {
                    c.look_ahead = 0.0;
                    c.look_up = SHOWCASE_LOOK_UP_M;
                }
                c
            },
            focus: chase_scene.then_some(focus).flatten(),
            draw_treads: true,
            scenario: id.to_string(),
            lighting_clock: (id == "world.sandbox").then(Default::default),
            irradiance: fate_render::irradiance::Grid::new(if id == "world.sandbox" {
                fate_render::irradiance::Tier::sandbox_default(r.backend())
            } else {
                fate_render::irradiance::Tier::platform_default()
            }),
            persist: persist::ClientPersist::new(id),
            frame_ms: 16.7,
            aim: fate_core::Vec3::NEG_Z,
            aim_hud: Default::default(),
            terrain: None,
            game_terrain,
            foliage: Default::default(),
            roadside: Default::default(),
            ambient: Default::default(),
            last_eye: fate_core::Vec3::ZERO,
            grass: Default::default(),
            late_material,
            showcase: None,
            vfx_view: None,
            vfx: Default::default(),
            show_overlay: true,
            turntable: None,
            dents: true,
            model_waiting: Default::default(),
            structure_models: Default::default(),
            mission_finished: false,
            tracers: Vec::new(),
            impact_fx: Default::default(),
            photo: Default::default(),
            last_camera: Camera::default(),
            frame_dt: 0.0,
            venting: Default::default(),
            vfx_warm: VfxWarm::FirstFrame,
            vfx_textures_given: Vec::new(),
            vfx_warm_done_ms: None,
            vfx_warm_max_ms: 0.0,
            chase_collision: true,
            chase_scene: None,
            orbit_framed: false,
            orbit_boom: None,
            see_through: [0.0; 2],
            garage_cache: Default::default(),
            art_groups: Vec::new(),
            audio: None,
            tints,
            crane_art: None,
            cues: Default::default(),
            preview: None,
            letterbox: 0.0,
            cinema: Default::default(),
            paused: false,
            net: self.net.take(),
        }
    }
}

impl Demo {
    /// Applies an explicit launch override. Online sessions use time sync.
    pub fn set_time(&mut self, option: fate_render::day_night::TimeOption) {
        self.lighting_clock = match option {
            fate_render::day_night::TimeOption::Preset(_) => None,
            fate_render::day_night::TimeOption::Clock(clock) => Some(clock),
        };
    }

    /// Sets the quality of the local illumination volume.
    pub fn set_irradiance(&mut self, tier: fate_render::irradiance::Tier) {
        self.irradiance = fate_render::irradiance::Grid::new(tier);
    }

    /// Builds scenario `id` with `seed` and uploads its meshes to `r`.
    pub fn new(r: &mut Renderer, id: &str, seed: u64) -> Result<Self, String> {
        Self::with_mode(r, id, seed, false)
    }

    /// A demo of scene `id` with nothing in it: what the web client's title
    /// menu runs on while the scene loads (FATE-65).
    pub fn empty(id: &str) -> Self {
        Self {
            app: App::new(),
            roster_cache: Default::default(),
            orbit: OrbitCamera::default(),
            mode: CameraMode::Orbit,
            chase: ChaseCamera::default(),
            focus: None,
            draw_treads: true,
            scenario: id.to_string(),
            lighting_clock: (id == "world.sandbox").then(Default::default),
            irradiance: fate_render::irradiance::Grid::new(
                fate_render::irradiance::Tier::platform_default(),
            ),
            persist: persist::ClientPersist::new(id),
            frame_ms: 16.7,
            aim: fate_core::Vec3::NEG_Z,
            aim_hud: Default::default(),
            terrain: None,
            game_terrain: None,
            foliage: Default::default(),
            roadside: Default::default(),
            ambient: Default::default(),
            last_eye: fate_core::Vec3::ZERO,
            grass: Default::default(),
            late_material: None,
            showcase: None,
            vfx_view: None,
            vfx: Default::default(),
            show_overlay: true,
            turntable: None,
            dents: true,
            model_waiting: Default::default(),
            structure_models: Default::default(),
            mission_finished: false,
            tracers: Vec::new(),
            impact_fx: Default::default(),
            photo: Default::default(),
            last_camera: Camera::default(),
            frame_dt: 0.0,
            venting: Default::default(),
            // Nothing to prewarm for.
            vfx_warm: VfxWarm::Done,
            vfx_textures_given: Vec::new(),
            vfx_warm_done_ms: None,
            vfx_warm_max_ms: 0.0,
            chase_collision: true,
            chase_scene: None,
            orbit_framed: false,
            orbit_boom: None,
            see_through: [0.0; 2],
            garage_cache: Default::default(),
            art_groups: Vec::new(),
            audio: None,
            tints: Default::default(),
            crane_art: None,
            cues: Default::default(),
            preview: None,
            letterbox: 0.0,
            cinema: Default::default(),
            paused: false,
            net: None,
        }
    }

    /// Like [`Demo::new`]; with `play`, the player's input drives the
    /// scenario instead of its script, and is recorded (FATE-38).
    pub fn with_mode(r: &mut Renderer, id: &str, seed: u64, play: bool) -> Result<Self, String> {
        // The client's own terrain views; a registered scenario of the same
        // prefix (`world.sandbox`, FATE-128) plays as a scenario.
        if (id.starts_with("terrain.") || id.starts_with("world."))
            && fate_game::scenarios::make(id).is_none()
        {
            return Self::terrain(r, id, seed);
        }
        if id == "render.showcase" {
            let (sc, orbit) = showcase::Showcase::new(r, seed);
            return Ok(Self {
                orbit,
                showcase: Some(sc),
                vfx_warm: VfxWarm::FirstFrame,
                ..Self::empty(id)
            });
        }
        if let Some(fx) = id.strip_prefix("vfx.") {
            let (view, orbit) =
                vfx_view::VfxView::new(r, fx).ok_or_else(|| format!("no ported effect {fx:?}"))?;
            // A dim, neutral night so effects read as they do in the library
            // previews (dark backdrop).
            let mut l = fate_render::Lighting::preset("dusk").unwrap_or_default();
            l.sky = fate_core::Vec3::new(0.012, 0.016, 0.03);
            l.horizon = fate_core::Vec3::new(0.035, 0.04, 0.055);
            l.ground = fate_core::Vec3::new(0.01, 0.01, 0.012);
            l.sun_color *= 0.25;
            l.fog_density = 0.0;
            l.height_fog.0 = 0.0;
            r.lighting = l;
            return Ok(Self {
                app: App::new(),
                roster_cache: Default::default(),
                orbit,
                mode: CameraMode::Orbit,
                chase: ChaseCamera::default(),
                focus: None,
                draw_treads: true,
                scenario: id.to_string(),
                lighting_clock: (id == "world.sandbox").then(Default::default),
                irradiance: fate_render::irradiance::Grid::new(
                    fate_render::irradiance::Tier::platform_default(),
                ),
                persist: persist::ClientPersist::new(id),
                frame_ms: 16.7,
                aim: fate_core::Vec3::NEG_Z,
                aim_hud: Default::default(),
                terrain: None,
                game_terrain: None,
                foliage: Default::default(),
                roadside: Default::default(),
                ambient: Default::default(),
                last_eye: fate_core::Vec3::ZERO,
                grass: Default::default(),
                late_material: None,
                showcase: None,
                vfx_view: Some(view),
                vfx: Default::default(),
                show_overlay: true,
                turntable: None,
                dents: true,
                model_waiting: Default::default(),
                structure_models: Default::default(),
                mission_finished: false,
                tracers: Vec::new(),
                impact_fx: Default::default(),
                photo: Default::default(),
                last_camera: Camera::default(),
                frame_dt: 0.0,
                venting: Default::default(),
                vfx_warm: VfxWarm::FirstFrame,
                vfx_textures_given: Vec::new(),
                vfx_warm_done_ms: None,
                vfx_warm_max_ms: 0.0,
                chase_collision: true,
                chase_scene: None,
                orbit_framed: false,
                orbit_boom: None,
                see_through: [0.0; 2],
                garage_cache: Default::default(),
                art_groups: Vec::new(),
                audio: None,
                tints: Default::default(),
                crane_art: None,
                cues: Default::default(),
                preview: None,
                letterbox: 0.0,
                cinema: Default::default(),
                paused: false,
                net: None,
            });
        }
        SceneLoad::scenario(id, seed, play)?.whole(r)
    }

    /// Like [`Demo::new`], with the systems `install` puts on the built
    /// scenario driving it instead of its script: the replay viewer's
    /// playback (FATE-64).
    pub fn with_install(
        r: &mut Renderer,
        id: &str,
        seed: u64,
        install: Install,
    ) -> Result<Self, String> {
        SceneLoad {
            custom: Some(install),
            ..SceneLoad::scenario(id, seed, false)?
        }
        .whole(r)
    }

    /// A networked match (FATE-57 part 3): scenario `id` with `seed`, as the
    /// server built it, stepped by `net`'s prediction from the player's live
    /// input.
    pub fn networked(
        r: &mut Renderer,
        id: &str,
        seed: u64,
        net: NetSession,
    ) -> Result<Self, String> {
        SceneLoad::networked(id, seed, net)?.whole(r)
    }

    /// A terrain-only scene (FATE-26, FATE-27): the test terrain around the
    /// origin, streamed by residency and meshed on the job pool.
    fn terrain(r: &mut Renderer, id: &str, seed: u64) -> Result<Self, String> {
        use fate_core::Vec3;
        // Rings smaller than the game's (256/512/1,024 m) keep the demo light
        // until the terrain shader and culling land (FATE-30).
        let small = [96.0, 192.0, 384.0];
        let g = fate_world::worldgen::Generator::new(seed);
        let abs = |w: fate_core::WorldPos| w.chunk.as_vec3() * fate_core::CHUNK_SIZE + w.local;
        let ford = abs(g.ford());
        let settle = abs(g.settlement());
        let road_yaw = (-settle.x).atan2(-settle.z);
        let (sx, sz) = terrain_view::TerrainView::SHOWCASE;
        // (focus x, z), camera yaw, pitch, distance, LOD tint, dig.
        let (at, yaw, pitch, distance, tint, dig) = match id {
            // The Dead Town and its surroundings.
            "terrain.test" => ((0.0, 0.0), 0.75, 0.5, 260.0, false, None),
            // Close on the crater, the trench and the rock pile.
            "terrain.crater" => ((sx, sz + 14.0), 0.35, 0.55, 32.0, false, None),
            // High above, chunks tinted by LOD: blue 0, green 1, orange 2.
            "terrain.lod" => ((0.0, 0.0), 0.3, 1.1, 480.0, true, None),
            // A shovel dig every 6 frames on the town's roads, with
            // edit-to-screen latency.
            "terrain.dig" => ((6.0, 6.0), 0.5, 0.6, 34.0, false, Some(6)),
            // The Dead Town up close: roads, houses, the gas station, wrecks.
            "world.spawn" => ((0.0, 0.0), 0.65, 0.62, 120.0, false, None),
            // The ford on the settlement road, looking along the road.
            "world.ford" => ((ford.x, ford.z), road_yaw + 0.5, 0.32, 55.0, false, None),
            // The settlement site at the end of the dirt road.
            "world.settlement" => ((settle.x, settle.z), road_yaw, 0.45, 110.0, false, None),
            _ => {
                return Err(format!(
                    "unknown scene {id:?}; terrain scenes: terrain.test, terrain.crater, terrain.lod, terrain.dig, world.spawn, world.ford, world.settlement"
                ));
            }
        };
        let rings = small;
        if tint {
            // Thin the fog so the LOD rings stay visible from above.
            r.lighting.fog_density = 0.0004;
            r.lighting.height_fog.0 = 0.0;
        }
        let mut view = terrain_view::TerrainView::new(seed, at, rings, tint, dig);
        view.prime(r);
        let o = view.origin_offset();
        let orbit = OrbitCamera {
            target: Vec3::new(at.0, view.ground(at.0, at.1), at.1) - o,
            yaw,
            pitch,
            distance,
        };
        Ok(Self {
            app: App::new(),
            roster_cache: Default::default(),
            orbit,
            mode: CameraMode::Orbit,
            chase: ChaseCamera::default(),
            focus: None,
            draw_treads: true,
            scenario: id.to_string(),
            lighting_clock: (id == "world.sandbox").then(Default::default),
            irradiance: fate_render::irradiance::Grid::new(
                fate_render::irradiance::Tier::platform_default(),
            ),
            persist: persist::ClientPersist::new(id),
            frame_ms: 16.7,
            aim: fate_core::Vec3::NEG_Z,
            aim_hud: Default::default(),
            terrain: Some(view),
            game_terrain: None,
            foliage: Default::default(),
            roadside: Default::default(),
            ambient: Default::default(),
            last_eye: fate_core::Vec3::ZERO,
            grass: Default::default(),
            late_material: None,
            showcase: None,
            vfx_view: None,
            vfx: Default::default(),
            show_overlay: true,
            turntable: None,
            dents: true,
            model_waiting: Default::default(),
            structure_models: Default::default(),
            mission_finished: false,
            tracers: Vec::new(),
            impact_fx: Default::default(),
            photo: Default::default(),
            last_camera: Camera::default(),
            frame_dt: 0.0,
            venting: Default::default(),
            vfx_warm: VfxWarm::FirstFrame,
            vfx_textures_given: Vec::new(),
            vfx_warm_done_ms: None,
            vfx_warm_max_ms: 0.0,
            chase_collision: true,
            chase_scene: None,
            orbit_framed: false,
            orbit_boom: None,
            see_through: [0.0; 2],
            garage_cache: Default::default(),
            art_groups: Vec::new(),
            audio: None,
            tints: Default::default(),
            crane_art: None,
            cues: Default::default(),
            preview: None,
            letterbox: 0.0,
            cinema: Default::default(),
            paused: false,
            net: None,
        })
    }

    /// Debug action (FATE-32): drops the next cargo item (small crate, large
    /// crate, pipe, barrel in turn) onto the lowest free spot in the first
    /// vehicle's bed, strapped or loose.
    pub fn load_cargo(&mut self, strapped: bool) {
        const ITEMS: [&str; 4] = [
            "cargo.crate_small",
            "cargo.crate_large",
            "cargo.pipe",
            "cargo.barrel",
        ];
        let n = self
            .app
            .world
            .get_resource::<fate_game::vehicle::Vehicles>()
            .and_then(|v| {
                v.0.first()?
                    .cargo
                    .as_ref()
                    .map(|c| c.manifest.entries.len())
            })
            .unwrap_or(0);
        if let Some(mut q) = self
            .app
            .world
            .get_resource_mut::<fate_game::cargo::CargoQueue>()
        {
            q.0.push(fate_game::cargo::LoadCargo {
                vehicle: 0,
                item_id: ITEMS[n % ITEMS.len()].into(),
                at: None,
                strapped,
            });
        }
    }

    /// Play mode: the input for the next ticks.
    pub fn set_live_input(&mut self, mut f: InputFrame) {
        // Encode the converged aim point relative to the vehicle's deterministic
        // reference eye (FATE-143); fall back to direction-only while flying as
        // a spark so possession aiming keeps working unchanged.
        let flying_spark = self
            .app
            .world
            .get_resource::<fate_game::spark::SparkState>()
            .and_then(|s| s.flying.as_ref())
            .is_some();
        if !flying_spark
            && self.aim_hud.aim_target.is_some()
            && let Some(v) = self.vehicle()
            && let Some(p) = self.app.world.get_resource::<fate_game::physics::Physics>()
            && fate_sim::PhysicsWorld::body_exists(&p.world, v.assembly.root)
        {
            let st = fate_sim::PhysicsWorld::body_state(&p.world, v.assembly.root);
            let cfg = fate_game::aim::AimConfig::builtin();
            (f.aim_yaw, f.aim_pitch, f.aim_range) =
                cfg.encode_aim_input(st.pos, st.rot, self.aim_hud.aim_point);
        } else {
            (f.aim_yaw, f.aim_pitch) = fate_game::weapons::aim_angles(self.aim);
            f.aim_range = 0;
        }
        if let Some(mut l) = self.app.world.get_resource_mut::<LiveInput>() {
            l.0 = f;
        }
    }

    /// In mission scenes, whether the mission is complete (after its outro).
    pub fn mission_complete(&self) -> Option<bool> {
        self.app
            .world
            .get_resource::<mission::MissionRun>()
            .map(|r| r.complete)
    }

    /// Whether the mission completed during play since the last call (not
    /// on resuming a finished save).
    pub fn take_mission_finished(&mut self) -> bool {
        std::mem::take(&mut self.mission_finished)
    }

    /// Whether the scenario runs on live input.
    pub fn playing(&self) -> bool {
        self.app.world.contains_resource::<LiveInput>()
    }

    /// Play mode: what was recorded so far.
    pub fn input_log(&self) -> Option<InputLog> {
        self.app
            .world
            .get_resource::<InputRecorder>()
            .map(|r| r.0.clone())
    }

    /// The player's vehicle: its entry in `Vehicles` (the possessed home
    /// vehicle when the scene has possession, else the first).
    fn vehicle(&self) -> Option<&fate_game::vehicle::VehicleEntry> {
        let vs = &self
            .app
            .world
            .get_resource::<fate_game::vehicle::Vehicles>()?
            .0;
        let home = self
            .app
            .world
            .get_resource::<fate_game::possess::Possession>()
            .map(|p| p.home);
        let own = self.net.as_ref().and_then(|n| n.play.own_entity());
        own.and_then(|o| vs.iter().find(|v| v.entity == o))
            .or_else(|| home.and_then(|h| vs.iter().find(|v| v.entity == h)))
            .or_else(|| vs.first())
    }

    /// A networked frame (FATE-57 part 3): takes in what arrived, predicts
    /// the ticks due from the live input, sends the inputs, and runs the
    /// frame schedule on the newest state.
    fn net_frame(&mut self, dt: f64) {
        let Some(net) = self.net.as_mut() else { return };
        let now_us = ((clock_ms() - net.start_ms) * 1000.0).max(0.0) as u64;
        for i in net.link.poll() {
            match i {
                fate_transport::Incoming::Datagram(d) => {
                    net.play.on_datagram(&mut self.app, &d, now_us)
                }
                fate_transport::Incoming::Event(e) => net.play.on_event(&mut self.app, &e),
                fate_transport::Incoming::Closed(why) => net.closed = Some(why),
            }
        }
        let live = self
            .app
            .world
            .get_resource::<LiveInput>()
            .map_or(NET_HOLD, |l| l.0);
        let before = self.app.tick().0;
        for d in net.play.frame(&mut self.app, now_us, dt as f32, live) {
            net.link.send_datagram(&d);
        }
        let ticks = self.app.tick().0.saturating_sub(before);
        // The cues are this player's, whatever slot the server gave them.
        let slot = net.play.own_entity().and_then(|e| {
            let d = self.app.world.get::<fate_game::vehicle::DriverInput>(e)?;
            Some(fate_game::activity::LocalSlot(d.0))
        });
        if let Some(slot) = slot {
            self.app.world.insert_resource(slot);
        }
        // The match's cues are the other vehicles (FATE-60).
        self.cues.own_vehicle = net.play.own_entity();
        if let Some(e) = net.play.own_entity()
            && let Some(v) = self
                .app
                .world
                .get_resource::<fate_game::vehicle::Vehicles>()
                .and_then(|vs| vs.0.iter().find(|v| v.entity == e))
        {
            self.focus = v.parts.first().copied();
        }
        *self.app.world.resource_mut::<fate_core::FrameTime>() = fate_core::FrameTime {
            frame_dt: dt,
            alpha: 1.0,
            ticks_this_frame: ticks,
        };
        self.app.frame.run(&mut self.app.world);
    }

    /// Possession (FATE-36): the current target's name, and the machine
    /// cooldown left as a fraction (0 when ready) and in seconds.
    pub fn possession_target(&self) -> (Option<String>, f32, f32) {
        let w = &self.app.world;
        let Some(p) = w.get_resource::<fate_game::possess::Possession>() else {
            return (None, 0.0, 0.0);
        };
        // While a spark flies (FATE-46) its nearest highlight is the target.
        let target = w
            .get_resource::<fate_game::spark::SparkState>()
            .and_then(|s| s.flying.as_ref())
            .map_or(p.target, |s| s.highlights.first().copied());
        let name = target.and_then(|t| {
            let d = w.get::<fate_game::possess::Possessable>(t)?;
            let n = d.def.trim_start_matches("possess.").replace('_', " ");
            let mut c = n.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect())
        });
        let tick = w.resource::<Tick>().0;
        let left = p.machine_ready_tick.saturating_sub(tick) as f32;
        // The longest machine cooldown (the forklift, a tool, has none).
        let full = fate_game::possess::library()
            .iter()
            .map(|d| d.cooldown_s)
            .fold(1.0, f32::max)
            * fate_core::TICK_HZ as f32;
        (
            name,
            (left / full).clamp(0.0, 1.0),
            left / fate_core::TICK_HZ as f32,
        )
    }

    /// How the player's vehicle stands with getting back on its wheels.
    pub fn self_right(&self) -> Option<fate_game::self_right::SelfRightStatus> {
        fate_game::self_right::status(&self.app.world, 0)
    }

    /// After a possession jump the camera follows the new host: a vehicle's
    /// frame part or the machine itself.
    fn follow_host(&mut self) {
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
    fn host_camera(&self) -> Option<HostCamera> {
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
    fn apply_host_camera(&mut self) {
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
    fn host_bodies(&self) -> Vec<fate_sim::BodyHandle> {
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
    fn rig_host(&self) -> Option<fate_core::orbit_rig::RigHost> {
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

    /// Toggles Photo Mode (free camera + cinema lens sliders + hide HUD).
    pub fn toggle_photo_mode(&mut self) {
        if self.photo.active {
            self.photo.exit();
        } else {
            self.photo.enter(self.last_camera);
        }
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
    fn orbit_rig_camera(&mut self, body: &fate_render::RigBody, dt: f32) -> Camera {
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
    fn update_see_through(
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
    fn in_machine(&self) -> bool {
        let w = &self.app.world;
        let Some(p) = w.get_resource::<fate_game::possess::Possession>() else {
            return false;
        };
        p.host != p.home
            && !w
                .get_resource::<fate_game::vehicle::Vehicles>()
                .is_some_and(|v| v.0.iter().any(|x| x.entity == p.host))
    }

    /// The player's vehicle's index in `Vehicles` (see [`Self::vehicle`]).
    fn vehicle_index(&self) -> usize {
        let e = self.vehicle().map(|v| v.entity);
        self.app
            .world
            .get_resource::<fate_game::vehicle::Vehicles>()
            .and_then(|vs| vs.0.iter().position(|v| Some(v.entity) == e))
            .unwrap_or(0)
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

    /// The focus body's velocity along its forward axis (−Z), m/s.
    pub fn forward_speed(&self) -> f32 {
        let Some(e) = self.focus else { return 0.0 };
        let (Some(cur), Some(prev)) = (
            self.app.world.get::<Transform>(e),
            self.app.world.get::<PrevTransform>(e),
        ) else {
            return 0.0;
        };
        let v = (cur.pos - prev.0.pos) * fate_core::TICK_HZ as f32;
        v.dot(cur.rot * fate_core::Vec3::NEG_Z)
    }

    /// The seed of this scene's generated world, for the map's terrain
    /// chart (FATE-146): scenes on the solo map (with a camp site) only.
    pub fn map_seed(&self) -> Option<u64> {
        let w = &self.app.world;
        w.get_resource::<fate_game::settlement::CampSite>()?;
        w.get_resource::<fate_game::terrain::Terrain>()
            .map(|t| t.world.seed)
    }

    /// What the map screen shows (FATE-146), in absolute metres: the
    /// objective, the sites, and the player's vehicle with its heading.
    /// Read only. No terrain: the client charts it ([`map_view::Chart`]).
    pub fn map_view(&self) -> fate_ui::map::MapView {
        use fate_ui::map::{MapView, Marker, MarkerKind};
        let origin = self
            .app
            .world
            .get_resource::<fate_core::WorldOrigin>()
            .copied()
            .unwrap_or_default();
        let to_abs = |v: fate_core::Vec3| v + origin.0.as_vec3() * fate_core::CHUNK_SIZE;
        let mut markers = Vec::new();
        let mut objective = None;
        let alpha = self.app.world.resource::<FrameTime>().alpha;
        if let Some(m) = mission::hud(&self.app.world, alpha) {
            objective = m.objective.clone().map(|o| (m.name.clone(), o));
            if let Some(at) = m.waypoint {
                let p = to_abs(at);
                markers.push(Marker {
                    kind: MarkerKind::Objective,
                    x: p.x,
                    z: p.z,
                });
            }
        }
        markers.extend(map_view::sites(&self.app.world));
        let player = self
            .focus
            .and_then(|e| self.app.world.get::<Transform>(e))
            .map(|t| {
                let f = t.rot * fate_core::Vec3::NEG_Z;
                let p = to_abs(t.pos);
                (p.x, p.z, f.x.atan2(-f.z))
            });
        MapView {
            markers,
            player,
            objective,
            ..Default::default()
        }
    }

    /// The activity HUD for this frame (FATE-62, FATE-63), in a networked
    /// match once the server has sent its activity record.
    pub fn activity_hud(
        &self,
        time: f32,
        board_open: bool,
    ) -> Option<fate_ui::activity::ActivityHud> {
        let net = self.net.as_ref()?;
        let state = net.play.activity().state()?;
        Some(activity_view::activity_hud(
            state,
            net.play.overlay().slot,
            net.play.overlay().server_tick,
            time,
            board_open,
        ))
    }

    /// The HUD for this frame (FATE-38): vehicle readouts and part health
    /// from the game; Phase 2 systems (weapons, abilities, enemies) show
    /// empty slots until they exist.
    pub fn hud(&self) -> fate_ui::hud::HudState {
        use fate_ui::hud::{AbilitySlot, HudState, PartBar, WeaponSlot};
        let mut h = HudState {
            radar_range: 120.0,
            integrity: 1.0,
            shield: 0.0,
            abilities: [
                AbilitySlot {
                    icon: "ability.pulse".into(),
                    name: "Pulse".into(),
                    charge: 0.0,
                },
                AbilitySlot {
                    icon: "ability.surge".into(),
                    name: "Surge".into(),
                    charge: 0.0,
                },
                AbilitySlot {
                    icon: "ability.possession".into(),
                    name: "Possession".into(),
                    charge: 1.0,
                },
            ],
            // The current vehicle's weapon mounts (FATE-109), filled in below.
            weapons: Vec::new(),
            // Only a mission has an objective (set below); test scenes show
            // none (QA finding, FATE-53).
            objective: None,
            ..Default::default()
        };
        if let Some(e) = self.focus
            && let Some(t) = self.app.world.get::<Transform>(e)
        {
            let f = t.rot * fate_core::Vec3::NEG_Z;
            h.heading = f.x.atan2(-f.z);
        }
        h.speed_kmh = self.forward_speed() * 3.6;
        // The alien's ability bar (FATE-51): cooldowns, dash charges and the
        // Super meter, from the player's alien and the vehicle's cell.
        if let Some(alien) = self
            .app
            .world
            .get_resource::<fate_game::ability_systems::Aliens>()
            .and_then(|a| a.0.get(&0))
        {
            let cell = self.vehicle().and_then(fate_game::ability_systems::cell_of);
            let tick = self.app.world.resource::<fate_core::Tick>().0 as u64;
            let (pulse, surge, meter) = fate_game::ability_systems::hud_charges(alien, cell, tick);
            h.abilities[0].charge = pulse;
            h.abilities[1].charge = surge;
            h.super_charge = meter;
        }
        // Only the mounts this vehicle has, labelled as in its file, each
        // with its weapon's live state (FATE-49) when one is fitted.
        let v = self.vehicle_index();
        let entity = self.vehicle().map(|e| e.entity);
        let arm = entity.and_then(|e| {
            self.app
                .world
                .get_resource::<fate_game::weapons::Armaments>()
                .and_then(|a| a.0.get(&e).cloned())
        });
        let shared = fate_game::weapons::WeaponsConfig::builtin().weapons.shared;
        let fitted_items = entity
            .and_then(|e| self.app.world.get::<fate_game::garage::Fitted>(e))
            .map(|f| f.0.clone())
            .unwrap_or_default();
        h.weapons = fate_game::garage::weapon_mounts(&self.app.world, v)
            .into_iter()
            .map(|m| {
                let live = arm
                    .as_ref()
                    .and_then(|a| a.mounts.iter().find(|x| x.anchor == m.anchor));
                let rarity = fitted_items
                    .get(&m.anchor)
                    .map_or("Common".to_string(), |i| format!("{:?}", i.rarity));
                match (live, &m.fitted) {
                    (Some(w), _) => weapon_slot(&m.label, w, &shared, rarity),
                    (None, Some(f)) => WeaponSlot {
                        label: m.label,
                        icon: "part.weapon_mount".into(),
                        name: fate_ui::garage::part_name(&f.part_id),
                        rarity,
                        ..Default::default()
                    },
                    (None, None) => WeaponSlot {
                        label: m.label,
                        name: "Empty".into(),
                        rarity: "Common".into(),
                        ..Default::default()
                    },
                }
            })
            .collect();
        h.active_weapon = arm.as_ref().map_or(0, |a| {
            // The HUD lists every mount; the armament only the fitted ones.
            a.mounts.get(a.active).map_or(0, |w| {
                h.weapons
                    .iter()
                    .position(|s| s.label == w.label)
                    .unwrap_or(0)
            })
        });
        // In a machine (the excavator, a pump, the crane's yard machines) the
        // weapon block is the machine's: none, so it hides (FATE-53 QA,
        // finding 7). The home vehicle's mounts come back on the jump home.
        if self.in_machine() {
            h.weapons.clear();
            h.active_weapon = 0;
        }
        if let Some(v) = self.vehicle() {
            let tel = &v.drive_telemetry;
            h.rpm = tel.rpm;
            h.gear = tel.gear;
            h.limp = tel.limp;
            // Full at the heat sustained rated power settles at (finding 10).
            h.heat = tel.heat_frac;
            h.cell_empty = tel.empty;
            if let Some((def, _)) = &v.drivetrain {
                h.rpm_max = def.engine.redline_rpm;
                h.charge = tel.charge_frac;
                h.charge_kwh = tel.charge_kwh;
            }
            // The range estimate and charging (FATE-97).
            if let Some(r) = self
                .app
                .world
                .get_resource::<fate_game::power::PowerState>()
                .and_then(|rs| rs.readout(v.entity))
            {
                h.range_km = r.range_km(tel.charge_kwh);
                h.charging = r.charging_kw > 0.0;
            }
            // The vehicle's model: its frame's glb (the HUD draws its
            // silhouette).
            let model = v
                .assembly
                .parts
                .first()
                .and_then(|p| p.visual.as_ref())
                .map(|(path, _)| path.clone());
            h.silhouette_model.clone_from(&model);
            let mut parts = Vec::new();
            let (mut sum, mut max) = (0.0, 0.0);
            for e in &v.parts {
                let (Some(hp), Some(slot)) = (
                    self.app.world.get::<fate_game::vehicle::PartHealth>(*e),
                    self.app.world.get::<fate_game::vehicle::PartSlot>(*e),
                ) else {
                    continue;
                };
                sum += hp.current.max(0.0);
                max += hp.max;
                let frac = (hp.current / hp.max.max(1.0)).clamp(0.0, 1.0);
                // The silhouette paints parts by their model node, from the
                // current vehicle's own mask (`tools/blender/topdown_all.sh`),
                // so only nodes of its model count.
                if let Some((path, node)) = v
                    .assembly
                    .parts
                    .get(slot.index)
                    .and_then(|p| p.visual.as_ref())
                    && Some(path) == model.as_ref()
                {
                    h.part_nodes.push((node.clone(), frac));
                }
                // One segment per visible part: skip the hidden internals.
                let kind = slot.part_id.split('.').next().unwrap_or("");
                if matches!(kind, "frame" | "panel" | "tire" | "bed" | "engine") {
                    let name = slot
                        .part_id
                        .rsplit('.')
                        .next()
                        .unwrap_or(&slot.part_id)
                        .replace('_', " ");
                    parts.push(PartBar {
                        name,
                        frac: (hp.current / hp.max.max(1.0)).clamp(0.0, 1.0),
                    });
                }
            }
            h.parts = parts;
            h.integrity = if max > 0.0 { sum / max } else { 1.0 };
        }
        self.site_blips(&mut h);
        self.mission_hud(&mut h);
        self.cue_hud(&mut h);
        self.crane_hud(&mut h);
        // Active weapon reticle, enemy lock/nameplates and floating damage
        // numbers (FATE-143).
        let aim_cfg = fate_game::aim::AimConfig::builtin();
        let locked = matches!(
            self.aim_hud.aim_target,
            Some(fate_game::aim::AimTarget::Enemy(_))
        );
        let flying_spark = self
            .app
            .world
            .get_resource::<fate_game::spark::SparkState>()
            .and_then(|s| s.flying.as_ref())
            .is_some();
        let active_mount = arm.as_ref().and_then(|a| a.mounts.get(a.active));
        let barrel_at = active_mount.and_then(|m| {
            let cam = self.aim_hud.last_cam.as_ref()?;
            let dist = self
                .aim_hud
                .aim_point
                .distance(m.muzzle_world)
                .clamp(5.0, aim_cfg.aim_max_m);
            AimHudTracker::project(
                cam,
                self.aim_hud.last_aspect,
                m.muzzle_world + m.barrel_dir * dist,
            )
        });
        h.reticle = if flying_spark {
            fate_ui::reticle::ReticleState {
                id: "possess".into(),
                locked,
                time_s: self.aim_hud.time_s,
                ..Default::default()
            }
        } else if let Some(m) = active_mount {
            let reload = (m.reload_left > 0.0 && m.profile.reload_s > 0.0)
                .then(|| (1.0 - m.reload_left / m.profile.reload_s).clamp(0.0, 1.0));
            let shortfall_frac =
                (m.shortfall_m > 0.0).then(|| (m.shortfall_m / aim_cfg.aim_max_m).clamp(0.0, 1.0));
            fate_ui::reticle::ReticleState {
                id: m.profile.reticle.clone(),
                spread_rad: m.profile.spread_rad(&shared),
                heat: (m.heat / shared.heat_capacity.max(1.0)).clamp(0.0, 1.0),
                reload,
                overheat_lock: m.lock_left > 0.0,
                locked,
                aligned: m.aligned,
                blocked: m.blocked,
                barrel_at,
                shortfall_frac,
                time_s: self.aim_hud.time_s,
            }
        } else {
            fate_ui::reticle::ReticleState {
                id: "mg_balanced".into(),
                locked,
                time_s: self.aim_hud.time_s,
                ..Default::default()
            }
        };
        if let Some(cam) = self.aim_hud.last_cam.as_ref() {
            let aspect = self.aim_hud.last_aspect;
            for tr in self.aim_hud.tracked.values() {
                // Bosses stay on the top-centre boss bar instead.
                if tr.boss {
                    continue;
                }
                let anchor = tr.pos + fate_core::Vec3::Y * tr.top_y;
                if let Some(at) = AimHudTracker::project(cam, aspect, anchor) {
                    let (alpha, killed) = match tr.killed_age {
                        Some(ka) => ((1.0 - ka / aim_cfg.kill_fade_s).clamp(0.0, 1.0), true),
                        None => (
                            (tr.linger_s / (aim_cfg.lock_linger_s * 0.4).max(0.2)).clamp(0.0, 1.0),
                            false,
                        ),
                    };
                    h.nameplates.push(fate_ui::hud::EnemyNameplate {
                        at,
                        name: tr.name.clone(),
                        frac: (tr.hp / tr.max_hp.max(1.0)).clamp(0.0, 1.0),
                        tier: tr.tier,
                        elite: tr.elite,
                        alpha,
                        killed,
                    });
                }
            }
            for fh in &self.aim_hud.hits {
                if let Some(at) = AimHudTracker::project(cam, aspect, fh.pos) {
                    h.hits.push(fate_ui::hud::HitNumber {
                        at,
                        value: fh.value,
                        crit: fh.crit,
                        age: fh.age,
                        drift_x: fh.drift_x,
                    });
                }
            }
        }
        h
    }

    /// The map's sites on the radar (FATE-146): the same markers, drawn
    /// small, for those within its range. Before the objective, so it
    /// draws on top.
    fn site_blips(&self, h: &mut fate_ui::hud::HudState) {
        let w = &self.app.world;
        let Some(t) = self.focus.and_then(|e| w.get::<Transform>(e)) else {
            return;
        };
        let origin = w
            .get_resource::<fate_core::WorldOrigin>()
            .copied()
            .unwrap_or_default();
        let me = t.pos + origin.0.as_vec3() * fate_core::CHUNK_SIZE;
        for m in map_view::sites(w) {
            let (dx, dz) = (m.x - me.x, m.z - me.z);
            if dx * dx + dz * dz <= h.radar_range * h.radar_range {
                h.blips.push(fate_ui::hud::Blip {
                    dx,
                    dz,
                    kind: fate_ui::hud::BlipKind::Site(m.kind),
                });
            }
        }
    }

    /// The crane's magnet prompt (FATE-125) while the player drives one:
    /// press E over a target to pick it up, hold E to drop what it holds.
    fn crane_hud(&self, h: &mut fate_ui::hud::HudState) {
        let w = &self.app.world;
        let vi = self.vehicle_index();
        let Some(rig) = fate_game::crane::rigs(w)
            .into_iter()
            .find(|r| r.vehicle == vi)
        else {
            return;
        };
        let Some(o) = fate_game::crane::overlays(w)
            .into_iter()
            .find(|o| o.crane == rig.entity)
        else {
            return;
        };
        let rules = fate_game::crane::CraneRules::builtin();
        let (verb, target, progress, press) = if o.holding {
            let ticks = w
                .get_resource::<fate_game::crane::Magnets>()
                .and_then(|m| m.interact_ticks.get(&rig.entity).copied())
                .unwrap_or(0);
            let need = (rules.drop_hold_s * fate_core::TICK_HZ as f32).max(1.0);
            (
                "Drop",
                "The load on the magnet",
                (ticks as f32 / need).min(1.0),
                false,
            )
        } else if o.target.is_some() {
            ("Magnet", "The item under the magnet", 0.0, true)
        } else {
            return;
        };
        h.prompt = Some(fate_ui::hud::Prompt {
            verb: verb.into(),
            target: target.into(),
            button: "E".into(),
            progress,
            cooldown: 0.0,
            cooldown_frac: 0.0,
            press,
        });
    }

    /// Debug and captures: puts `count` × `archetype` of `rarity` in the
    /// inventory (creating it in scenes without one), or `count` grams of a
    /// `mat.` material.
    pub fn give(&mut self, archetype: &str, rarity: fate_game::items::Rarity, count: u32) {
        let w = &mut self.app.world;
        if w.get_resource::<fate_game::items::Inventory>().is_none() {
            w.init_resource::<fate_game::items::Inventory>();
        }
        let mut inv = w.resource_mut::<fate_game::items::Inventory>();
        // A material (`mat.<name>`): `count` is grams.
        if archetype.starts_with("mat.") {
            *inv.materials.entry(archetype.to_string()).or_default() += count;
            return;
        }
        for _ in 0..count {
            inv.add_item(fate_game::items::ItemInstance {
                instance_id: 0,
                archetype: archetype.into(),
                rarity,
                perks: Vec::new(),
                health: 1.0,
                flags: 0,
            });
        }
    }

    /// Lets parts be swapped anywhere (the mission toolkit), for captures.
    pub fn set_field_toolkit(&mut self, on: bool) {
        self.app
            .world
            .insert_resource(fate_game::garage::FieldToolkit(on));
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

    /// The garage screen's view of the first vehicle (FATE-111).
    pub fn garage_view(&mut self, message: Option<String>) -> Option<fate_ui::garage::GarageView> {
        {
            let v = self.vehicle_index();
            garage_view::build_cached(&mut self.app.world, v, message, &mut self.garage_cache)
        }
    }

    /// Fits a card from the garage screen, then rebuilds the vehicle's
    /// textured model (the swap respawned it).
    pub fn equip(
        &mut self,
        r: &mut Renderer,
        slot: &str,
        card: &fate_ui::garage::PartCard,
    ) -> Result<String, String> {
        let v = self.vehicle_index();
        let msg = garage_view::equip(&mut self.app.world, v, slot, card)?;
        // A garage vehicle keeps the swap in its record (FATE-98).
        fate_game::garage::sync_to_garage(&mut self.app.world, v);
        self.refresh_vehicles(r);
        Ok(msg)
    }

    /// The weapons' effects the game does not send as events (FATE-49):
    /// a plasma-bolt on every tracer round in flight (one in three), and
    /// steam from a gun while it is locked by an overheat.
    fn weapon_fx(&mut self) {
        use fate_core::vfx::{VfxEvent, VfxKind};
        let rounds: Vec<(fate_core::Vec3, fate_core::Vec3)> = self
            .app
            .world
            .get_resource::<fate_game::weapons::Projectiles>()
            .map(|p| {
                p.0.iter()
                    .filter(|r| r.tracer)
                    .map(|r| (r.pos, r.vel))
                    .collect()
            })
            .unwrap_or_default();
        // One tracer per round. A round crosses a 25 m range in about two
        // ticks (15 m a tick), so the dart is drawn stretched over the
        // stretch of its path the round covered in the last tick, ending
        // where the round is between ticks: a streak, as a tracer reads. When
        // its round lands the instance fades out where it was (the sim's
        // sparks mark the hit).
        // The pool keeps live instances (plasma-bolt fades in over 0.35 s):
        // new ones skip the fade-in, and spare ones are parked at zero scale.
        let alpha = self
            .app
            .world
            .get_resource::<fate_core::FrameTime>()
            .map_or(1.0, |t| t.alpha);
        let dt = fate_core::DT_F64 as f32;
        for k in rounds.len()..self.tracers.len() {
            let (h, last) = self.tracers[k];
            if let (Some(_), Some(e)) = (last, self.vfx.get_mut(h)) {
                fate_render::vfx::Vfx::stop(e);
                // A fresh instance takes its place in the pool.
                self.tracers[k].0 = fate_render::vfx::VfxHandle::NONE;
            }
            self.tracers[k].1 = None;
        }
        for k in 0..self.tracers.len() {
            if (self.tracers[k].0 == fate_render::vfx::VfxHandle::NONE
                || self.vfx.get_mut(self.tracers[k].0).is_none())
                && let Some(h) = self.vfx.spawn("plasma-bolt", Mat4::ZERO, 1.0)
            {
                if let Some(e) = self.vfx.get_mut(h) {
                    fate_render::vfx::Vfx::update(e, 0.4);
                }
                self.tracers[k].0 = h;
            }
        }
        while self.tracers.len() < rounds.len() {
            let Some(h) = self.vfx.spawn("plasma-bolt", Mat4::ZERO, 1.0) else {
                break;
            };
            if let Some(e) = self.vfx.get_mut(h) {
                fate_render::vfx::Vfx::update(e, 0.4);
            }
            self.tracers.push((h, None));
        }
        for k in 0..self.tracers.len() {
            let (h, _) = self.tracers[k];
            let Some(e) = self.vfx.get_mut(h) else {
                continue;
            };
            match rounds.get(k) {
                Some((pos, vel)) => {
                    // The head between ticks, and the streak behind it.
                    let head = *pos - *vel * (dt * (1.0 - alpha));
                    let tail = head - *vel * dt;
                    e.transform = Mat4::from_rotation_translation(
                        fate_core::Quat::from_rotation_arc(
                            fate_core::Vec3::X,
                            vel.normalize_or(fate_core::Vec3::NEG_Z),
                        ),
                        (head + tail) * 0.5,
                    );
                    e.stretch = (head.distance(tail) / TRACER_LIBRARY_LEN_M).max(1.0);
                    self.tracers[k].1 = Some(*pos);
                }
                None => e.transform = Mat4::ZERO,
            }
        }
        // Overheat: steam from the weapon while its lock lasts.
        let mut locked: Vec<(Entity, fate_core::Vec3)> = Vec::new();
        if let (Some(arms), Some(vs)) = (
            self.app
                .world
                .get_resource::<fate_game::weapons::Armaments>(),
            self.app
                .world
                .get_resource::<fate_game::vehicle::Vehicles>(),
        ) {
            for (ve, arm) in &arms.0 {
                let Some(entry) = vs.0.iter().find(|v| v.entity == *ve) else {
                    continue;
                };
                for m in arm.mounts.iter().filter(|m| m.lock_left > 0.0) {
                    let Some(pe) = entry.parts.get(m.part).copied() else {
                        continue;
                    };
                    let Some(t) = self.app.world.get::<Transform>(pe) else {
                        continue;
                    };
                    locked.push((pe, t.pos + t.rot * m.pivot));
                }
            }
        }
        let tick = self.app.world.resource::<fate_core::Tick>().0;
        for (pe, pos) in &locked {
            if self.venting.insert(*pe) {
                self.vfx.handle_event(&VfxEvent {
                    kind: VfxKind::RadiatorSteam,
                    pos: *pos,
                    normal: fate_core::Vec3::Y,
                    intensity: 0.4,
                    attach: Some(*pe),
                    tick,
                });
            }
            self.vfx.follow(*pe, *pos);
        }
        let cooled: Vec<Entity> = self
            .venting
            .iter()
            .filter(|e| !locked.iter().any(|(l, _)| l == *e))
            .copied()
            .collect();
        for pe in cooled {
            self.venting.remove(&pe);
            self.vfx.handle_event(&VfxEvent {
                kind: VfxKind::Stop,
                pos: fate_core::Vec3::ZERO,
                normal: fate_core::Vec3::Y,
                intensity: 0.0,
                attach: Some(pe),
                tick,
            });
        }
    }

    /// Gives each structure entity (FATE-98) its glb node's textured
    /// draws in place of its collision boxes, once the glb is here (it
    /// streams in on the web; until then the boxes show).
    fn draw_structures(&mut self, r: &mut Renderer) {
        use fate_game::structure::StructureModel;
        let todo: Vec<(Entity, StructureModel)> = {
            let mut q = self
                .app
                .world
                .query_filtered::<(Entity, &StructureModel), Without<StructureDrawn>>();
            q.iter(&self.app.world)
                .map(|(e, m)| (e, m.clone()))
                .collect()
        };
        for (e, m) in todo {
            if !self.structure_models.contains_key(&m.model) {
                let Some(loaded) = showcase::UploadedModel::load(r, &m.model) else {
                    continue;
                };
                self.structure_models.insert(m.model.clone(), loaded);
            }
            let model = &self.structure_models[&m.model];
            let Some(draws) = model.draws.get(&m.node) else {
                continue;
            };
            let local = iso_mat(&m.local);
            let mut parts: Vec<(MeshId, MaterialId, Mat4)> = draws
                .iter()
                .map(|(mesh, mat)| (*mesh, *mat, local))
                .collect();
            let mut track: Vec<Option<usize>> = vec![None; parts.len()];
            let mut wheel: Vec<Option<(usize, f32)>> = vec![None; parts.len()];
            // The excavator's treads (FATE-135): its tread nodes are its
            // node's children in the glb, drawn with it at their pose
            // relative to it, and marked as treads.
            let tracked = self
                .app
                .world
                .get::<fate_game::excavator::Excavator>(e)
                .is_some();
            if tracked && let Some(own) = model.model.nodes.get(&m.node) {
                let look = &fate_game::excavator::ExcavatorRules::builtin().treads;
                for (i, n) in look.nodes.iter().enumerate() {
                    let (Some(node), Some(d)) = (model.model.nodes.get(n), model.draws.get(n))
                    else {
                        continue;
                    };
                    let rel = local * own.world.inverse() * node.world;
                    for (mesh, mat) in d {
                        parts.push((*mesh, *mat, rel));
                        track.push(Some(i));
                        wheel.push(None);
                    }
                }
                // The running gear turns with its tread (FATE-135).
                for (i, names) in look.wheels.iter().enumerate() {
                    for n in names {
                        let (Some(node), Some(d)) = (model.model.nodes.get(n), model.draws.get(n))
                        else {
                            continue;
                        };
                        let rel = local * own.world.inverse() * node.world;
                        let radius = wheel_radius(node);
                        for (mesh, mat) in d {
                            parts.push((*mesh, *mat, rel));
                            track.push(None);
                            wheel.push((radius > 0.0).then_some((i, radius)));
                        }
                    }
                }
            }
            // A world loot cache's moving parts (FATE-128): child nodes,
            // drawn at their rest pose and swung open by `pose_caches`.
            let mut cache_parts = Vec::new();
            if let Some(c) = self.app.world.get::<fate_game::world_caches::Cache>(e)
                && let Some(def) = fate_game::world_caches::kind_def(c.kind)
                && let Some(own) = model.model.nodes.get(&m.node)
            {
                for part in &def.parts {
                    let (Some(node), Some(d)) = (
                        model.model.nodes.get(&part.node),
                        model.draws.get(&part.node),
                    ) else {
                        continue;
                    };
                    let rel = local * own.world.inverse() * node.world;
                    for (mesh, mat) in d {
                        cache_parts.push((parts.len(), part.clone(), rel));
                        parts.push((*mesh, *mat, rel));
                        track.push(None);
                        wheel.push(None);
                    }
                }
            }
            // A Scrapyard prop's moving parts (FATE-62): child nodes drawn
            // at their angle about their hinge (a part hung from another
            // turns with it).
            if let Some(yp) = self.app.world.get::<fate_game::yard_props::YardParts>(e)
                && let Some(own) = model.model.nodes.get(&m.node)
            {
                let base = local * own.world.inverse();
                // A part's turn in the model frame, with every part it
                // hangs from (cab, then boom, then magnet).
                let pose = |name: &str| -> Option<Mat4> {
                    let mut m = Mat4::IDENTITY;
                    let mut at = Some(name.to_string());
                    let mut hops = 0;
                    while let Some(n) = at {
                        let part = yp.0.iter().find(|p| p.node == n)?;
                        let node = model.model.nodes.get(&n)?;
                        m = node.world * Mat4::from_quat(part.turn()) * node.world.inverse() * m;
                        at = part.parent.clone();
                        hops += 1;
                        if hops > 8 {
                            break;
                        }
                    }
                    Some(m)
                };
                for part in &yp.0 {
                    let (Some(node), Some(d)) = (
                        model.model.nodes.get(&part.node),
                        model.draws.get(&part.node),
                    ) else {
                        continue;
                    };
                    let mut m4 = Mat4::from_quat(part.turn());
                    m4 = node.world * m4;
                    if let Some(parent) = part.parent.as_deref().and_then(pose) {
                        m4 = parent * m4;
                    }
                    let rel = base * m4;
                    for (mesh, mat) in d {
                        parts.push((*mesh, *mat, rel));
                        track.push(None);
                        wheel.push(None);
                    }
                }
            }
            let mut ent = self.app.world.entity_mut(e);
            ent.insert((Visual(parts), StructureDrawn));
            if !cache_parts.is_empty() {
                ent.insert(CacheDrawn(cache_parts));
            }
            if track.iter().any(Option::is_some) {
                ent.insert(Treads {
                    track,
                    wheel,
                    scroll_m: [0.0; 2],
                });
            }
        }
    }

    /// Swings each drawn cache's moving parts (FATE-128): shut until it has
    /// been scavenged, then open.
    fn pose_caches(&mut self) {
        use fate_game::scavenge::SalvageNode;
        use fate_game::world_caches::{Cache, part_turn};
        let mut q = self
            .app
            .world
            .query::<(&SalvageNode, &CacheDrawn, &mut Visual)>();
        for (n, drawn, mut vis) in q.iter_mut(&mut self.app.world) {
            let open = Cache::open(n);
            for (i, part, rest) in &drawn.0 {
                if let Some(v) = vis.0.get_mut(*i) {
                    v.2 = *rest * Mat4::from_quat(part_turn(part, open));
                }
            }
        }
    }

    /// Draws each Hollow drone (FATE-50 part 2) with its kind's glb in
    /// place of its ball, once the glb is here (it streams in on the web),
    /// and poses its moving parts every frame: rotors spin, Wasp arms bank
    /// into the flight direction, Skitter legs walk with the ground covered.
    fn draw_drones(&mut self, r: &mut Renderer) {
        use fate_game::ai::{Drone, HollowFile, anim};
        let Some(rules) = self.app.world.get_resource::<HollowFile>().cloned() else {
            return;
        };
        let todo: Vec<(Entity, usize)> = {
            let mut q = self
                .app
                .world
                .query_filtered::<(Entity, &Drone), Without<DroneDrawn>>();
            q.iter(&self.app.world).map(|(e, d)| (e, d.kind)).collect()
        };
        for (e, kind) in todo {
            let Some(path) = rules.kinds.get(kind).and_then(|k| k.model.clone()) else {
                continue;
            };
            if !self.structure_models.contains_key(&path) {
                let Some(loaded) = showcase::UploadedModel::load(r, &path) else {
                    continue;
                };
                self.structure_models.insert(path.clone(), loaded);
            }
            let model = &self.structure_models[&path];
            let mut nodes = Vec::new();
            let mut draws = Vec::new();
            for (name, node) in &model.model.nodes {
                if name.starts_with("COL_") || name.starts_with("ANCHOR_") {
                    continue;
                }
                let Some(d) = model.draws.get(name) else {
                    continue;
                };
                for (mesh, mat) in d {
                    draws.push((nodes.len(), *mesh, *mat));
                }
                nodes.push((name.clone(), node.world));
            }
            self.app
                .world
                .entity_mut(e)
                .insert(DroneDrawn { nodes, draws });
        }
        let time_s =
            self.app.world.resource::<fate_core::Tick>().0 as f32 / fate_core::TICK_HZ as f32;
        let mut q = self.app.world.query::<(&Drone, &DroneDrawn, &mut Visual)>();
        for (d, drawn, mut vis) in q.iter_mut(&mut self.app.world) {
            let Some(def) = rules.kinds.get(d.kind) else {
                continue;
            };
            let poses = anim::node_poses(def, d, time_s, &drawn.nodes);
            vis.0 = drawn
                .draws
                .iter()
                .map(|(i, mesh, mat)| (*mesh, *mat, poses[*i].1))
                .collect();
        }
    }

    /// Whether the player is within reach of a workbench (FATE-136): the
    /// workbench screen opens from here.
    pub fn at_workbench(&mut self) -> bool {
        let Some(root) = self.vehicle().map(|v| v.assembly.root) else {
            return false;
        };
        let pos = {
            use fate_sim::PhysicsWorld as _;
            self.app
                .world
                .resource::<fate_game::physics::Physics>()
                .world
                .body_state(root)
                .pos
        };
        let reach = fate_game::craft::CraftRules::builtin().workbench_radius_m;
        let mut q = self.app.world.query::<&fate_game::garage::Workbench>();
        q.iter(&self.app.world)
            .any(|w| (w.pos - pos).length_squared() <= reach * reach)
    }

    /// Runs `f` on the world and the solo store, when one is attached
    /// (captures and tests set up an account's state through it).
    pub fn with_meta<R>(
        &mut self,
        f: impl FnOnce(&mut World, &mut dyn fate_game::garage::store::MetaCall) -> R,
    ) -> Option<R> {
        let m = self.persist.meta()?;
        Some(f(&mut self.app.world, m))
    }

    /// The scripted workbench account (FATE-136), for captures on both
    /// clients: the scene's own script runs first (900 ticks), then a
    /// pre-store save with three Uncommon armour sheets (three perks) and
    /// materials is imported into a solo store in memory, the three are
    /// dismantled through the store (the pattern unlocks with their perks),
    /// and the Water Works is contributed (the Smelter). Returns the row of
    /// the Uncommon armour sheet's pattern offer on the workbench screen.
    pub fn seed_workbench_account(&mut self) -> Result<usize, String> {
        use fate_game::garage::store::{Keys, StoreGarage};
        use fate_game::items::{ItemInstance, PerkRoll};
        use fate_game::save::MemoryStore;
        self.app.step_ticks(900);
        let mut inv = self.app.world.resource::<Inventory>().clone();
        for p in [
            "perk.panel.hardened",
            "perk.panel.light_alloy",
            "perk.panel.composite",
        ] {
            inv.add_item(ItemInstance {
                instance_id: 0,
                archetype: "panel.armour_sheet".into(),
                rarity: fate_meta::Rarity::Uncommon,
                perks: vec![PerkRoll {
                    column: 0,
                    perk_id: p.into(),
                }],
                health: 1.0,
                flags: 0,
            });
        }
        for (m, g) in [
            ("mat.scrap_steel", 260_000),
            ("mat.copper_wire", 46_000),
            ("mat.polymer", 25_000),
            ("mat.aluminium", 10_000),
        ] {
            *inv.materials.entry(m.into()).or_default() += g;
        }
        let mut save = fate_game::save::SaveFile::new(inv);
        save.meta_imported = false;
        let mut saves = MemoryStore::default();
        saves
            .store(&self.save_slot(), &save)
            .map_err(|e| e.to_string())?;
        self.attach_save(Box::new(saves))?;
        self.attach_meta(
            Box::new(solo_meta::SlotStorage::new(
                Box::new(MemoryStore::default()),
                "profile-0",
            )),
            "profile-0",
        )?;
        self.with_meta(|w, m| -> Result<(), String> {
            let sheets: Vec<u64> = w
                .resource::<Inventory>()
                .items
                .iter()
                .filter(|i| {
                    i.archetype == "panel.armour_sheet" && i.rarity == fate_meta::Rarity::Uncommon
                })
                .map(|i| i.instance_id)
                .collect();
            if sheets.len() < 3 {
                return Err(format!("imported {} sheets", sheets.len()));
            }
            let local = fate_game::inventory_store::local(w);
            w.resource_scope(|w, mut g: Mut<fate_game::garage::Garage>| {
                let mut inv = w.resource_mut::<Inventory>();
                let mut sg = StoreGarage {
                    garage: &mut g,
                    inventory: &mut inv,
                    cx: fate_game::garage::roster::Context {
                        rules: fate_game::garage::GarageRules::builtin(),
                        lib: fate_game::garage::library(),
                        tier: 0,
                    },
                    store: m,
                    keys: Keys::solo(),
                    local,
                };
                for id in &sheets[..3] {
                    sg.dismantle(*id).map_err(|e| format!("dismantle: {e}"))?;
                }
                Ok::<(), String>(())
            })?;
            let (_, catalog, _) = fate_game::meta_bridge::solo_parts();
            let project = fate_meta::ProjectId::of("project.water_works");
            let mats: Vec<(fate_meta::MaterialId, u32)> = catalog.projects[&project]
                .needs
                .iter()
                .map(|(m, g)| (*m, *g as u32))
                .collect();
            let req = m.next_req();
            m.call(fate_meta::wire::Call::Contribute { req, project, mats })
                .map_err(|e| format!("contribute: {e}"))?;
            fate_game::inventory_store::refresh_world(w, m).map_err(|e| e.to_string())?;
            Ok(())
        })
        .ok_or("no solo store")??;
        let mut st = workbench_view::WorkbenchState::default();
        let v = self.workbench_view(&mut st);
        v.crafts
            .iter()
            .position(|c| c.pattern && c.name.contains("Armour") && c.rarity == "Uncommon")
            .ok_or_else(|| "no Uncommon armour sheet offer".into())
    }

    /// The workbench screen's view (FATE-136).
    pub fn workbench_view(
        &mut self,
        state: &mut workbench_view::WorkbenchState,
    ) -> fate_ui::workbench::WorkbenchView {
        let v = self.vehicle_index();
        let store = self
            .persist
            .meta()
            .map(|m| m as &mut dyn fate_game::garage::store::MetaCall);
        state.view(&mut self.app.world, v, store)
    }

    /// Carries out a workbench screen event through the store (FATE-136).
    pub fn workbench_event(
        &mut self,
        state: &mut workbench_view::WorkbenchState,
        event: &fate_ui::workbench::WorkbenchEvent,
    ) {
        let store = self
            .persist
            .meta()
            .map(|m| m as &mut dyn fate_game::garage::store::MetaCall);
        state.apply(&mut self.app.world, event, store);
    }

    /// Whether the player's vehicle is on a garage pad (FATE-98): the
    /// roster opens from here.
    pub fn at_garage_pad(&mut self) -> bool {
        let Some(root) = self.vehicle().map(|v| v.assembly.root) else {
            return false;
        };
        let pos = {
            use fate_sim::PhysicsWorld as _;
            self.app
                .world
                .resource::<fate_game::physics::Physics>()
                .world
                .body_state(root)
                .pos
        };
        fate_game::structure::on_garage_pad(&mut self.app.world, pos)
    }

    /// The garage roster for `mode` (FATE-98), rebuilt only when the garage,
    /// the inventory, store mode, `mode` or `message` changed.
    pub fn roster_view(
        &mut self,
        mode: fate_ui::roster::RosterMode,
        message: Option<String>,
    ) -> fate_ui::roster::RosterView {
        garage_roster::build_cached(&mut self.app.world, &mut self.roster_cache, mode, message)
    }

    /// Carries out a roster event (the pad's vehicle swaps for a focus or a
    /// pick), then rebuilds the textured models.
    pub fn roster_event(
        &mut self,
        r: &mut Renderer,
        event: &fate_ui::roster::RosterEvent,
    ) -> Result<String, String> {
        let v = self.vehicle_index();
        let store = self
            .persist
            .meta()
            .map(|m| m as &mut dyn fate_game::garage::store::MetaCall);
        let msg = garage_roster::apply(&mut self.app.world, v, event, store)?;
        self.refresh_vehicles(r);
        Ok(msg)
    }

    /// After a part swap (from the garage screen or a scene's script) a
    /// vehicle is a new entity: frees the old textured model, builds the new
    /// one, and moves the chase camera onto the new frame body.
    fn refresh_vehicles(&mut self, r: &mut Renderer) {
        let alive: Vec<(Entity, PartGroupId)> = {
            let mut q = self.app.world.query::<(Entity, &VehicleGroup)>();
            q.iter(&self.app.world).map(|(e, g)| (e, g.group)).collect()
        };
        for (e, g) in std::mem::take(&mut self.art_groups) {
            if !alive.iter().any(|(a, _)| *a == e) {
                r.free_part_group(g);
            }
        }
        let missing = self
            .app
            .world
            .get_resource::<fate_game::vehicle::Vehicles>()
            .is_some_and(|vs| {
                vs.0.iter().any(|v| {
                    self.app.world.get::<VehicleGroup>(v.entity).is_none()
                        && v.assembly.parts.iter().any(|p| p.visual.is_some())
                })
            });
        if missing {
            art_vehicles(r, &mut self.app);
        }
        // A vehicle that waited for its glb fades in from primer (FATE-119);
        // one whose glb was already here appears with it, so nothing pops.
        for e in std::mem::take(&mut self.model_waiting) {
            if let Some(mut g) = self.app.world.get_mut::<VehicleGroup>(e) {
                g.fade = 1.0;
            }
        }
        if let Some(vs) = self
            .app
            .world
            .get_resource::<fate_game::vehicle::Vehicles>()
        {
            self.model_waiting =
                vs.0.iter()
                    .filter(|v| {
                        self.app.world.get::<VehicleGroup>(v.entity).is_none()
                            && v.assembly.parts.iter().any(|p| p.visual.is_some())
                    })
                    .map(|v| v.entity)
                    .collect();
        }
        let mut q = self.app.world.query::<(Entity, &VehicleGroup)>();
        self.art_groups = q.iter(&self.app.world).map(|(e, g)| (e, g.group)).collect();
        if let Some(f) = self.focus
            && self.app.world.get_entity(f).is_err()
        {
            self.focus = self.vehicle().map(|v| v.parts[0]);
        }
    }

    /// Mission 1 on the HUD (FATE-37): the objective line, the waypoint,
    /// the craft and fit prompts, scavenge progress and the Possession
    /// slot until it is learned. Scenes without a mission keep the demo
    /// line.
    fn mission_hud(&self, h: &mut fate_ui::hud::HudState) {
        let w = &self.app.world;
        if let Some(st) = w.get_resource::<fate_game::scavenge::ScavengeState>()
            && st.target.is_some()
            && st.held_ticks > 0
        {
            let need = fate_game::items::ScavengeRules::builtin()
                .hold_ticks()
                .max(1);
            h.scavenge = Some((st.held_ticks as f32 / need as f32).min(1.0));
        }
        let alpha = w.resource::<FrameTime>().alpha;
        let Some(m) = mission::hud(w, alpha) else {
            return;
        };
        h.objective = m.objective.clone().map(|o| (m.name.clone(), o));
        if let (Some(at), Some(e)) = (m.waypoint, self.focus)
            && let Some(t) = w.get::<Transform>(e)
        {
            let d = at - t.pos;
            h.waypoint = Some((d.x.atan2(-d.z), (d.x * d.x + d.z * d.z).sqrt()));
            h.blips.push(fate_ui::hud::Blip {
                dx: d.x,
                dz: d.z,
                kind: fate_ui::hud::BlipKind::Objective,
            });
        }
        if let Some((verb, progress)) = &m.action {
            h.prompt = Some(fate_ui::hud::Prompt {
                verb: match verb.as_str() {
                    "craft" => "Craft".into(),
                    "fit" => "Fit".into(),
                    v => v.to_string(),
                },
                target: match verb.as_str() {
                    "craft" => "All-terrain tyres (field toolkit)".into(),
                    _ => "All-terrain tyres".into(),
                },
                button: "E".into(),
                progress: *progress,
                cooldown: 0.0,
                cooldown_frac: 0.0,
                press: false,
            });
        }
        let learned = w
            .get_resource::<mission::MissionRun>()
            .is_some_and(|r| r.possession_allowed());
        h.abilities[2].charge = if learned { 1.0 } else { 0.0 };
    }

    /// The cutscene layer for this frame (FATE-37): letterbox, subtitle,
    /// skip progress and the contextual hint.
    fn update_cinema(&mut self, dt: f32) -> fate_ui::cinema::CinemaState {
        use fate_ui::cinema::{CinemaState, ease_bars};
        if let Some(p) = &self.preview {
            self.letterbox = 1.0;
            return CinemaState {
                letterbox: 1.0,
                subtitle: p.timeline.subtitle_at(p.t).map(String::from),
                skip: None,
                skip_button: "E".into(),
                hint: None,
            };
        }
        let alpha = self.app.world.resource::<FrameTime>().alpha;
        let m = mission::hud(&self.app.world, alpha).unwrap_or_default();
        self.letterbox = ease_bars(self.letterbox, m.letterbox, dt);
        CinemaState {
            letterbox: self.letterbox,
            subtitle: m.subtitle,
            skip: m.letterbox.then_some(m.skip),
            skip_button: "E".into(),
            hint: if m.letterbox {
                None
            } else {
                // The objective's own hint, else its cue's (FATE-158).
                m.hint.or_else(|| {
                    fate_game::objective_cues::hint_line(&self.cues.targets).map(String::from)
                })
            },
        }
    }

    /// The objective cues' markers and edge arrows (FATE-158), projected
    /// with the last drawn camera.
    fn cue_hud(&self, h: &mut fate_ui::hud::HudState) {
        use fate_game::objective_cues::{CueConfig, CueKind};
        let (Some(cam), Some(player)) = (
            self.aim_hud.last_cam,
            self.focus
                .and_then(|e| self.app.world.get::<Transform>(e))
                .map(|t| t.pos),
        ) else {
            return;
        };
        let cfg = CueConfig::builtin();
        let aspect = self.aim_hud.last_aspect.max(0.1);
        let vp = cam.view_proj(aspect);
        let my = cfg.arrow.margin_px / 1080.0;
        let mx = my / aspect;
        for t in &self.cues.targets {
            let (marker, arrow) = (
                cfg.shows(t.kind, CueKind::Marker),
                cfg.shows(t.kind, CueKind::Arrow),
            );
            let dist = fate_core::Vec3::new(t.pos.x - player.x, 0.0, t.pos.z - player.z).length();
            if !(marker || arrow) {
                continue;
            }
            let at = t.pos + fate_core::Vec3::Y * cfg.marker.lift_m;
            let c = vp * at.extend(1.0);
            let ndc = if c.w.abs() > 1e-4 {
                (c.x / c.w, c.y / c.w)
            } else {
                (0.0, 0.0)
            };
            let on = c.w > 0.0 && ndc.0.abs() <= 1.0 && ndc.1.abs() <= 1.0;
            if on {
                if !marker || dist < cfg.marker.hide_within_m {
                    continue;
                }
                h.cue_markers.push(fate_ui::hud::CueMarker {
                    at: (0.5 + 0.5 * ndc.0, 0.5 - 0.5 * ndc.1),
                    off_screen: None,
                    label: t.label.clone(),
                    dist_m: dist,
                    confirm: t.inside,
                    size_px: cfg.marker.size_px,
                });
            } else if arrow {
                // Towards the target on screen (flipped when it is behind).
                let s = if c.w > 0.0 { 1.0 } else { -1.0 };
                let (dx, dy) = (ndc.0 * s, -ndc.1 * s);
                let len = (dx * dx + dy * dy).sqrt().max(1e-4);
                let (dx, dy) = (dx / len, dy / len);
                let k = ((0.5 - mx) / dx.abs().max(1e-4)).min((0.5 - my) / dy.abs().max(1e-4));
                h.cue_markers.push(fate_ui::hud::CueMarker {
                    at: (0.5 + dx * k, 0.5 + dy * k),
                    off_screen: Some(dy.atan2(dx)),
                    label: t.label.clone(),
                    dist_m: dist,
                    confirm: t.inside,
                    size_px: cfg.arrow.size_px,
                });
            }
        }
    }

    /// Starts a cutscene preview of timeline `id` (FATE-37): the mission
    /// jumps to the beat that plays it, and the scene freezes there while
    /// the timeline is scrubbed from `at` seconds.
    pub fn preview_cutscene(&mut self, id: &str, at: f32) -> Result<(), String> {
        let t = fate_game::cutscene::get(id).ok_or_else(|| format!("no cutscene {id:?}"))?;
        let run = self
            .app
            .world
            .get_resource::<mission::MissionRun>()
            .ok_or("this scene has no mission")?
            .clone();
        let beat = run
            .def
            .beats
            .iter()
            .position(|b| {
                b.events
                    .iter()
                    .any(|e| matches!(e, mission::EventDef::Cutscene(c) if c == id))
            })
            .ok_or_else(|| format!("{id} is not in {}", run.def.id))?;
        if beat > 0 {
            // Resume at that beat, standing in its cutscene's anchor area.
            let mut save = mission::save_file(&self.app.world);
            save.missions.insert(
                run.def.id.clone(),
                fate_game::save::MissionSave {
                    checkpoint_beat: beat as u32,
                    checkpoint_area: if t.anchor == "seed" {
                        "site".into()
                    } else {
                        t.anchor.clone()
                    },
                    loadout: Vec::new(),
                    complete: false,
                    project: Default::default(),
                },
            );
            mission::resume(&mut self.app, &save);
            // One tick fires the beat's spawns and starts the scene.
            self.app.step_ticks(1);
        }
        let frame = run.areas[&t.anchor].frame;
        self.preview = Some(CutscenePreview {
            timeline: t,
            frame,
            t: at,
            playing: true,
        });
        Ok(())
    }

    /// Whether the aim ray rests on an enemy (the reticle's lock).
    pub fn aim_locked(&self) -> bool {
        matches!(
            self.aim_hud.aim_target,
            Some(fate_game::aim::AimTarget::Enemy(_))
        )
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

    /// The mission's name when it starts with the pick of one vehicle
    /// (FATE-98, `start.choose_vehicle`): the client opens the roster's pick.
    pub fn pick_at_start(&self) -> Option<String> {
        let run = self.app.world.get_resource::<mission::MissionRun>()?;
        run.def.start.choose_vehicle.then(|| run.def.name.clone())
    }

    /// The scene's id.
    pub fn scenario(&self) -> &str {
        &self.scenario
    }

    /// Fixed ticks run so far.
    pub fn tick(&self) -> u32 {
        self.app.world.resource::<Tick>().0
    }

    /// Smoothed frame time in milliseconds.
    pub fn frame_ms(&self) -> f64 {
        self.frame_ms
    }

    /// The save slot this scene uses ([`persist::ClientPersist::save_slot`]).
    pub fn save_slot(&self) -> String {
        self.persist.save_slot(&self.app)
    }

    /// [`persist::ClientPersist::attach_save`].
    pub fn attach_save(&mut self, store: Box<dyn SaveStore>) -> Result<bool, String> {
        self.persist.attach_save(&mut self.app, store)
    }

    /// Sets the simulation's schedule up ahead of its first tick, again after
    /// a save has added to it.
    #[cfg(target_arch = "wasm32")]
    pub fn prepare(&mut self) {
        self.app.prepare();
    }

    /// Attaches a solo store that is already open
    /// ([`persist::ClientPersist::attach_meta`] opens it too).
    #[cfg(target_arch = "wasm32")]
    pub fn attach_opened_meta(&mut self, meta: solo_meta::SoloMeta) -> Result<(), String> {
        let nonce = fate_meta::rules::Clock::now_ms(&solo_meta::WallClock);
        self.persist.attach_opened(&mut self.app, meta, nonce)
    }

    /// [`persist::ClientPersist::attach_meta`].
    pub fn attach_meta(
        &mut self,
        storage: Box<dyn fate_meta_memory::persist::SoloStorage>,
        profile: &str,
    ) -> Result<(), String> {
        self.persist.attach_meta(&mut self.app, storage, profile)
    }

    /// [`persist::ClientPersist::compact_meta`].
    pub fn compact_meta(&mut self) {
        self.persist.compact_meta(&mut self.app)
    }

    /// [`persist::ClientPersist::attach_world_store`].
    pub fn attach_world_store(
        &mut self,
        store: Box<dyn fate_world::persist::WorldStore>,
    ) -> Result<Option<fate_world::persist::WorldId>, String> {
        self.persist.attach_world_store(&mut self.app, store)
    }

    /// [`persist::ClientPersist::save_now`].
    pub fn save_now(&mut self) -> Result<(), String> {
        self.persist.save_now(&mut self.app)
    }

    /// Total grams in the scene's inventory, if it has one.
    pub fn inventory_grams(&self) -> Option<u64> {
        self.app
            .world
            .get_resource::<Inventory>()
            .map(Inventory::total_grams)
    }

    /// Advances real time by `dt` seconds (running whole sim ticks), then
    /// builds the frame: every body at its interpolated pose, plus the
    /// overlay with the backend, frame time and `status`. The caller passes
    /// it to [`Renderer::end_frame`] or [`Renderer::capture`].
    pub fn frame(&mut self, r: &mut Renderer, dt: f64, status: &str) -> Frame {
        self.frame_ms += (dt * 1e3 - self.frame_ms) * 0.1;
        self.frame_dt = dt as f32;
        r.update(dt as f32);
        let p = phase("sim");
        match self.preview.as_mut() {
            Some(p) => {
                if p.playing {
                    p.t = (p.t + dt as f32).min(p.timeline.duration_s);
                }
            }
            // A networked match never pauses: the server does not wait.
            None if self.paused && self.net.is_none() => {}
            None => {
                // Far chunk loads share the frame's streaming deadline (FATE-131).
                #[cfg(target_arch = "wasm32")]
                if let Some(mut t) = self
                    .app
                    .world
                    .get_resource_mut::<fate_game::terrain::Terrain>()
                    && let Some((_, ms)) = t.residency.config.far_budget.as_mut()
                {
                    *ms =
                        stream_budget(f64::from(fate_world::residency::client_budget().web)) as f32;
                }
                let before = self.mission_complete();
                if self.net.is_some() {
                    self.net_frame(dt);
                } else {
                    self.app.run_frame(dt);
                }
                if before == Some(false) && self.mission_complete() == Some(true) {
                    self.mission_finished = true;
                }
            }
        }
        drop(p);
        // Online, the hour is the server's: every client in the match sees
        // the same sun. Until the first time sync the lighting stays put.
        let hour = if let Some(net) = &self.net {
            let now_us = ((clock_ms() - net.start_ms) * 1000.0).max(0.0) as u64;
            net.play
                .server_tick(now_us)
                .map(fate_render::day_night::Clock::server_hour)
        } else {
            self.lighting_clock.as_mut().map(|clock| clock.advance(dt))
        };
        if let Some(hour) = hour {
            r.lighting = fate_render::day_night::sample(hour);
        }
        let p = phase("save_meta");
        self.persist.autosave(&mut self.app, dt);
        // The store answers this frame's requests; the replies arrive at the
        // start of the next tick (FATE-136).
        self.persist.drain(&mut self.app);
        drop(p);
        let p = phase("props_vfx");
        // Sliced glb preparation (single-threaded web build, FATE-131).
        #[cfg(target_arch = "wasm32")]
        showcase::pump(clock_ms, stream_budget(2.5));
        #[cfg(not(target_arch = "wasm32"))]
        showcase::pump(clock_ms, showcase::GLB_SLICE_BUDGET_MS);
        self.draw_structures(r);
        self.pose_caches();
        self.draw_drones(r);
        self.follow_host();
        self.cinema = self.update_cinema(dt as f32);
        if let Some(s) = self.showcase.as_mut() {
            s.update(r);
        }
        if let Some(v) = self.vfx_view.as_mut() {
            v.update(dt as f32);
        }
        // Game VfxEvents (FATE-31 and later) become effects.
        if let Some(mut msgs) = self
            .app
            .world
            .get_resource_mut::<fate_core::bevy_ecs::message::Messages<fate_core::vfx::VfxEvent>>()
        {
            let evs: Vec<_> = msgs.drain().collect();
            for ev in &evs {
                self.vfx.handle_event(ev);
            }
        }
        self.weapon_fx();
        self.vfx.update(dt as f32);
        drop(p);
        let p = phase("terrain");
        if let Some(t) = self.terrain.as_mut() {
            t.frame(r);
        }
        if let Some(g) = self.game_terrain.as_mut() {
            let at = (self.mode == CameraMode::Orbit).then_some(self.orbit.target);
            g.frame(r, &mut self.app, at);
        }
        if self
            .app
            .world
            .contains_resource::<fate_game::foliage::Foliage>()
        {
            let eye = self.last_eye;
            {
                let _p = fate_core::prof::span("foliage gather");
                self.foliage.frame(r, &self.app, eye);
            }
            let _p = fate_core::prof::span("grass gather");
            self.grass.frame(r, &self.app, eye);
            drop(_p);
            let _p = fate_core::prof::span("roadside and ambient gather");
            self.roadside.frame(r, &self.app, eye);
            self.ambient.frame(r, &self.app, eye, dt);
        }
        drop(p);
        let p = phase("meshes");
        // Bodies spawned since the scene started (soil clumps) get meshes.
        if let Some(mat) = self.late_material {
            let mut q = self
                .app
                .world
                .query_filtered::<(Entity, &BodyShapes, Option<&Tint>), Without<Visual>>();
            let new: Vec<(Entity, BodyShapes, Option<Tint>)> = q
                .iter(&self.app.world)
                .map(|(e, b, t)| (e, b.clone(), t.cloned()))
                .collect();
            // Vehicles spawned in play (Mission 1's pickup) wait for their
            // glb in primer grey too (FATE-119).
            let art = art_part_set(&self.app.world);
            let primer = fate_render::GraphicsTable::builtin().loading_primer;
            for (e, b, tint) in new {
                let is_art = art.contains(&e);
                let parts = b
                    .shapes
                    .iter()
                    .enumerate()
                    .filter_map(|(k, (shape, iso))| {
                        let mesh = MeshData::from_shape(shape)?;
                        let m = if is_art {
                            tint_material(r, &mut self.tints, primer)
                        } else {
                            tint.as_ref()
                                .and_then(|t| t.0.get(k).or(t.0.last()).copied())
                                .map_or(mat, |c| tint_material(r, &mut self.tints, c))
                        };
                        Some((
                            r.upload_mesh(&mesh),
                            m,
                            Mat4::from_rotation_translation(iso.rot, iso.pos),
                        ))
                    })
                    .collect();
                self.app.world.entity_mut(e).insert(Visual(parts));
            }
        }
        self.refresh_vehicles(r);
        let fade_s = fate_render::GraphicsTable::builtin().model_fade_s.max(1e-3);
        let mut fading = self.app.world.query::<&mut VehicleGroup>();
        for mut g in fading.iter_mut(&mut self.app.world) {
            if g.fade > 0.0 {
                g.fade = (g.fade - dt as f32 / fade_s).max(0.0);
            }
        }
        drop(p);
        let p = phase("camera");
        let alpha = self.app.world.resource::<FrameTime>().alpha;
        let tick = *self.app.world.resource::<Tick>();

        let shown = |world: &World, e: Entity| {
            let cur = world.get::<Transform>(e)?;
            let prev = world.get::<PrevTransform>(e)?;
            Some(interp(&prev.0, cur, alpha))
        };
        let focus = self.focus.and_then(|e| shown(&self.app.world, e));
        // While the alien flies as a spark (FATE-46) the camera follows the
        // spark, facing the way it flies (or the wreck's way while it hovers).
        let focus = match self
            .app
            .world
            .get_resource::<fate_game::spark::SparkState>()
            .and_then(|s| s.flying.as_ref())
        {
            Some(sp) => {
                let flat = fate_core::Vec3::new(sp.vel.x, 0.0, sp.vel.z);
                let rot = if flat.length_squared() > 0.01 {
                    fate_core::Quat::from_rotation_arc(fate_core::Vec3::NEG_Z, flat.normalize())
                } else {
                    focus.map_or(fate_core::Quat::IDENTITY, |f| f.rot)
                };
                Some(Transform { pos: sp.pos, rot })
            }
            None => focus,
        };
        // The garage screen's turntable takes over the camera.
        let root = self.vehicle().map(|v| v.parts[0]);
        let turntable = match (
            self.turntable.as_mut(),
            root.and_then(|e| shown(&self.app.world, e)),
        ) {
            (Some(tt), Some(t)) => {
                tt.idle_s += dt as f32;
                if tt.idle_s > TURNTABLE_IDLE_S {
                    tt.yaw += TURNTABLE_RAD_S * dt as f32;
                }
                Some(
                    OrbitCamera {
                        target: t.pos + fate_core::Vec3::Y * 0.6,
                        yaw: tt.yaw,
                        pitch: tt.pitch,
                        distance: tt.distance,
                    }
                    .camera(),
                )
            }
            _ => None,
        };
        // A possessed machine or a big vehicle has its own chase camera,
        // and the sweep skips its own bodies (FATE-53 QA, finding 2).
        self.apply_host_camera();
        let host_bodies = self.host_bodies();
        // The followed vehicle's boxes, for the orbit rig and the
        // see-through fade (FATE-158): only the player's orbit view uses
        // them, so the other views cost what they did.
        let focus_pos = focus.map_or(fate_core::Vec3::ZERO, |t| t.pos);
        let rig_on = self.mode == CameraMode::Orbit && self.orbit_framed && turntable.is_none();
        let own = if rig_on {
            self.own_body(focus_pos, alpha)
        } else {
            (
                fate_render::RigBody {
                    root: focus_pos,
                    boxes: Vec::new(),
                },
                Vec::new(),
            )
        };
        let mut cam: Camera = match (self.mode, focus) {
            _ if turntable.is_some() => turntable.expect("checked"),
            (CameraMode::Chase, Some(t)) => {
                // Keep the camera out of buildings and terrain (playtest
                // finding 12): sweep a clearance sphere from the target
                // towards the camera against world geometry only, so the
                // vehicle, cargo and debris do not pull it in.
                use fate_sim::PhysicsWorld as _;
                let physics = self.app.world.get_resource::<fate_game::physics::Physics>();
                let ball = fate_sim::Shape::Ball(CHASE_CLEARANCE_M);
                let filter = fate_sim::QueryFilter {
                    groups: fate_sim::CollisionGroups::new(
                        fate_sim::groups::ALL,
                        fate_sim::groups::TERRAIN,
                    ),
                    exclude_body: None,
                    exclude_sensors: true,
                    exclude_fixed: false,
                };
                let on = self.chase_collision;
                self.chase
                    .update_occluded(t.pos, t.rot, dt as f32, |from, dir, len| {
                        if !on {
                            return None;
                        }
                        let world = &physics?.world;
                        // Step past the host's own colliders: a machine built
                        // like world geometry is in the TERRAIN group.
                        let mut start = 0.0;
                        for _ in 0..HOST_SWEEP_STEPS {
                            let hit = world.shape_cast(
                                &ball,
                                from + dir * start,
                                fate_core::Quat::IDENTITY,
                                dir,
                                len - start,
                                filter,
                            )?;
                            if !host_bodies.contains(&hit.body) {
                                return Some(start + hit.toi);
                            }
                            start += hit.toi + HOST_SWEEP_STEP_M;
                            if start >= len {
                                return None;
                            }
                        }
                        None
                    })
            }
            (CameraMode::Orbit, Some(_)) if self.orbit_framed => {
                // The player's orbit view is the aim rig (FATE-158): the
                // player turns the line of fire and the camera moves round
                // the reticle, never with the own vehicle in the way.
                self.orbit_rig_camera(&own.0, dt as f32)
            }
            (_, f) => {
                if let Some(t) = f {
                    self.orbit.target = t.pos;
                }
                self.orbit.camera()
            }
        };
        // A cutscene owns the camera (FATE-37).
        // Scenes without a floating origin (the test scenes) sit at zero.
        let origin = self
            .app
            .world
            .get_resource::<fate_core::WorldOrigin>()
            .copied()
            .unwrap_or_default();
        let shot = match &self.preview {
            Some(p) => Some(p.frame.shot_local(&origin, p.timeline.camera_at(p.t))),
            None => mission::cutscene_shot(&self.app.world, alpha),
        };
        let (rw, rh) = r.size();
        let aspect = rw as f32 / rh.max(1) as f32;
        if self.photo.active {
            self.photo.apply_to_optics(r.optics_mut());
            cam = self.photo.camera(aspect);
        } else if let Some(s) = shot {
            cam.eye = s.pos;
            cam.target = s.look_at;
            cam.up = fate_core::Vec3::Y;
            cam.fov_y = s.fov_deg.to_radians();
            r.set_optics_mode(fate_render::OpticsMode::Cutscene);
            r.optics_mut()
                .set_focus_target((s.look_at - s.pos).length().clamp(1.0, 200.0));
        } else {
            r.optics_mut()
                .set_focus_target((cam.target - cam.eye).length().clamp(1.0, 200.0));
        }
        self.last_camera = cam;
        self.feed_audio(&cam);
        self.aim = (cam.target - cam.eye).normalize_or_zero();
        self.last_eye = cam.eye;
        // Far chunks in view load first (FATE-128).
        if let Some(mut t) = self
            .app
            .world
            .get_resource_mut::<fate_game::terrain::Terrain>()
        {
            let f = fate_core::Vec2::new(self.aim.x, self.aim.z);
            t.residency.view_dir = (f.length() > 1e-3).then(|| f.normalize());
        }
        {
            let (w, h) = r.size();
            let aspect = w as f32 / h.max(1) as f32;
            let player_v = self.vehicle().map(|v| v.entity);
            self.aim_hud
                .update(&self.app.world, &cam, aspect, dt as f32, player_v);
        }
        let cuts = if own.1.is_empty() {
            self.see_through = [0.0; 2];
            [fate_render::SeeThrough::default(); 2]
        } else {
            let (w, h) = r.size();
            let aspect = w as f32 / h.max(1) as f32;
            self.update_see_through(&cam, &own.0, aspect, h as f32, dt as f32)
        };

        drop(p);
        let _p = phase("draw_list");
        let mut f = r.begin_frame(&cam);
        f.see_through_circles(cuts);
        if let Some(probes) = &mut self.irradiance
            && let Some(physics) = self.app.world.get_resource::<fate_game::physics::Physics>()
        {
            use fate_sim::PhysicsWorld as _;
            let focus = cam.eye;
            let filter = fate_sim::QueryFilter {
                groups: fate_sim::CollisionGroups::new(
                    fate_sim::groups::ALL,
                    fate_sim::groups::TERRAIN,
                ),
                ..Default::default()
            };
            probes.shade(&mut f, focus, origin, |pos, dir, length| {
                physics
                    .world
                    .raycast(pos, dir, length, filter)
                    .map(|hit| hit.toi)
            });
        }
        if r.lighting.headlight > 0.0
            && let Some(pose) = root.and_then(|e| shown(&self.app.world, e))
        {
            fate_render::day_night::headlight(&mut f, pose.pos, pose.rot, r.lighting.headlight);
        }
        // Post-process effects events asked for (FATE-49): the impact frame
        // over the screen at the event's point (an explosion, a heavy hit).
        {
            let (w, h) = r.size();
            let vp = cam.view_proj(w as f32 / h.max(1) as f32);
            for (id, pos) in self.vfx.take_post() {
                let c = vp * pos.extend(1.0);
                if id == "impact-frame" && c.w > 0.0 {
                    let ndc = c.truncate() / c.w;
                    self.impact_fx
                        .trigger([ndc.x * 0.5 + 0.5, ndc.y * 0.5 + 0.5], None);
                    r.trigger_ca_spike(0.012, 0.35);
                }
            }
            let in_spark = self
                .app
                .world
                .get_resource::<fate_game::spark::SparkState>()
                .and_then(|s| s.flying.as_ref())
                .is_some();
            r.post_mut().ca.wreck_boost = if in_spark { 0.008 } else { 0.0 };
            self.impact_fx.update(self.frame_dt);
            f.impact_frame(&self.impact_fx);
        }
        // Each tread runs on at its track's speed (FATE-135).
        let dt = self.frame_dt;
        let mut tq = self
            .app
            .world
            .query::<(&mut Treads, &fate_game::excavator::Excavator)>();
        for (mut tr, x) in tq.iter_mut(&mut self.app.world) {
            for (s, v) in tr.scroll_m.iter_mut().zip(x.tracks) {
                *s += v * dt;
            }
        }
        let look = &fate_game::excavator::ExcavatorRules::builtin().treads;
        let mut q = self.app.world.query_filtered::<(
            Entity,
            &Transform,
            &PrevTransform,
            &Visual,
            Option<&Treads>,
            Has<HiddenWhileAttached>,
            Has<fate_game::vehicle::PartOf>,
        ), Without<GroupMember>>();
        for (e, cur, prev, vis, treads, hidden, attached) in q.iter(&self.app.world) {
            if hidden && attached {
                continue;
            }
            // The own vehicle draws see-through (FATE-158).
            f.see_through(own.1.contains(&e));
            let t = interp(&prev.0, cur, alpha);
            let body = Mat4::from_rotation_translation(t.rot, t.pos);
            for (k, (mesh, mat, local)) in vis.0.iter().enumerate() {
                match treads.and_then(|tr| tr.track.get(k).copied().flatten().map(|i| (tr, i))) {
                    Some(_) if !self.draw_treads => {}
                    Some((tr, i)) => f.draw_tread(
                        *mesh,
                        *mat,
                        body * *local,
                        fate_render::Tread {
                            scroll_m: tr.scroll_m[i.min(1)],
                            pitch_m: look.pitch_m,
                            groove: look.groove,
                            flatten: look.flatten,
                            plate: look.plate,
                            axis: look.axis,
                        },
                    ),
                    None => match treads.and_then(|tr| {
                        tr.wheel
                            .get(k)
                            .copied()
                            .flatten()
                            .map(|(i, rad)| (tr, i, rad))
                    }) {
                        // Rolling forward: the wheel's top moves forward (-z),
                        // a negative turn about +x.
                        Some((tr, i, rad)) => f.draw(
                            *mesh,
                            *mat,
                            body * *local * Mat4::from_rotation_x(-tr.scroll_m[i.min(1)] / rad),
                        ),
                        None => f.draw(*mesh, *mat, body * *local),
                    },
                }
            }
        }
        // Each weapon part's turret angles (FATE-49), for its yoke and gun.
        let mut aim: std::collections::BTreeMap<Entity, (f32, f32)> = Default::default();
        if let (Some(arms), Some(vs)) = (
            self.app
                .world
                .get_resource::<fate_game::weapons::Armaments>(),
            self.app
                .world
                .get_resource::<fate_game::vehicle::Vehicles>(),
        ) {
            for (ve, arm) in &arms.0 {
                if let Some(entry) = vs.0.iter().find(|v| v.entity == *ve) {
                    for m in &arm.mounts {
                        if let Some(pe) = entry.parts.get(m.part) {
                            aim.insert(*pe, (m.yaw, m.pitch));
                        }
                    }
                }
            }
        }
        f.see_through(false);
        let mut gq = self.app.world.query::<&VehicleGroup>();
        for g in gq.iter(&self.app.world) {
            f.see_through(
                own.1.contains(&g.frame) || g.members.iter().any(|(e, ..)| own.1.contains(e)),
            );
            let body = |e: Entity| {
                shown(&self.app.world, e).map(|t| Mat4::from_rotation_translation(t.rot, t.pos))
            };
            let Some(frame) = body(g.frame) else { continue };
            let whole = g.members.iter().all(|(e, ..)| {
                self.app
                    .world
                    .get::<fate_game::vehicle::DebrisOf>(*e)
                    .is_none()
            });
            let poses: Vec<Mat4> = g
                .members
                .iter()
                .enumerate()
                .map(|(k, (e, rel, ..))| {
                    let local = match g.turrets.get(k).copied().flatten() {
                        Some(tu) => aim
                            .get(&tu.part)
                            .map_or(*rel, |(yaw, pitch)| tu.pose(*yaw, *pitch)),
                        None => *rel,
                    };
                    body(*e).unwrap_or(frame) * local
                })
                .collect();
            // Dents (FATE-31): each dented part's dents in world space, one
            // slot per part, shared by its meshes.
            let mut dent_tags: Vec<(Entity, f32)> = Vec::new();
            let mut tags = Vec::with_capacity(g.members.len());
            for (e, ..) in &g.members {
                if let Some((_, t)) = dent_tags.iter().find(|(x, _)| x == e) {
                    tags.push(*t);
                    continue;
                }
                let tag = match (
                    self.app.world.get::<fate_game::damage::DentMap>(*e),
                    body(*e),
                ) {
                    (Some(m), Some(b)) if self.dents => {
                        // The damage code records each dent on the panel's
                        // skin (FATE-122), part-local; into world space.
                        let world: Vec<_> = m
                            .dents
                            .iter()
                            .filter(|d| d.depth > 0.0)
                            .map(|d| (b.transform_point3(d.pos), d.depth))
                            .collect();
                        f.dents(&world)
                    }
                    _ => 0.0,
                };
                dent_tags.push((*e, tag));
                tags.push(tag);
            }
            if whole {
                f.draw_parts_dented(g.group, frame * g.frame_inv, &poses, &tags, g.fade);
            } else {
                for (k, (((_, _, mesh, mat), pose), tag)) in
                    g.members.iter().zip(&poses).zip(&tags).enumerate()
                {
                    let mesh = if *tag > 0.0 {
                        r.ensure_part_dent_mesh(g.group, k)
                    } else {
                        *mesh
                    };
                    f.draw_dented(mesh, *mat, *pose, *tag);
                }
            }
        }
        f.see_through(false);
        self.draw_cranes(r, &mut f);
        {
            let _c = phase("objective_cues");
            self.cues.draw(&self.app.world, r, &mut f, f64::from(dt));
        }
        if let Some(t) = &self.terrain {
            t.draw(&mut f);
        }
        if let Some(s) = &self.showcase {
            s.draw(&mut f);
        }
        stream_vfx_geometry();
        if let Some(v) = &self.vfx_view {
            v.draw(&mut f);
            r.queue_vfx(&mut f, &v.manager);
        } else {
            r.queue_vfx(&mut f, &self.vfx);
            // Nothing on the first frame, so the first picture is not held
            // up; then the event table's effects are loaded and built a slice
            // at a time (FATE-37 playtest: the first meteor-strike took
            // 1.08 s of one frame on the web).
            self.vfx_warm = match self.vfx_warm {
                VfxWarm::FirstFrame => VfxWarm::Warming,
                VfxWarm::Warming => {
                    // The meteor-strike's baked textures stream in like the
                    // vehicle models; hand each over once it is here.
                    for kind in fate_render::vfx::meteor::MeteorTexture::ALL {
                        if self.vfx_textures_given.contains(&kind) {
                            continue;
                        }
                        match assets::file(kind.asset_path()) {
                            assets::Fetch::Ready(bytes) => {
                                r.provide_vfx_texture(kind, bytes.to_vec());
                                self.vfx_textures_given.push(kind);
                            }
                            assets::Fetch::Failed => self.vfx_textures_given.push(kind),
                            assets::Fetch::Pending => {}
                        }
                    }
                    let budget = f64::from(fate_render::GraphicsTable::builtin().vfx_prewarm_ms);
                    // On the web, within the frame's streaming deadline: a
                    // frame with nothing left builds nothing (FATE-65).
                    #[cfg(target_arch = "wasm32")]
                    let budget = stream_budget(budget);
                    let t0 = clock_ms();
                    // The event table's effects load (parse) one a frame as
                    // their geometry arrives (FATE-132: it streams too).
                    let loaded = budget > 0.0 && self.vfx.preload_events();
                    // Pipelines too only in the browser, where they compile off
                    // the main thread.
                    // The parse counts against the same budget.
                    let left = (budget - (clock_ms() - t0)).max(0.0);
                    let warm = budget > 0.0
                        && r.prewarm_vfx(&self.vfx, clock_ms, left, cfg!(target_arch = "wasm32"));
                    let done = loaded && warm;
                    self.vfx_warm_max_ms = self.vfx_warm_max_ms.max(clock_ms() - t0);
                    if done {
                        self.vfx_warm_done_ms = Some(clock_ms());
                        VfxWarm::Done
                    } else {
                        VfxWarm::Warming
                    }
                }
                VfxWarm::Done => VfxWarm::Done,
            };
        }
        if let Some(g) = &self.game_terrain {
            g.draw(&mut f, &self.app);
        }
        {
            let _p = fate_core::prof::span("foliage draw list");
            self.foliage.draw(&mut f);
            self.grass.draw(&mut f);
            self.roadside.draw(&mut f);
            self.ambient.draw(&mut f);
        }
        let fps = if self.frame_ms > 0.0 {
            1e3 / self.frame_ms
        } else {
            0.0
        };
        let st = r.stats();
        let gpu = st
            .gpu_total_ms()
            .map_or(String::new(), |ms| format!("  GPU {ms:.2} MS"));
        let text = format!(
            "FATE  {}  {:.1} MS  {:.0} FPS  MSAA {}X  {}\nDRAWS {}  TRIS {}K  PARTICLES {}{gpu}\n{}  TICK {}  {}",
            r.backend(),
            self.frame_ms,
            fps,
            r.msaa_samples(),
            r.preset().name().to_uppercase(),
            st.draw_calls,
            st.triangles / 1000,
            st.particles,
            self.scenario,
            tick.0,
            match (&self.terrain, &self.game_terrain, &self.net) {
                #[cfg(any(
                    not(target_arch = "wasm32"),
                    debug_assertions,
                    feature = "net-diagnostics"
                ))]
                (_, _, Some(n)) => format!("{status}\n{}", n.overlay()),
                #[cfg(all(
                    target_arch = "wasm32",
                    not(debug_assertions),
                    not(feature = "net-diagnostics")
                ))]
                (_, _, Some(n)) => match &n.closed {
                    Some(reason) => format!("{status}\nclosed: {reason}"),
                    None => status.to_string(),
                },
                (Some(t), _, _) => format!("{status}\n{}", t.status()),
                (_, Some(g), _) => format!("{status}\n{}", g.status(&self.app)),
                _ => status.to_string(),
            }
        );
        let text = match self.inventory_grams() {
            Some(g) => format!("{text}\nINV {:.1} KG", g as f64 / 1000.0),
            None => text,
        };
        if self.show_overlay {
            f.text(12.0, 12.0, 2.0, &text);
        }
        // Vehicle models still streaming in (FATE-119): their parts draw in
        // primer grey until then.
        let waiting = assets::pending_models() + showcase::preparing();
        if waiting > 0 {
            // Centred below the compass and the cutscene letterbox's top
            // bar (the 5 × 7 font is 12 px a character at scale 2).
            let (w, h) = r.size();
            let line = format!("LOADING VEHICLE MODELS ({waiting})");
            f.text(
                (w as f32 - line.len() as f32 * 12.0) * 0.5,
                h as f32 * 0.12 + 12.0,
                2.0,
                &line,
            );
        }
        f
    }
}

impl Demo {
    /// Crane ropes and magnet targets (FATE-125): the rope is a thin box from
    /// the boom tip to the hook, and the item E would pick up gets a flat
    /// marker on its top.
    fn draw_cranes(&mut self, r: &mut Renderer, f: &mut Frame) {
        let overlays = fate_game::crane::overlays(&self.app.world);
        if overlays.is_empty() {
            return;
        }
        let (cube, rope, mark) = *self.crane_art.get_or_insert_with(|| {
            let cube = MeshData::from_shape(&Shape::Cuboid(fate_core::Vec3::splat(0.5)))
                .expect("a box mesh");
            (
                r.upload_mesh(&cube),
                r.upload_material(&MaterialDesc {
                    roughness: 0.6,
                    ..MaterialDesc::solid([0.08, 0.08, 0.08])
                }),
                r.upload_material(&MaterialDesc {
                    emissive: [1.6, 1.1, 0.1],
                    ..MaterialDesc::solid([1.0, 0.75, 0.1])
                }),
            )
        });
        for o in overlays {
            let (a, b) = o.rope;
            let d = b - a;
            let len = d.length();
            if len > 1e-3 {
                let rot = fate_core::Quat::from_rotation_arc(fate_core::Vec3::Y, d / len);
                f.draw(
                    cube,
                    rope,
                    Mat4::from_scale_rotation_translation(
                        fate_core::Vec3::new(0.04, len, 0.04),
                        rot,
                        (a + b) * 0.5,
                    ),
                );
            }
            if let Some((c, h)) = o.target {
                let top = c + fate_core::Vec3::Y * (h.y + 0.02);
                f.draw(
                    cube,
                    mark,
                    Mat4::from_scale_rotation_translation(
                        fate_core::Vec3::new(h.x * 2.0 + 0.2, 0.03, h.z * 2.0 + 0.2),
                        fate_core::Quat::IDENTITY,
                        top,
                    ),
                );
            }
        }
    }
}

/// A span over one phase of [`Demo::frame`], for the frame profiler
/// (FATE-131): compiled away unless fate-core's `perf` feature is on.
fn phase(name: &'static str) -> fate_core::prof::Span {
    fate_core::prof::span(match name {
        "sim" => "client sim",
        "save_meta" => "client save_meta",
        "props_vfx" => "client props_vfx",
        "terrain" => "client terrain",
        "meshes" => "client meshes",
        "camera" => "client camera",
        "objective_cues" => "client objective_cues",
        _ => "client draw_list",
    })
}

/// Every vehicle part drawn from a glb (FATE-119: these wait for it in
/// primer grey).
fn art_part_set(world: &World) -> std::collections::BTreeSet<Entity> {
    world
        .get_resource::<fate_game::vehicle::Vehicles>()
        .map(|vs| {
            vs.0.iter()
                .flat_map(|v| {
                    v.assembly
                        .parts
                        .iter()
                        .zip(&v.parts)
                        .filter(|(p, _)| p.visual.is_some())
                        .map(|(_, e)| *e)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The material for a [`Tint`] colour, made once per colour.
fn tint_material(
    r: &mut Renderer,
    cache: &mut std::collections::BTreeMap<[u8; 3], MaterialId>,
    c: [f32; 3],
) -> MaterialId {
    let key = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    *cache.entry(key).or_insert_with(|| {
        r.upload_material(&MaterialDesc {
            roughness: 0.85,
            ..MaterialDesc::solid(c)
        })
    })
}

#[cfg(test)]
mod weapon_hud_tests {
    use super::*;
    use fate_game::weapons::{self, Mount, WeaponsConfig};

    fn mount() -> Mount {
        let cfg = WeaponsConfig::builtin();
        let profile = weapons::resolve(cfg, "mg.heavy", &[]).expect("profile");
        Mount {
            anchor: "ANCHOR_mount_hood".into(),
            label: "HOOD L".into(),
            size: fate_sim::vehicle::MountSize::Light,
            part: 0,
            rounds: 84,
            profile,
            yaw: 0.0,
            pitch: 0.0,
            pivot: fate_core::Vec3::ZERO,
            muzzle: fate_core::Vec3::ZERO,
            reload_left: 0.0,
            heat: 50.0,
            lock_left: 0.0,
            cooldown: 0.0,
            fired: 36,
            idle_s: 0.0,
            aligned: true,
            blocked: false,
            shortfall_m: 0.0,
            barrel_dir: fate_core::Vec3::NEG_Z,
            muzzle_world: fate_core::Vec3::ZERO,
        }
    }

    #[test]
    fn the_hud_slot_shows_rounds_heat_the_cooling_delay_the_lock_and_reload() {
        let s = WeaponsConfig::builtin().weapons.shared;
        let mut m = mount();
        let w = weapon_slot("HOOD L", &m, &s, "Rare".into());
        assert_eq!((w.mag, w.capacity), (84, m.profile.magazine));
        assert!((w.heat - 50.0 / s.heat_capacity).abs() < 1e-6);
        assert_eq!(w.cool_wait, 1.0, "just fired: the whole delay to wait");
        assert_eq!(w.name, "Heavy MG");
        assert!(w.reload.is_none() && w.lock == 0.0);
        // Half the delay waited, then cooling.
        m.idle_s = s.cool_delay_s * 0.5;
        assert!((weapon_slot("", &m, &s, String::new()).cool_wait - 0.5).abs() < 1e-5);
        m.idle_s = s.cool_delay_s * 2.0;
        assert_eq!(weapon_slot("", &m, &s, String::new()).cool_wait, 0.0);
        // Overheated: the lock drains from 1.
        m.lock_left = s.overheat_lock_s * 0.25;
        assert!((weapon_slot("", &m, &s, String::new()).lock - 0.25).abs() < 1e-5);
        // Reloading: progress from 0.
        m.lock_left = 0.0;
        m.reload_left = m.profile.reload_s * 0.75;
        let r = weapon_slot("", &m, &s, String::new())
            .reload
            .expect("reloading");
        assert!((r - 0.25).abs() < 1e-5);
    }

    #[test]
    fn a_turret_yaws_the_yoke_and_pitches_the_gun_about_their_pivots() {
        let pivot = fate_core::Vec3::new(0.0, 0.25, 0.0);
        let base = Turret {
            part: Entity::PLACEHOLDER,
            gun: false,
            frame_inv: Mat4::IDENTITY,
            node: Mat4::IDENTITY,
            pivot,
        };
        // Yaw a quarter turn right: the barrel's -Z turns to +X... as
        // fate_game::weapons turns its muzzle (Quat::from_rotation_y(-yaw)).
        let yoke = base.pose(std::f32::consts::FRAC_PI_2, 0.3);
        let fwd = yoke.transform_vector3(fate_core::Vec3::NEG_Z);
        let sim =
            fate_core::Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2) * fate_core::Vec3::NEG_Z;
        assert!((fwd - sim).length() < 1e-5, "{fwd:?} vs {sim:?}");
        // The yoke ignores pitch; the gun pitches up about its hinge, which
        // stays put.
        let gun = Turret { gun: true, ..base };
        let g = gun.pose(0.0, 0.5);
        let up = g.transform_vector3(fate_core::Vec3::NEG_Z);
        assert!(up.y > 0.4, "{up:?}");
        assert!((g.transform_point3(pivot) - pivot).length() < 1e-5);
        assert!((yoke.transform_vector3(fate_core::Vec3::Y) - fate_core::Vec3::Y).length() < 1e-5);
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
