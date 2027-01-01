//! Builds a vehicle from its definition into the world, and removes it.

use super::*;

/// Assembles `def` at `at` into the app's physics world and spawns its entities.
pub fn spawn_vehicle(
    app: &mut App,
    def: &VehicleDef,
    lib: &PartLibrary,
    at: Isometry,
) -> Result<Entity, VehicleError> {
    spawn_vehicle_in(&mut app.world, def, lib, at)
}

/// Checks that `def` can be assembled and spawned from `lib` without mutating
/// the physics world or ECS. Used by [`crate::garage::rebuild`] so a failed
/// rebuild leaves the existing vehicle intact while preserving teardown-before-
/// spawn physics handle order.
pub fn validate_vehicle(
    def: &VehicleDef,
    lib: &PartLibrary,
    at: Isometry,
) -> Result<(), VehicleError> {
    let mut dry = DryRunWorld::default();
    let assembly = vehicle::assemble(&mut dry, def, lib, at)?;
    check_anti_roll(&assembly, def)?;
    walking_beam_corners(&assembly, def)?;
    Ok(())
}

fn check_anti_roll(
    assembly: &VehicleAssembly,
    def: &VehicleDef,
) -> Result<Vec<(usize, usize, f32)>, VehicleError> {
    let mut anti_roll = Vec::new();
    for bar in &def.anti_roll {
        let find = |a: &str| {
            assembly
                .mounted_at(a)
                .ok_or_else(|| VehicleError::Assembly {
                    vehicle: def.id.clone(),
                    message: format!("anti-roll bar: nothing is mounted at {a}"),
                })
        };
        anti_roll.push((find(&bar.left)?, find(&bar.right)?, bar.stiffness_nm_rad));
    }
    Ok(anti_roll)
}

struct WalkingBeamCorners {
    wf: usize,
    af: usize,
    wr: usize,
    ar: usize,
    share: f32,
}

fn walking_beam_corners(
    assembly: &VehicleAssembly,
    def: &VehicleDef,
) -> Result<Vec<WalkingBeamCorners>, VehicleError> {
    let arm = |corner: &str| -> Option<(usize, usize)> {
        let i = assembly.wheels.iter().position(|w| {
            let mut ch = corner.chars();
            Some(w.axle) == ch.next() && Some(w.left) == ch.next().map(|c| c == 'l')
        })?;
        let part = assembly.parts[assembly.wheels[i].part].parent?;
        Some((i, assembly.parts[part].parent?))
    };
    let mut out = Vec::with_capacity(def.walking_beams.len());
    for beam in &def.walking_beams {
        let (Some((wf, af)), Some((wr, ar))) = (arm(&beam.front), arm(&beam.rear)) else {
            return Err(VehicleError::Assembly {
                vehicle: def.id.clone(),
                message: format!(
                    "walking beam {} / {}: no such corners",
                    beam.front, beam.rear
                ),
            });
        };
        out.push(WalkingBeamCorners {
            wf,
            af,
            wr,
            ar,
            share: beam.share,
        });
    }
    Ok(out)
}

/// No-op [`PhysicsWorld`] for [`validate_vehicle`].
#[derive(Default)]
struct DryRunWorld {
    bodies: Vec<fate_sim::BodyState>,
    next_collider: u32,
    next_joint: u32,
}

