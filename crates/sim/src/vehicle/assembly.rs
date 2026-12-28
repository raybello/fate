//! [`assemble`] and [`detach`]: vehicle definitions to bodies and joints.

use std::f32::consts::FRAC_1_SQRT_2;

use glam::{Quat, Vec3};

use super::def::{MountDef, VehicleDef};
use super::part::{AnchorDef, JointKindDef, JointTemplate, MeshRef, PartDef, PartKind, PrimShape};
use super::{Model, PartLibrary, VehicleError, iso_inv, iso_mul};
use crate::types::*;
use crate::world::PhysicsWorld;

/// One part of an assembled vehicle.
#[derive(Clone, Debug, PartialEq)]
pub struct AssembledPart {
    /// Part id from the library.
    pub part_id: String,
    /// Part kind.
    pub kind: PartKind,
    /// Mount suffix (`fl`, `fr`, ...), empty for unsuffixed parts.
    pub suffix: String,
    /// Whether the mount mirrored the part in X.
    pub mirror: bool,
    /// Its body. After [`detach`] this is the debris body.
    pub body: BodyHandle,
    /// Index of the parent part; `None` for the frame.
    pub parent: Option<usize>,
    /// The joint to the parent while attached.
    pub joint: Option<JointHandle>,
    /// Current health.
    pub health: f32,
    /// Maximum health.
    pub max_health: f32,
    /// False once the part has broken off.
    pub attached: bool,
    /// Rest pose in vehicle space.
    pub pose_vs: Isometry,
    /// Colliders while attached (empty for hidden parts), body-local.
    pub shapes: Vec<(Shape, Isometry)>,
    /// Colliders as debris, body-local.
    pub debris_shapes: Vec<(Shape, Isometry)>,
    /// Mass, kg.
    pub mass: f32,
    /// Inertia multiplier.
    pub inertia_scale: f32,
    /// The model node that draws this part: (glb path, node name).
    pub visual: Option<(String, String)>,
    /// The anchor this part is mounted at; `None` for the frame.
    pub anchor: Option<String>,
    /// The mount joint's axis (its frame's X) in the parent body's frame:
    /// the hinge of a revolute joint. `X` for the frame.
    pub joint_axis: Vec3,
    /// Its colliders while attached.
    pub colliders: Vec<ColliderHandle>,
    /// What to draw, body-local: the visual node's mesh as a `TriMesh`, the
    /// tread cylinder for primitive wheels, otherwise the collider shapes.
    /// Render-only; never given to the physics world.
    pub render_shapes: Vec<(Shape, Isometry)>,
    /// The frame `visual`'s node is drawn against: the part's vehicle-space
    /// pose for a node of the vehicle's model; for a part from its own glb
    /// (a weapon, FATE-49) the node's pose in that glb, so the body sits at
    /// the node's origin.
    pub visual_frame: Isometry,
}

/// One joint of an assembled vehicle, with the anchors needed to measure drift.
#[derive(Clone, Debug, PartialEq)]
pub struct AssembledJoint {
    /// Joint handle.
    pub joint: JointHandle,
    /// First (parent) body.
    pub a: BodyHandle,
    /// Second (child) body.
    pub b: BodyHandle,
    /// Anchor in `a`'s frame.
    pub anchor_a: Vec3,
    /// Anchor in `b`'s frame.
    pub anchor_b: Vec3,
    /// Whether the anchors must coincide (everything but springs and distances).
    pub rigid: bool,
    /// The part this joint mounts, or `None` for a link.
    pub child: Option<usize>,
    /// Heavier over lighter body mass.
    pub mass_ratio: f32,
    /// False once removed or broken.
    pub alive: bool,
    /// What created it, so it can be made again (§20: a vehicle's parts are
    /// set aside at a lower LOD tier and rejoined on the way back up).
    pub desc: JointDesc,
}

/// A wheel and its spin joint.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct WheelRef {
    /// Index into [`VehicleAssembly::parts`].
    pub part: usize,
    /// Wheel body.
    pub body: BodyHandle,
    /// Spin joint (revolute about X, with a motor).
    pub joint: JointHandle,
    /// Rolling radius, m.
    pub radius: f32,
    /// Axle letter from the mount suffix: `f`, `m` or `r` (FATE-109).
    pub axle: char,
    /// On the left side.
    pub left: bool,
}

/// Whether a mount suffix names a wheel corner: an axle letter (`f`, `m`,
/// `r`) then a side (`l`, `r`), for example `fl` or `mr` (FATE-109).
pub fn is_corner(suffix: &str) -> bool {
    let b = suffix.as_bytes();
    b.len() == 2 && matches!(b[0], b'f' | b'm' | b'r') && matches!(b[1], b'l' | b'r')
}

