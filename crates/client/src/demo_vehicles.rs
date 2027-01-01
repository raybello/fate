//! Art vehicles: textured glb parts drawn as instanced groups, their treads and
//! their turrets.

use super::*;

/// Which of a body's [`Visual`] meshes are treads (FATE-135): per mesh, the
/// track it follows (0 left, 1 right), and how far each track has run, m.
/// `wheel`, per mesh, is the track a running-gear wheel turns with and its
/// radius, m: it spins about its node's x axis by the distance over that.
#[derive(Component)]
pub(super) struct Treads {
    pub(super) track: Vec<Option<usize>>,
    pub(super) wheel: Vec<Option<(usize, f32)>>,
    pub(super) scroll_m: [f32; 2],
}

/// A wheel node's largest radius about its x axis (its axle), m.
pub(super) fn wheel_radius(node: &fate_render::glb::GlbNode) -> f32 {
    node.primitives
        .iter()
        .flat_map(|(m, _)| m.positions.iter())
        .map(|p| p[1].hypot(p[2]))
        .fold(0.0, f32::max)
}

/// A part drawn by its vehicle's [`VehicleGroup`], not by its own [`Visual`].
#[derive(Component)]
pub(super) struct GroupMember;

/// An art vehicle's part that sits hidden inside the body (no colliders
/// while attached) and has no glb node: its placeholder box is not drawn
/// until it breaks off (playtest finding 13: the core chip's magenta box
/// showed in the pickup's bed).
#[derive(Component)]
pub(super) struct HiddenWhileAttached;

/// An art vehicle's textured parts as one part group (FATE-30).
#[derive(Component)]
pub(super) struct VehicleGroup {
    pub(super) group: PartGroupId,
    /// Per primitive: the part entity, its body-local offset, mesh, material.
    pub(super) members: Vec<(Entity, Mat4, MeshId, MaterialId)>,
    /// How far its colour is still the loading primer (FATE-119): 1 when
    /// its glb arrives after the vehicle was shown, easing to 0.
    pub(super) fade: f32,
    /// The frame entity and the inverse of its rest pose in vehicle space.
    pub(super) frame: Entity,
    pub(super) frame_inv: Mat4,
    /// Per member: its weapon joint, for a turret's yoke and gun (FATE-49).
    pub(super) turrets: Vec<Option<Turret>>,
}

/// A weapon's moving node (FATE-49): the yoke yaws about the mount's up
/// axis, and the gun yaws with it and pitches about its hinge, by the
/// mount's live `yaw` and `pitch` (`fate_game::weapons::Mount`).
#[derive(Clone, Copy, Debug)]
pub(super) struct Turret {
    /// The weapon part.
    pub(super) part: Entity,
    /// The gun (pitches) or the yoke.
    pub(super) gun: bool,
    /// The weapon glb's space to the part's frame.
    pub(super) frame_inv: Mat4,
    /// The node's rest pose in the weapon glb.
    pub(super) node: Mat4,
    /// The hinge the gun pitches about, weapon space; the yoke yaws about
    /// the vertical through it.
    pub(super) pivot: fate_core::Vec3,
}

impl Turret {
    /// The node's pose in the part's frame at `yaw` and `pitch`, rad.
    pub(super) fn pose(&self, yaw: f32, pitch: f32) -> Mat4 {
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

/// The colour of a modelled weapon-mount base: dark gunmetal, linear RGB.
pub(super) const MOUNT_RGB: [f32; 3] = [0.06, 0.065, 0.07];

/// An empty weapon mount (playtest finding 13), in the space of its
/// placeholder box of half extents `half`: a bolted base plate on the box's
/// floor, a pedestal and a turntable plate on top, about half the box's
/// height so it does not crowd the bed.
pub(super) fn mount_base_mesh(half: fate_core::Vec3) -> MeshData {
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

/// Gives every art vehicle (parts with a glb `visual`) a [`VehicleGroup`]
/// drawn from the textured glb meshes instead of its render shapes.
pub(super) fn art_vehicles(r: &mut Renderer, app: &mut App) {
    use fate_game::vehicle::Vehicles;
    let mut models: std::collections::BTreeMap<String, Option<showcase::UploadedModel>> =
        Default::default();
    let mut plans = Vec::new();
    if let Some(vs) = app.world.get_resource::<Vehicles>() {
        for v in &vs.0 {
            // Skip vehicles whose entity is no longer alive.
            if app.world.get_entity(v.entity).is_err() {
                continue;
            }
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
                .filter(|(_, e)| app.world.get_entity(**e).is_ok())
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
                .filter(|(p, e)| {
                    p.visual.is_none()
                        && !p.kind.collides_attached()
                        && app.world.get_entity(**e).is_ok()
                })
                .map(|(_, e)| *e)
                .collect();
            // Weapon mounts with no glb node: a modelled base instead of the
            // placeholder box (playtest finding 13).
            let mounts: Vec<(Entity, fate_core::Vec3, Isometry)> = v
                .assembly
                .parts
                .iter()
                .zip(&v.parts)
                .filter(|(p, e)| {
                    p.visual.is_none()
                        && p.kind == fate_sim::vehicle::PartKind::WeaponMount
                        && app.world.get_entity(**e).is_ok()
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
            if let Ok(mut ent) = app.world.get_entity_mut(*e) {
                ent.insert(GroupMember);
            }
        }
        for e in &hidden {
            if let Ok(mut ent) = app.world.get_entity_mut(*e) {
                ent.insert(HiddenWhileAttached);
            }
        }
        if let Some(mat) = gunmetal {
            for (e, half, iso) in &mounts {
                if let Ok(mut ent) = app.world.get_entity_mut(*e) {
                    let mesh = r.upload_mesh(&mount_base_mesh(*half));
                    ent.insert(Visual(vec![(mesh, mat, iso_mat(iso))]));
                }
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
        if let Ok(mut ent) = app.world.get_entity_mut(vehicle) {
            ent.insert(VehicleGroup {
                group,
                fade: 0.0,
                members,
                frame,
                frame_inv: iso_mat(&frame_pose).inverse(),
                turrets,
            });
        }
    }
}

/// Every vehicle part drawn from a glb (FATE-119: these wait for it in
/// primer grey).
pub(super) fn art_part_set(world: &World) -> std::collections::BTreeSet<Entity> {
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

impl Demo {
    /// After a part swap (from the garage screen or a scene's script) a
    /// vehicle is a new entity: frees the old textured model, builds the new
    /// one, and moves the chase camera onto the new frame body.
    pub(super) fn refresh_vehicles(&mut self, r: &mut Renderer) {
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
}