impl PhysicsWorld for DryRunWorld {
    fn add_body(&mut self, d: &fate_sim::BodyDesc) -> BodyHandle {
        let idx = self.bodies.len() as u32;
        self.bodies.push(fate_sim::BodyState {
            pos: d.pos,
            rot: d.rot,
            lin_vel: d.lin_vel,
            ang_vel: d.ang_vel,
            sleeping: false,
        });
        BodyHandle(idx)
    }
    fn add_collider(
        &mut self,
        _body: BodyHandle,
        _d: &fate_sim::ColliderDesc,
    ) -> fate_sim::ColliderHandle {
        let idx = self.next_collider;
        self.next_collider += 1;
        fate_sim::ColliderHandle(idx)
    }
    fn add_joint(&mut self, _d: &fate_sim::JointDesc) -> JointHandle {
        let idx = self.next_joint;
        self.next_joint += 1;
        JointHandle(idx)
    }
    fn remove_body(&mut self, _h: BodyHandle) {}
    fn remove_joint(&mut self, _h: JointHandle) {}
    fn body_exists(&self, h: BodyHandle) -> bool {
        (h.0 as usize) < self.bodies.len()
    }
    fn joint_exists(&self, h: JointHandle) -> bool {
        h.0 < self.next_joint
    }
    fn set_motor(&mut self, _j: JointHandle, _target_vel: f32, _max_torque: f32) {}
    fn apply_force_at(&mut self, _b: BodyHandle, _f: Vec3, _point: Vec3) {}
    fn apply_torque(&mut self, _b: BodyHandle, _t: Vec3) {}
    fn body_state(&self, b: BodyHandle) -> fate_sim::BodyState {
        self.bodies.get(b.0 as usize).copied().unwrap_or_default()
    }
    fn set_body_state(&mut self, b: BodyHandle, s: &fate_sim::BodyState) {
        if let Some(slot) = self.bodies.get_mut(b.0 as usize) {
            *slot = *s;
        }
    }
    fn shift_origin(&mut self, _offset: Vec3) {}
    fn step(&mut self, _cfg: &fate_sim::StepConfig, _events: &mut Vec<PhysicsEvent>) {}
    fn raycast(
        &self,
        _origin: Vec3,
        _dir: Vec3,
        _max: f32,
        _filter: QueryFilter,
    ) -> Option<RayHit> {
        None
    }
    fn shape_cast(
        &self,
        _shape: &fate_sim::Shape,
        _pos: Vec3,
        _rot: Quat,
        _dir: Vec3,
        _max: f32,
        _filter: QueryFilter,
    ) -> Option<fate_sim::ShapeHit> {
        None
    }
    fn snapshot(&self) -> Vec<u8> {
        Vec::new()
    }
    fn restore(&mut self, _bytes: &[u8]) {}
    fn state_hash(&self) -> u64 {
        0
    }
    fn set_spring(&mut self, _j: JointHandle, _rest: f32, _stiffness: f32, _damping: f32) {}
    fn remove_collider(&mut self, _c: fate_sim::ColliderHandle) {}
    fn set_body_mass(&mut self, _b: BodyHandle, _mass: f32) {}
}