fn axle_rank(axle: char) -> u8 {
    match axle {
        'f' => 0,
        'm' => 1,
        _ => 2,
    }
}

/// An assembled vehicle (spec 06b §1).
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleAssembly {
    /// Vehicle id.
    pub id: String,
    /// The frame body.
    pub root: BodyHandle,
    /// Parts in assembly order; index 0 is the frame.
    pub parts: Vec<AssembledPart>,
    /// Mount joints and links, in creation order.
    pub joints: Vec<AssembledJoint>,
    /// Wheels by axle, front to back, then left before right: `fl, fr, rl,
    /// rr` on a two-axle vehicle (FATE-109: any number of axles).
    pub wheels: Vec<WheelRef>,
    /// Largest mass ratio across any joint.
    pub max_mass_ratio: f32,
    /// The part that carries cargo, when the vehicle has a cargo area (FATE-32).
    pub cargo_part: Option<usize>,
}

/// What [`detach`] returns: the part's new debris body, plus any parts that
/// were mounted on it and came off with it.
#[derive(Clone, Debug, PartialEq)]
pub struct Debris {
    /// Index of the detached part.
    pub part: usize,
    /// Its debris body.
    pub body: BodyHandle,
    /// Parts mounted on it, now debris too: (part index, body).
    pub carried: Vec<(usize, BodyHandle)>,
}

impl VehicleAssembly {
    /// Number of live bodies.
    pub fn body_count(&self) -> usize {
        self.parts.len()
    }

    /// Total mass of attached parts, kg.
    pub fn attached_mass(&self) -> f32 {
        self.parts
            .iter()
            .filter(|p| p.attached)
            .map(|p| p.mass)
            .sum()
    }

    /// Index of the first part with this id and suffix.
    pub fn find(&self, part_id: &str, suffix: &str) -> Option<usize> {
        self.parts
            .iter()
            .position(|p| p.part_id == part_id && p.suffix == suffix)
    }

    /// Index of the attached part mounted at `anchor`.
    pub fn mounted_at(&self, anchor: &str) -> Option<usize> {
        self.parts
            .iter()
            .position(|p| p.attached && p.anchor.as_deref() == Some(anchor))
    }

    /// Largest anchor separation over live rigid joints, m.
    pub fn joint_error<W: PhysicsWorld + ?Sized>(&self, world: &W) -> f32 {
        self.joints
            .iter()
            .filter(|j| j.alive && j.rigid && world.joint_exists(j.joint))
            .map(|j| {
                let sa = world.body_state(j.a);
                let sb = world.body_state(j.b);
                (sa.pos + sa.rot * j.anchor_a).distance(sb.pos + sb.rot * j.anchor_b)
            })
            .fold(0.0, f32::max)
    }
}

/// Collision groups for an attached part, or `None` when it has no colliders.
///
/// - Frame and bed meet the ground and other vehicles.
/// - Panels, utilities and weapon mounts skip terrain and other vehicle
///   bodies while attached (FATE-101): the frame, bed and wheels meet the
///   ground first, and overlapping panels must not push each other apart.
/// - Wheels meet terrain, cargo and debris only.
pub fn groups_attached(kind: PartKind) -> Option<CollisionGroups> {
    use groups::*;
    match kind {
        PartKind::Frame | PartKind::Bed => Some(CollisionGroups::new(
            VEHICLE,
            TERRAIN | VEHICLE | CARGO | DEBRIS | PROJECTILE,
        )),
        PartKind::Panel | PartKind::Utility | PartKind::WeaponMount => {
            Some(CollisionGroups::new(VEHICLE, CARGO | DEBRIS | PROJECTILE))
        }
        PartKind::Tire | PartKind::Wheel => {
            Some(CollisionGroups::new(VEHICLE, TERRAIN | CARGO | DEBRIS))
        }
        _ => None,
    }
}

/// Collision groups for a part that broke off.
pub fn groups_debris() -> CollisionGroups {
    use groups::*;
    CollisionGroups::new(DEBRIS, TERRAIN | VEHICLE | CARGO | DEBRIS | PROJECTILE)
}

/// Y-aligned cylinder turned to spin about X.
const ON_X: Quat = Quat::from_xyzw(0.0, 0.0, FRAC_1_SQRT_2, FRAC_1_SQRT_2);

fn mirror(v: (f32, f32, f32), m: bool) -> Vec3 {
    let v = Vec3::from(v);
    if m { Vec3::new(-v.x, v.y, v.z) } else { v }
}

fn prim_shape(s: &PrimShape, at: Vec3) -> (Shape, Isometry) {
    match *s {
        PrimShape::Box(x, y, z) => (Shape::Cuboid(Vec3::new(x, y, z)), Isometry::from_pos(at)),
        PrimShape::Ball(r) => (Shape::Ball(r), Isometry::from_pos(at)),
        PrimShape::Cylinder(r, hw) => (
            Shape::Cylinder { half_h: hw, r },
            Isometry { pos: at, rot: ON_X },
        ),
    }
}

/// Body-local shapes for `part` with its body at `body_vs`.
fn part_shapes(
    lib: &PartLibrary,
    part: &PartDef,
    body_vs: &Isometry,
    suffix: &str,
    mirrored: bool,
    vehicle: &str,
) -> Result<Vec<(Shape, Isometry)>, VehicleError> {
    let err = |message: String| VehicleError::Assembly {
        vehicle: vehicle.into(),
        message,
    };
    Ok(match part.mesh_ref_for(suffix) {
        MeshRef::None => Vec::new(),
        MeshRef::Prim(s) => vec![prim_shape(&s, Vec3::ZERO)],
        MeshRef::Compound => part
            .prims
            .iter()
            .map(|p| prim_shape(&p.shape, mirror(p.at, mirrored)))
            .collect(),
        MeshRef::Wheel => {
            // A sphere of the tyre radius: Rapier's cylinder-on-box contact
            // makes cylinder wheels hop above about 20 m/s (FATE-23). The
            // render shape is still the tread cylinder (see `render_shapes`).
            let t = part
                .tire()
                .ok_or_else(|| err(format!("{} has no tyre stats", part.id)))?;
            // With vertical compliance (FATE-113) the sphere is the rim's
            // backstop; the tyre spring carries the load above it.
            let r = t.radius_m - t.vertical.map_or(0.0, |v| v.travel_m);
            vec![(Shape::Ball(r), Isometry::IDENTITY)]
        }
        MeshRef::Node { path, node } => {
            let model = lib
                .models
                .get(&path)
                .ok_or_else(|| err(format!("model {path} is not loaded")))?;
            if part.hulls.is_empty() {
                // No hulls: a box around the node's mesh.
                let n = model
                    .node(&node)
                    .ok_or_else(|| err(format!("{path} has no node {node}")))?;
                let (lo, hi) = n
                    .bounds()
                    .ok_or_else(|| err(format!("{path}#{node} has no mesh")))?;
                let rel = iso_mul(&iso_inv(body_vs), &n.world);
                let half = ((hi - lo) * 0.5).max(Vec3::splat(0.01));
                vec![(
                    Shape::Cuboid(half),
                    Isometry {
                        pos: rel.pos + rel.rot * ((lo + hi) * 0.5),
                        rot: rel.rot,
                    },
                )]
            } else {
                let mut out = Vec::new();
                for h in &part.hulls {
                    let name = h.replace("{s}", suffix);
                    let pts = model
                        .points_in(&name, body_vs)
                        .ok_or_else(|| err(format!("{path} has no hull {name}")))?;
                    if pts.len() < 4 {
                        return Err(err(format!("hull {name} has {} points", pts.len())));
                    }
                    let pts = match part.hull_floor_m {
                        Some(floor) => pts
                            .into_iter()
                            .map(|p| Vec3::new(p.x, p.y.max(floor), p.z))
                            .collect(),
                        None => pts,
                    };
                    out.push((Shape::ConvexHull(pts), Isometry::IDENTITY));
                }
                out
            }
        }
    })
}

fn joint_kind(t: &JointTemplate) -> JointKind {
    match t.kind {
        JointKindDef::Fixed => JointKind::Fixed,
        JointKindDef::Revolute(limits) => JointKind::Revolute {
            axis: Vec3::X,
            limits,
        },
        JointKindDef::Prismatic(limits) => JointKind::Prismatic {
            axis: Vec3::X,
            limits,
        },
        JointKindDef::Spring {
            rest,
            stiffness,
            damping,
        } => JointKind::Spring {
            rest,
            stiffness,
            damping,
        },
        JointKindDef::Spherical => JointKind::Spherical,
        JointKindDef::Distance(min, max) => JointKind::Distance { min, max },
    }
}

struct Builder<'a, W: PhysicsWorld + ?Sized> {
    world: &'a mut W,
    lib: &'a PartLibrary,
    def: &'a VehicleDef,
    model: Option<&'a Model>,
    at: Isometry,
    parts: Vec<AssembledPart>,
    joints: Vec<AssembledJoint>,
    /// Weapon-mount anchors no part defines, on the frame (FATE-109).
    mount_anchors: Vec<AnchorDef>,
}