/// [`spawn_vehicle`] on a bare world (exclusive systems, the garage).
pub fn spawn_vehicle_in(
    world: &mut World,
    def: &VehicleDef,
    lib: &PartLibrary,
    at: Isometry,
) -> Result<Entity, VehicleError> {
    let assembly = {
        let mut p = world.resource_mut::<Physics>();
        vehicle::assemble(&mut p.world, def, lib, at)?
    };
    let mut anti_roll = check_anti_roll(&assembly, def)?;
    let tires = wheel_tires(&assembly, def, lib);
    let n_wheels = assembly.wheels.len();
    let steer_geometry = steer_geometry(&assembly);
    let cargo = crate::cargo::VehicleCargo::new(&assembly, def.cargo.as_ref(), lib);
    let mut ride_compression = vec![0.0; assembly.wheels.len()];
    for (i, t) in tires.iter().enumerate() {
        if let Some((ji, rest, _)) = t.spring {
            let j = &assembly.joints[ji];
            let pose = |b: BodyHandle| {
                assembly
                    .parts
                    .iter()
                    .find(|p| p.body == b)
                    .map(|p| p.pose_vs)
                    .unwrap_or(Isometry::IDENTITY)
            };
            let (pa, pb) = (pose(j.a), pose(j.b));
            let len = (pa.pos + pa.rot * j.anchor_a).distance(pb.pos + pb.rot * j.anchor_b);
            ride_compression[i] = rest - len;
        }
    }
    // Walking-beam tandems (FATE-109): a torsion bar of negative stiffness
    // between the two arms on one beam takes `share` of the stiffness out of
    // the mode where the axles move opposite ways, so the pair shares its
    // load; the anti-roll machinery applies it.
    for beam in walking_beam_corners(&assembly, def)? {
        let k_eq = |i: usize| -> f32 {
            let k = tires[i].spring.map_or(0.0, |s| s.2);
            arm_lever(&assembly, &tires[i]).map_or(0.0, |l| k * l * l)
        };
        let kb = -0.5 * beam.share * 0.5 * (k_eq(beam.wf) + k_eq(beam.wr));
        anti_roll.push((beam.af, beam.ar, kb));
    }
    let anti_roll_rate = anti_roll
        .iter()
        .filter_map(|&(l, r, k)| {
            let corner = |arm: usize| {
                (0..assembly.wheels.len()).find(|&i| {
                    let w = &assembly.parts[assembly.wheels[i].part];
                    w.parent.and_then(|h| assembly.parts[h].parent) == Some(arm)
                })
            };
            let (cl, cr) = (corner(l)?, corner(r)?);
            let lever = arm_lever(&assembly, &tires[cl])?;
            Some((cl, cr, k / (lever * lever)))
        })
        .collect();
    // The swivel axis is up: a revolute about the anchor's X, so X goes up.
    let up = Quat::from_rotation_arc(Vec3::X, Vec3::Y);
    let hitch = def.hitch.as_ref().and_then(|h| {
        // A part's anchor (the fifth-wheel plate), else a model node on the
        // frame (the cab truck's body mount).
        let on_part = assembly.parts.iter().enumerate().find_map(|(i, p)| {
            let a = lib
                .part(&p.part_id)?
                .anchors
                .iter()
                .find(|a| a.name == h.anchor)?;
            Some((
                i,
                Isometry {
                    pos: Vec3::from(a.pos),
                    rot: up,
                },
            ))
        });
        let on_frame = || {
            let model = lib.models.get(def.model.as_ref()?)?;
            let n = model.node(&h.anchor)?.world;
            let frame = assembly.parts[0].pose_vs;
            Some((
                0,
                Isometry {
                    pos: frame.rot.inverse() * (n.pos - frame.pos),
                    rot: frame.rot.inverse() * up,
                },
            ))
        };
        let (i, local) = on_part.or_else(on_frame)?;
        Some((i, local, h.clone()))
    });
    let kingpin = def.towed.as_ref().and_then(|t| {
        let model = lib.models.get(def.model.as_ref()?)?;
        let k = model.node(&t.kingpin)?.world;
        let frame = assembly.parts[0].pose_vs;
        Some(Isometry {
            pos: frame.rot.inverse() * (k.pos - frame.pos),
            rot: frame.rot.inverse() * up,
        })
    });
    let drivetrain = drivetrain_def(&assembly, def, lib, &tires).map(|d| {
        let s = Drivetrain::new(&d);
        (d, s)
    });
    let v = world
        .spawn((
            Vehicle { id: def.id.clone() },
            VehicleController::default(),
            ControlState::default(),
        ))
        .id();
    let mut parts = Vec::with_capacity(assembly.parts.len());
    for (i, part) in assembly.parts.iter().enumerate() {
        let e = physics::track_in(
            world,
            part.body,
            BodyKind::Dynamic,
            part.render_shapes.clone(),
        );
        world.entity_mut(e).insert((
            PartOf(v),
            PartHealth {
                current: part.health,
                max: part.max_health,
            },
            PartSlot {
                index: i,
                part_id: part.part_id.clone(),
            },
        ));
        parts.push(e);
    }
    world.init_resource::<Vehicles>();
    world.resource_mut::<Vehicles>().0.push(VehicleEntry {
        entity: v,
        assembly,
        parts,
        controller: def.controller.clone(),
        anti_roll,
        impact_break: def.impact_break.clone(),
        tires,
        drivetrain,
        drive_telemetry: DrivetrainTelemetry::default(),
        aero: def.aero.clone(),
        wheel_torque: vec![0.0; n_wheels],
        impact_boost: def.impact_boost.clone(),
        boost_left: 0,
        prev_vel: Vec3::ZERO,
        suspension: def.suspension.clone(),
        susp: vec![SuspensionTelemetry::default(); n_wheels],
        steer_geometry,
        anti_roll_rate,
        reaction: def
            .drivetrain
            .as_ref()
            .map_or(Default::default(), |d| d.reaction),
        weapon_mounts: def.weapon_mounts.clone(),
        hitch,
        kingpin,
        ride_compression,
        cargo,
        effects: PartEffects::default(),
        lod_tier: 0,
        self_right: Default::default(),
    });
    // Its placement, for debris claims (FATE-136).
    let placed = crate::debris::place(world, at.pos);
    world.entity_mut(v).insert(placed);
    Ok(v)
}