impl<W: PhysicsWorld + ?Sized> Builder<'_, W> {
    fn err(&self, message: String) -> VehicleError {
        VehicleError::Assembly {
            vehicle: self.def.id.clone(),
            message,
        }
    }

    fn part_def(&self, id: &str) -> Result<&PartDef, VehicleError> {
        self.lib
            .part(id)
            .ok_or_else(|| self.err(format!("unknown part {id}")))
    }

    /// The anchor called `name` on an assembled part: (part index, definition).
    fn find_anchor(&self, name: &str) -> Result<(usize, &AnchorDef), VehicleError> {
        for (i, p) in self.parts.iter().enumerate() {
            let def = self.part_def(&p.part_id)?;
            if let Some(a) = def
                .anchors
                .iter()
                .find(|a| a.name.replace("{s}", &p.suffix) == name)
            {
                return Ok((i, a));
            }
        }
        if let Some(a) = self.mount_anchors.iter().find(|a| a.name == name) {
            return Ok((0, a));
        }
        Err(self.err(format!("no mounted part has anchor {name}")))
    }

    /// Frame anchors for the weapon mounts no part defines (FATE-109): at
    /// the model node of that name if there is one, else at the mount's
    /// vehicle-space `pos`, with the anchor's X up so a weapon turns about it.
    fn add_mount_anchors(&mut self) -> Result<(), VehicleError> {
        let frame = self.parts[0].pose_vs;
        let mut anchors = Vec::new();
        for m in &self.def.weapon_mounts {
            // A part the vehicle mounts (the frame, or a bed mounted later)
            // may define the anchor itself.
            let defined = std::iter::once((self.def.frame.as_str(), ""))
                .chain(
                    self.def
                        .mounts
                        .iter()
                        .map(|x| (x.part.as_str(), x.suffix.as_str())),
                )
                .filter_map(|(id, suffix)| self.lib.part(id).map(|p| (p, suffix)))
                .any(|(p, suffix)| {
                    p.anchors
                        .iter()
                        .any(|a| a.name.replace("{s}", suffix) == m.anchor)
                });
            if defined {
                continue;
            }
            let in_model = self.model.is_some_and(|md| md.node(&m.anchor).is_some());
            let pos = match (m.pos, in_model) {
                (_, true) => Vec3::ZERO,
                (Some(p), false) => frame.rot.inverse() * (Vec3::from(p) - frame.pos),
                (None, false) => {
                    return Err(self.err(format!(
                        "weapon mount {} has no model node, part anchor or pos",
                        m.anchor
                    )));
                }
            };
            let axis = frame.rot.inverse() * Vec3::Y;
            anchors.push(AnchorDef {
                name: m.anchor.clone(),
                joint: Some(JointTemplate {
                    kind: JointKindDef::Fixed,
                    break_impulse: Some(MOUNT_BREAK_NS),
                    motor: false,
                    multibody: false,
                }),
                pos: pos.into(),
                axis: axis.into(),
            });
        }
        self.mount_anchors = anchors;
        Ok(())
    }

    /// Anchor frame in vehicle space: the model's empty, else the part data.
    fn anchor_vs(&self, owner: usize, a: &AnchorDef, name: &str) -> Isometry {
        if let Some(n) = self.model.and_then(|m| m.node(name)) {
            return n.world;
        }
        let p = &self.parts[owner];
        let local = Isometry {
            pos: mirror(a.pos, p.mirror),
            rot: Quat::from_rotation_arc(Vec3::X, Vec3::from(a.axis).normalize()),
        };
        iso_mul(&p.pose_vs, &local)
    }

    fn model_node(&self, path: &str, node: &str) -> Result<Isometry, VehicleError> {
        self.lib
            .models
            .get(path)
            .and_then(|m| m.node(node))
            .map(|n| n.world)
            .ok_or_else(|| self.err(format!("{path} has no node {node}")))
    }

    fn add_part(
        &mut self,
        id: &str,
        pose_vs: Isometry,
        suffix: &str,
        mirrored: bool,
        parent: Option<usize>,
        visual: Option<(String, String)>,
    ) -> Result<usize, VehicleError> {
        let def = self.part_def(id)?.clone();
        // A part from another glb than the vehicle's (a weapon) has its
        // body at its node's origin: its hulls and mesh are read in the
        // node's frame of that glb, not the vehicle's.
        let shape_frame = self
            .foreign_frame(&def, suffix, parent.is_some())
            .unwrap_or(pose_vs);
        let debris_shapes =
            part_shapes(self.lib, &def, &shape_frame, suffix, mirrored, &self.def.id)?;
        let attached_groups = groups_attached(def.kind);
        let shapes = if attached_groups.is_some() {
            debris_shapes.clone()
        } else {
            Vec::new()
        };
        let world_pose = iso_mul(&self.at, &pose_vs);
        // The frame's centre of mass, when the vehicle sets it (FATE-109).
        let com = self
            .def
            .frame_com
            .filter(|_| self.parts.is_empty())
            .map(|(x, y, z)| pose_vs.rot.inverse() * (Vec3::new(x, y, z) - pose_vs.pos));
        let body = self.world.add_body(&BodyDesc {
            pos: world_pose.pos,
            rot: world_pose.rot,
            mass: Some(def.mass),
            inertia_scale: def.inertia_scale,
            ccd: def.ccd,
            user: self.parts.len() as u64,
            com,
            ..Default::default()
        });
        let mut colliders = Vec::new();
        if let Some(g) = attached_groups {
            // Frame and bed report hard contacts for impact breakage. So
            // does a compliant tyre's backstop (FATE-113): a tyre that
            // bottoms on its rim in a landing has taken the hit.
            let thresholds = [
                self.def.impact_break.as_ref().map(|i| i.min_impulse_ns),
                self.def.impact_boost.as_ref().map(|b| b.contact_impulse_ns),
            ];
            let rim = def.kind.is_wheel() && def.tire().is_some_and(|t| t.vertical.is_some());
            let report = (matches!(def.kind, PartKind::Frame | PartKind::Bed) || rim)
                .then(|| thresholds.into_iter().flatten().reduce(f32::min))
                .flatten();
            for (shape, iso) in &shapes {
                let mut c = ColliderDesc::new(shape.clone());
                c.offset = iso.pos;
                c.rot = iso.rot;
                c.groups = g;
                c.contact_event_impulse = report;
                if def.kind.is_wheel() {
                    // The tyre model (`crate::tire`) owns grip (spec 06b §4).
                    c.friction = 0.0;
                    c.friction_combine = FrictionCombine::Min;
                }
                colliders.push(self.world.add_collider(body, &c));
            }
        }
        // A visual named by the mount is a node of the vehicle's model.
        let visual_frame = if visual.is_some() {
            pose_vs
        } else {
            shape_frame
        };
        let visual = visual.or_else(|| match def.mesh_ref_for(suffix) {
            MeshRef::Node { path, node } => Some((path, node)),
            _ => None,
        });
        let render_shapes = self.render_shapes(&def, &visual_frame, &visual, &shapes);
        self.parts.push(AssembledPart {
            part_id: def.id.clone(),
            kind: def.kind,
            suffix: suffix.into(),
            mirror: mirrored,
            body,
            parent,
            joint: None,
            health: def.health,
            max_health: def.health,
            attached: true,
            pose_vs,
            shapes,
            debris_shapes,
            mass: def.mass,
            inertia_scale: def.inertia_scale,
            visual,
            anchor: None,
            joint_axis: Vec3::X,
            colliders,
            render_shapes,
            visual_frame,
        });
        Ok(self.parts.len() - 1)
    }

    /// The node frame of a mounted part whose mesh is a node of another glb
    /// than the vehicle's model, or `None`.
    fn foreign_frame(&self, def: &PartDef, suffix: &str, mounted: bool) -> Option<Isometry> {
        if !mounted {
            return None;
        }
        match def.mesh_ref_for(suffix) {
            MeshRef::Node { path, node } if Some(&path) != self.def.model.as_ref() => {
                self.lib.models.get(&path)?.node(&node).map(|n| n.world)
            }
            _ => None,
        }
    }

    fn render_shapes(
        &self,
        def: &PartDef,
        pose_vs: &Isometry,
        visual: &Option<(String, String)>,
        shapes: &[(Shape, Isometry)],
    ) -> Vec<(Shape, Isometry)> {
        if let Some((path, node)) = visual
            && let Some(n) = self.lib.models.get(path).and_then(|m| m.node(node))
            && !n.triangles.1.is_empty()
        {
            let rel = iso_mul(&iso_inv(pose_vs), &n.world);
            return vec![(
                Shape::TriMesh {
                    verts: n.triangles.0.clone(),
                    idx: n.triangles.1.clone(),
                },
                rel,
            )];
        }
        if def.mesh_ref() == MeshRef::Wheel
            && let Some(t) = def.tire()
        {
            return vec![prim_shape(
                &PrimShape::Cylinder(t.radius_m, t.width_m / 2.0),
                Vec3::ZERO,
            )];
        }
        shapes.to_vec()
    }

    fn add_joint(
        &mut self,
        a: usize,
        b: usize,
        frame_a_vs: Isometry,
        frame_b_vs: Isometry,
        t: &JointTemplate,
        child: Option<usize>,
    ) -> JointHandle {
        let (pa, pb) = (&self.parts[a], &self.parts[b]);
        let anchor_a = iso_mul(&iso_inv(&pa.pose_vs), &frame_a_vs);
        let anchor_b = iso_mul(&iso_inv(&pb.pose_vs), &frame_b_vs);
        let kind = joint_kind(t);
        let mut d = JointDesc::new(pa.body, pb.body, anchor_a, anchor_b, kind);
        d.break_impulse = t.break_impulse;
        d.multibody = t.multibody;
        if t.motor {
            d.motor = Some(Motor {
                target_vel: 0.0,
                max_force: 0.0,
            });
        }
        let (ma, mb) = (pa.mass, pb.mass);
        let rec = AssembledJoint {
            joint: JointHandle(0),
            a: pa.body,
            b: pb.body,
            anchor_a: anchor_a.pos,
            anchor_b: anchor_b.pos,
            rigid: !matches!(kind, JointKind::Spring { .. } | JointKind::Distance { .. }),
            child,
            mass_ratio: ma.max(mb) / ma.min(mb),
            alive: true,
            desc: d.clone(),
        };
        let j = self.world.add_joint(&d);
        self.joints.push(AssembledJoint { joint: j, ..rec });
        j
    }
}

/// The alignment's turn of a mount's joint frame in vehicle space (FATE-107),
/// or `None` when the mount is not aligned:
///
/// - **Wheels** at a corner (`fl`, `fr`, `rl`, `rr`): toe about the vertical,
///   then camber about the forward axis.
/// - **Steering hinges** (revolute mounts at `ANCHOR_steer_*`): the axis
///   tilts rearward by the caster angle and inward by the kingpin inclination.
fn alignment_rotation(
    def: &VehicleDef,
    m: &MountDef,
    child: &PartDef,
    template: &JointTemplate,
) -> Option<Quat> {
    let al = def.alignment.as_ref()?;
    let corner = m.suffix.as_str();
    if !is_corner(corner) {
        return None;
    }
    // +1 on the right (+X), -1 on the left.
    let side = if corner.ends_with('r') { 1.0 } else { -1.0 };
    if child.kind.is_wheel() {
        let axle = if corner.starts_with('f') {
            &al.front
        } else {
            &al.rear
        };
        // Lean: the top of the wheel toward +X. Toe-in turns a right wheel's
        // front toward -X, which is a positive turn about +Y.
        let lean = side * axle.camber_deg.to_radians();
        let toe = side * axle.toe_deg.to_radians();
        return Some(Quat::from_rotation_y(toe) * Quat::from_rotation_z(-lean));
    }
    if m.anchor.starts_with("ANCHOR_steer_") && matches!(template.kind, JointKindDef::Revolute(_)) {
        // Forward is -Z, so rearward is +Z; inward is -X on the right.
        let axis = Vec3::new(
            -side * libm::tanf(al.kpi_deg.to_radians()),
            1.0,
            libm::tanf(al.caster_deg.to_radians()),
        )
        .normalize();
        return Some(Quat::from_rotation_arc(Vec3::Y, axis));
    }
    None
}