/// The drivetrain from the mounted engine, gearbox and power cell and the
/// vehicle's diff choices; `None` if any is missing.
fn drivetrain_def(
    a: &VehicleAssembly,
    def: &VehicleDef,
    lib: &PartLibrary,
    tires: &[WheelTire],
) -> Option<DrivetrainDef> {
    use fate_sim::vehicle::PartStats;
    let spec = def.drivetrain.as_ref()?;
    let stats = |kind: fate_sim::vehicle::PartKind| {
        a.parts
            .iter()
            .find(|p| p.kind == kind)
            .and_then(|p| lib.part(&p.part_id))
            .map(|d| d.stats.clone())
    };
    let engine = match stats(fate_sim::vehicle::PartKind::Engine)? {
        PartStats::Engine(e) => e,
        _ => return None,
    };
    let gearbox = match stats(fate_sim::vehicle::PartKind::Transmission)? {
        PartStats::Gearbox(g) => g,
        _ => return None,
    };
    let battery = match stats(fate_sim::vehicle::PartKind::Battery)? {
        PartStats::Battery(b) => b,
        _ => return None,
    };
    let diff = |id: &str| match lib.part(id).map(|d| &d.stats) {
        Some(PartStats::Diff(d)) => Some(d.kind),
        _ => None,
    };
    Some(DrivetrainDef {
        engine,
        gearbox,
        front: diff(&spec.front_diff)?,
        rear: diff(&spec.rear_diff)?,
        centre: diff(&spec.centre_diff)?,
        battery,
        power: crate::power::PowerFile::builtin().cell,
        wheel_inertia: tires.first().map_or(1.0, |t| t.spin_inertia),
        axles: drive_axles(a, &spec.driven),
    })
}

fn wheel_tires(a: &VehicleAssembly, def: &VehicleDef, lib: &PartLibrary) -> Vec<WheelTire> {
    // Link joints follow the mounts, in `def.links` order.
    let first_link = a.joints.iter().position(|j| j.child.is_none());
    a.wheels
        .iter()
        .map(|w| {
            let part = &a.parts[w.part];
            let pdef = lib.part(&part.part_id);
            let tire = pdef.and_then(|d| d.tire()).cloned();
            let spin_inertia = 0.4 * part.mass * w.radius * w.radius * part.inertia_scale;
            let hub = part.parent.map(|h| &a.parts[h]);
            let arm = a.mounted_at(&format!("ANCHOR_susp_{}", part.suffix));
            let arm_mass = arm.map_or(0.0, |i| a.parts[i].mass);
            let unsprung_kg = part.mass + hub.map_or(0.0, |h| h.mass) + 0.5 * arm_mass;
            let spring = arm.and_then(|ai| {
                let arm_body = a.parts[ai].body;
                let (ji, _) = a.joints.iter().enumerate().find(|(_, j)| {
                    j.child.is_none() && !j.rigid && (j.a == arm_body || j.b == arm_body)
                })?;
                let link = def.links.get(ji - first_link?)?;
                match link.joint.kind {
                    JointKindDef::Spring {
                        rest, stiffness, ..
                    } => Some((ji, rest, stiffness)),
                    _ => None,
                }
            });
            WheelTire {
                tire,
                spring,
                unsprung_kg,
                spin_inertia,
                state: TireState::default(),
                telemetry: TireTelemetry::default(),
                ray: None,
            }
        })
        .collect()
}