/// Break impulse of a weapon mount the vehicle file places (FATE-109), N·s:
/// the pickup's bed mount.
const MOUNT_BREAK_NS: f32 = 10_000.0;

/// Builds `def` from `lib` into `world` with its vehicle-space origin at `at`.
///
/// The frame goes first, at its model node or `frame_at`. Each mount then
/// finds its anchor on an earlier part and places the child:
///
/// 1. at `mount.node` in the vehicle model, if given;
/// 2. at the child's own node, if its mesh is a node of the vehicle model;
/// 3. otherwise with its `attach` point on the anchor.
///
/// The child joins its parent with the anchor's joint template, whose axis is
/// the anchor's local X. Links (springs) follow. Every body gets its mass and
/// inertia scale from the part data.
pub fn assemble<W: PhysicsWorld + ?Sized>(
    world: &mut W,
    def: &VehicleDef,
    lib: &PartLibrary,
    at: Isometry,
) -> Result<VehicleAssembly, VehicleError> {
    let model = match &def.model {
        Some(p) => Some(lib.models.get(p).ok_or_else(|| VehicleError::Assembly {
            vehicle: def.id.clone(),
            message: format!("model {p} is not loaded"),
        })?),
        None => None,
    };
    let mut b = Builder {
        world,
        lib,
        def,
        model,
        at,
        parts: Vec::with_capacity(def.mounts.len() + 1),
        joints: Vec::with_capacity(def.mounts.len() + def.links.len()),
        mount_anchors: Vec::new(),
    };

    let frame = b.part_def(&def.frame)?.clone();
    let frame_vs = match frame.mesh_ref() {
        MeshRef::Node { path, node } => b.model_node(&path, &node)?,
        _ => Isometry::from_pos(Vec3::from(def.frame_at)),
    };
    b.add_part(&def.frame, frame_vs, "", false, None, None)?;
    b.add_mount_anchors()?;

    for m in &def.mounts {
        let (owner, anchor) = b.find_anchor(&m.anchor)?;
        let anchor = anchor.clone();
        let template = anchor.joint.clone().ok_or_else(|| {
            b.err(format!(
                "anchor {} has no joint; it is for links only",
                m.anchor
            ))
        })?;
        let frame_vs = b.anchor_vs(owner, &anchor, &m.anchor);
        let child = b.part_def(&m.part)?.clone();
        let (pose_vs, visual) = if let Some(node) = &m.node {
            let path = def.model.clone().ok_or_else(|| {
                b.err(format!(
                    "mount {} names a node but there is no model",
                    m.part
                ))
            })?;
            (b.model_node(&path, node)?, Some((path, node.clone())))
        } else {
            match child.mesh_ref_for(&m.suffix) {
                MeshRef::Node { path, node } if Some(&path) == def.model.as_ref() => {
                    (b.model_node(&path, &node)?, None)
                }
                _ => {
                    let parent = b.parts[owner].pose_vs;
                    let attach = mirror(child.attach, m.mirror);
                    (
                        Isometry {
                            pos: frame_vs.pos - parent.rot * attach,
                            rot: parent.rot,
                        },
                        None,
                    )
                }
            }
        };
        let idx = b.add_part(&m.part, pose_vs, &m.suffix, m.mirror, Some(owner), visual)?;
        let mut frame_vs = frame_vs;
        if let Some(r) = alignment_rotation(def, m, &child, &template) {
            frame_vs.rot = r * frame_vs.rot;
            if child.kind.is_wheel() {
                // Turn the wheel with its spin axis, about the anchor, so its
                // centre stays on the new axis.
                let p = &mut b.parts[idx];
                // A node of the vehicle's model is drawn against the part's
                // pose, so its frame turns with it. Left behind, it no longer
                // equals the pose, and the clients took the wheel for a part
                // with its own glb and drew the whole vehicle model at each
                // wheel (the stacked pickups at spawn, FATE-37).
                let follows_pose = p.visual_frame == p.pose_vs;
                p.pose_vs = Isometry {
                    pos: frame_vs.pos + r * (p.pose_vs.pos - frame_vs.pos),
                    rot: r * p.pose_vs.rot,
                };
                if follows_pose {
                    p.visual_frame = p.pose_vs;
                }
                let world_pose = iso_mul(&b.at, &p.pose_vs);
                let body = p.body;
                let mut s = b.world.body_state(body);
                s.pos = world_pose.pos;
                s.rot = world_pose.rot;
                b.world.set_body_state(body, &s);
            }
        }
        let j = b.add_joint(owner, idx, frame_vs, frame_vs, &template, Some(idx));
        b.parts[idx].joint = Some(j);
        b.parts[idx].anchor = Some(m.anchor.clone());
        b.parts[idx].joint_axis = b.parts[owner].pose_vs.rot.inverse() * (frame_vs.rot * Vec3::X);
    }

    for l in &def.links {
        let (ia, aa) = b.find_anchor(&l.a)?;
        let aa = aa.clone();
        let (ib, ab) = b.find_anchor(&l.b)?;
        let ab = ab.clone();
        let fa = b.anchor_vs(ia, &aa, &l.a);
        let fb = b.anchor_vs(ib, &ab, &l.b);
        b.add_joint(ia, ib, fa, fb, &l.joint, None);
    }

    // Wheels by axle (front to back), then left before right, by mount suffix.
    let mut corners: Vec<usize> = (0..b.parts.len())
        .filter(|&i| b.parts[i].kind.is_wheel() && is_corner(&b.parts[i].suffix))
        .collect();
    corners.sort_by_key(|&i| {
        let s = b.parts[i].suffix.as_bytes();
        (axle_rank(s[0] as char), s[1] != b'l')
    });
    // A prop may have no wheels at all (FATE-109: a locomotive, a box body).
    let wheelless_prop = b.def.class == super::def::VehicleClass::Prop && corners.is_empty();
    if corners.len() < 4 && !wheelless_prop {
        return Err(b.err(format!(
            "{} wheels; a vehicle needs at least 4",
            corners.len()
        )));
    }
    let mut wheels = Vec::with_capacity(corners.len());
    for i in corners {
        let p = &b.parts[i];
        let radius = b
            .lib
            .part(&p.part_id)
            .and_then(|d| d.tire())
            .map_or(0.4, |t| t.radius_m);
        let s = p.suffix.as_bytes();
        wheels.push(WheelRef {
            part: i,
            body: p.body,
            joint: p
                .joint
                .ok_or_else(|| b.err(format!("wheel {} has no joint", p.suffix)))?,
            radius,
            axle: s[0] as char,
            left: s[1] == b'l',
        });
    }
    let max_mass_ratio = b.joints.iter().map(|j| j.mass_ratio).fold(1.0, f32::max);
    // Cargo area (FATE-32): load surfaces on the cargo part that meet only cargo.
    let cargo_part = match &def.cargo {
        Some(c) => {
            let i = b
                .parts
                .iter()
                .position(|p| p.part_id == c.part)
                .ok_or_else(|| b.err(format!("cargo part {} is not mounted", c.part)))?;
            let pose = b.parts[i].pose_vs;
            for w in &c.walls {
                let mut cd = ColliderDesc::new(Shape::Cuboid(Vec3::from(w.half)));
                cd.offset = pose.rot.inverse() * (Vec3::from(w.at) - pose.pos);
                cd.rot = pose.rot.inverse();
                cd.friction = 1.0;
                // Massless: the bed keeps its mass and inertia.
                cd.density = 0.0;
                cd.groups = CollisionGroups::new(groups::VEHICLE, groups::CARGO);
                let h = b.world.add_collider(b.parts[i].body, &cd);
                b.parts[i].colliders.push(h);
            }
            Some(i)
        }
        None => None,
    };
    Ok(VehicleAssembly {
        id: def.id.clone(),
        root: b.parts[0].body,
        parts: b.parts,
        joints: b.joints,
        wheels,
        max_mass_ratio,
        cargo_part,
    })
}

/// The joint each mount gets, without building anything: for every mount in
/// `def`, the id of the part that owns the anchor and the anchor's joint
/// template. Used by the docs generator and by tools that check vehicles.
pub fn mount_joints(
    def: &VehicleDef,
    lib: &PartLibrary,
) -> Result<Vec<(String, JointTemplate)>, VehicleError> {
    let err = |message: String| VehicleError::Assembly {
        vehicle: def.id.clone(),
        message,
    };
    let mut mounted: Vec<(&str, &str)> = vec![(def.frame.as_str(), "")];
    let mut out = Vec::with_capacity(def.mounts.len());
    for m in &def.mounts {
        let mut found = None;
        for (id, suffix) in &mounted {
            let p = lib
                .part(id)
                .ok_or_else(|| err(format!("unknown part {id}")))?;
            if let Some(a) = p
                .anchors
                .iter()
                .find(|a| a.name.replace("{s}", suffix) == m.anchor)
            {
                found = Some(((*id).to_owned(), a.joint.clone()));
                break;
            }
        }
        let (owner, joint) =
            found.ok_or_else(|| err(format!("no part has anchor {}", m.anchor)))?;
        let joint = joint.ok_or_else(|| err(format!("anchor {} has no joint", m.anchor)))?;
        out.push((owner, joint));
        mounted.push((m.part.as_str(), m.suffix.as_str()));
    }
    Ok(out)
}