/// Wheelbase (front steering axes to the mean of the other axles' wheel
/// centres) and front kingpin track (between the steering axes), m, in
/// vehicle space at assembly.
fn steer_geometry(a: &VehicleAssembly) -> (f32, f32) {
    let steer_at = |w: &vehicle::WheelRef| -> Option<Vec3> {
        let hub = a.parts[w.part].parent?;
        let arm = a.parts[hub].parent?;
        let j = a.joints.iter().find(|j| j.child == Some(hub))?;
        let arm_pose = a.parts[arm].pose_vs;
        Some(arm_pose.pos + arm_pose.rot * j.anchor_a)
    };
    let front: Vec<&vehicle::WheelRef> = a.wheels.iter().filter(|w| w.axle == 'f').collect();
    let (Some(fl), Some(fr)) = (
        front.iter().find(|w| w.left).and_then(|w| steer_at(w)),
        front.iter().find(|w| !w.left).and_then(|w| steer_at(w)),
    ) else {
        return (0.0, 0.0);
    };
    let others: Vec<Vec3> = a
        .wheels
        .iter()
        .filter(|w| w.axle != 'f')
        .map(|w| a.parts[w.part].pose_vs.pos)
        .collect();
    let rear = others.iter().copied().sum::<Vec3>() / others.len().max(1) as f32;
    let front = 0.5 * (fl + fr);
    ((front.z - rear.z).abs(), (fl.x - fr.x).abs())
}

/// Lever of a corner's arm, m: from its pivot to where the spring acts on it.
fn arm_lever(a: &VehicleAssembly, tire: &WheelTire) -> Option<f32> {
    let (ji, _, _) = tire.spring?;
    let spring = &a.joints[ji];
    let arm = a.parts.iter().position(|p| p.body == spring.b)?;
    let mount = a.joints.iter().find(|j| j.child == Some(arm))?;
    Some(spring.anchor_b.distance(mount.anchor_b).max(0.05))
}

/// The drivetrain's view of the axles: each axle's left and right wheel, in
/// the front group if it is the `f` axle, driven if listed (all when the
/// list is empty).
fn drive_axles(a: &VehicleAssembly, driven: &[String]) -> Vec<fate_sim::drivetrain::DriveAxle> {
    let mut out = Vec::new();
    for (i, w) in a.wheels.iter().enumerate() {
        if !w.left {
            continue;
        }
        let Some(r) = a.wheels.iter().position(|x| x.axle == w.axle && !x.left) else {
            continue;
        };
        out.push(fate_sim::drivetrain::DriveAxle {
            wheels: (i, r),
            front: w.axle == 'f',
            driven: driven.is_empty() || driven.iter().any(|d| d.starts_with(w.axle)),
        });
    }
    out
}

/// Removes vehicle `e` from the world (FATE-46: a wreck's husk): its
/// attached parts' bodies and entities, its entry in [`Vehicles`] (later
/// vehicles move up one place) and the entity. Parts that already broke off
/// stay as debris. Does nothing if `e` is not a vehicle.
pub fn despawn_vehicle(world: &mut World, e: Entity) {
    let Some(v) = world
        .get_resource::<Vehicles>()
        .and_then(|vs| vs.0.iter().position(|x| x.entity == e))
    else {
        return;
    };
    let entry = world.resource_mut::<Vehicles>().0.remove(v);
    let attached: Vec<(BodyHandle, Entity)> = entry
        .assembly
        .parts
        .iter()
        .zip(&entry.parts)
        .filter(|(p, _)| p.attached)
        .map(|(p, pe)| (p.body, *pe))
        .collect();
    {
        let mut p = world.resource_mut::<Physics>();
        for (b, _) in &attached {
            if p.world.body_exists(*b) {
                p.world.remove_body(*b);
            }
        }
    }
    if let Some(mut t) = world.get_resource_mut::<crate::terrain::Terrain>() {
        t.focus
            .retain(|(b, _)| !attached.iter().any(|(x, _)| x == b));
    }
    for (_, pe) in attached {
        if world.get_entity(pe).is_ok() {
            world.despawn(pe);
        }
    }
    if world.get_entity(e).is_ok() {
        world.despawn(e);
    }
}