/// Breaks `part` off `v`: removes its joint and body, and creates a debris
/// body in the same state with debris collision groups. Parts mounted on it
/// come off too and are returned in [`Debris::carried`].
pub fn detach<W: PhysicsWorld + ?Sized>(
    world: &mut W,
    v: &mut VehicleAssembly,
    part: usize,
) -> Result<Debris, VehicleError> {
    let Some(p) = v.parts.get(part) else {
        return Err(VehicleError::Detach(format!("no part {part}")));
    };
    if p.parent.is_none() {
        return Err(VehicleError::Detach("the frame cannot be detached".into()));
    }
    if !p.attached {
        return Err(VehicleError::Detach(format!(
            "{} is already off",
            p.part_id
        )));
    }
    // The part and everything mounted on it, in assembly order.
    let in_subtree = |mut i: usize, parts: &[AssembledPart]| loop {
        if i == part {
            return true;
        }
        match parts[i].parent {
            Some(up) => i = up,
            None => return false,
        }
    };
    let subtree: Vec<usize> = (0..v.parts.len())
        .filter(|&i| v.parts[i].attached && in_subtree(i, &v.parts))
        .collect();
    let mut out = Debris {
        part,
        body: v.parts[part].body,
        carried: Vec::new(),
    };
    for &i in &subtree {
        let old = v.parts[i].body;
        let state = world.body_state(old);
        world.remove_body(old);
        for j in v.joints.iter_mut().filter(|j| j.a == old || j.b == old) {
            j.alive = false;
        }
        let p = &v.parts[i];
        let body = world.add_body(&BodyDesc {
            pos: state.pos,
            rot: state.rot,
            lin_vel: state.lin_vel,
            ang_vel: state.ang_vel,
            mass: Some(p.mass),
            inertia_scale: p.inertia_scale,
            user: i as u64,
            ..Default::default()
        });
        let shapes = if p.debris_shapes.is_empty() {
            vec![(Shape::Ball(0.1), Isometry::IDENTITY)]
        } else {
            p.debris_shapes.clone()
        };
        for (shape, iso) in &shapes {
            let mut c = ColliderDesc::new(shape.clone());
            c.offset = iso.pos;
            c.rot = iso.rot;
            c.groups = groups_debris();
            world.add_collider(body, &c);
        }
        let p = &mut v.parts[i];
        p.body = body;
        p.joint = None;
        p.attached = false;
        p.shapes = shapes;
        p.colliders.clear();
        if i == part {
            out.body = body;
        } else {
            out.carried.push((i, body));
        }
    }
    Ok(out)
}
