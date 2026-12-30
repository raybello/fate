//! What hits do to a vehicle: the impact solver boost, breakage and parts
//! coming off.

use super::*;

/// After the physics step: a hard contact on a frame or bed collider breaks
/// off the panels mounted near the contact point (see `ImpactBreakDef`).
/// Their joints are removed, so [`detach_broken_parts`] picks them up.
///
/// It stands down when the damage model is installed ([`crate::damage`]),
/// which breaks panels by their health instead.
pub fn impact_breakage(
    mut p: ResMut<Physics>,
    vehicles: Option<Res<Vehicles>>,
    damage: Option<Res<crate::damage::DamageRules>>,
) {
    let Some(vehicles) = vehicles else { return };
    if damage.is_some() {
        return;
    }
    let hits: Vec<(
        fate_sim::ColliderHandle,
        fate_sim::ColliderHandle,
        f32,
        Vec3,
    )> = p
        .events
        .iter()
        .filter_map(|e| match e {
            PhysicsEvent::Contact {
                a,
                b,
                impulse,
                point,
            } => Some((*a, *b, *impulse, *point)),
            _ => None,
        })
        .collect();
    let mut extra = Vec::new();
    for entry in &vehicles.0 {
        let Some(ib) = &entry.impact_break else {
            continue;
        };
        let a = &entry.assembly;
        let Some(owner) = a
            .parts
            .iter()
            .position(|pt| pt.kind == fate_sim::vehicle::PartKind::Frame)
        else {
            continue;
        };
        let frame = &a.parts[owner];
        if !p.world.body_exists(frame.body) {
            continue;
        }
        let fs = p.world.body_state(frame.body);
        for &(ca, cb, impulse, point) in &hits {
            let hit_part = a.parts.iter().any(|pt| {
                matches!(
                    pt.kind,
                    fate_sim::vehicle::PartKind::Frame | fate_sim::vehicle::PartKind::Bed
                ) && (pt.colliders.contains(&ca) || pt.colliders.contains(&cb))
            });
            if !hit_part || impulse < ib.min_impulse_ns {
                continue;
            }
            // Contact point in the frame's rest (vehicle) space.
            let local = fs.rot.inverse() * (point - fs.pos);
            let point_vs = frame.pose_vs.pos + frame.pose_vs.rot * local;
            for pt in a
                .parts
                .iter()
                .filter(|pt| pt.attached && pt.kind == fate_sim::vehicle::PartKind::Panel)
            {
                if pt.pose_vs.pos.distance(point_vs) <= ib.radius_m
                    && let Some(j) = pt.joint
                    && p.world.joint_exists(j)
                {
                    p.world.remove_joint(j);
                    extra.push(PhysicsEvent::JointBroken { joint: j, impulse });
                }
            }
        }
    }
    p.events.extend(extra);
}

/// After the physics step: the impact solver boost (FATE-106, ADR 0005).
/// A frame or bed contact above `contact_impulse_ns`, or a frame velocity
/// change above `delta_v_mps` in one tick, gives every attached part body
/// `iterations` extra solver iterations for `ticks` ticks. The trigger is
/// sim state, so it is deterministic.
pub fn impact_boost(
    mut p: ResMut<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    couplings: Option<Res<crate::tow::Couplings>>,
    server_auth: Option<Res<crate::damage::ServerAuthority>>,
) {
    let Some(mut vehicles) = vehicles else { return };
    let client_only = server_auth.is_some();
    let hits: Vec<(fate_sim::ColliderHandle, fate_sim::ColliderHandle, f32)> = p
        .events
        .iter()
        .filter_map(|e| match e {
            PhysicsEvent::Contact { a, b, impulse, .. } => Some((*a, *b, *impulse)),
            _ => None,
        })
        .collect();
    // Vehicle-to-vehicle look-ahead (FATE-109): each vehicle's box as a
    // world-space AABB, swept by the relative velocity over the look-ahead
    // time; an overlap while closing boosts both vehicles.
    let boxes: Vec<Option<(Vec3, Vec3, Vec3)>> = vehicles
        .0
        .iter()
        .map(|e| {
            if client_only && !e.full_sim() {
                return None;
            }
            let d = e.impact_boost.as_ref()?;
            if !p.world.body_exists(e.assembly.root) {
                return None;
            }
            let s = p.world.body_state(e.assembly.root);
            let h = Vec3::new(
                d.probe_half_extents.0,
                d.probe_half_extents.1,
                d.probe_half_extents.2,
            );
            let m = fate_core::Mat3::from_quat(s.rot);
            let half = Vec3::new(
                m.x_axis.x.abs() * h.x + m.y_axis.x.abs() * h.y + m.z_axis.x.abs() * h.z,
                m.x_axis.y.abs() * h.x + m.y_axis.y.abs() * h.y + m.z_axis.y.abs() * h.z,
                m.x_axis.z.abs() * h.x + m.y_axis.z.abs() * h.y + m.z_axis.z.abs() * h.z,
            );
            Some((s.pos, half, s.lin_vel))
        })
        .collect();
    let mut closing = vec![false; boxes.len()];
    for i in 0..boxes.len() {
        let (Some((pi, hi, vi)), Some(def)) = (boxes[i], vehicles.0[i].impact_boost.as_ref())
        else {
            continue;
        };
        for j in i + 1..boxes.len() {
            let Some((pj, hj, vj)) = boxes[j] else {
                continue;
            };
            // A tractor and its trailer always overlap; they are not about
            // to collide (FATE-109).
            let (ei, ej) = (vehicles.0[i].entity, vehicles.0[j].entity);
            if couplings.as_ref().is_some_and(|c| {
                c.0.iter().any(|k| {
                    (k.tractor == ei && k.trailer == ej) || (k.tractor == ej && k.trailer == ei)
                })
            }) {
                continue;
            }
            let rel = vi - vj;
            let gap = pj - pi;
            if rel.length() < def.min_speed_mps || rel.dot(gap) <= 0.0 {
                continue;
            }
            // Swept box: i's AABB at t = 0 and at t = look-ahead, unioned.
            let end = pi + rel * def.lookahead_s;
            let lo = (pi - hi).min(end - hi);
            let hi_ = (pi + hi).max(end + hi);
            let (lo_j, hi_j) = (pj - hj, pj + hj);
            if lo.cmple(hi_j).all() && lo_j.cmple(hi_).all() {
                closing[i] = true;
                closing[j] = true;
            }
        }
    }
    for (k, entry) in vehicles.0.iter_mut().enumerate() {
        if client_only && !entry.full_sim() {
            continue;
        }
        let Some(def) = entry.impact_boost.clone() else {
            continue;
        };
        let a = &entry.assembly;
        if !p.world.body_exists(a.root) {
            continue;
        }
        let frame = p.world.body_state(a.root);
        let v = frame.lin_vel;
        let dv = (v - entry.prev_vel).length();
        entry.prev_vel = v;
        // Look-ahead: sweep a vehicle-sized box along the velocity; a face-on
        // terrain hit within `lookahead_s` starts the boost before the impact.
        let speed = v.length();
        let ahead = speed > def.min_speed_mps && {
            let dir = v / speed;
            let up = frame.rot * Vec3::Y;
            let he = def.probe_half_extents;
            let shape = fate_sim::Shape::Cuboid(Vec3::new(he.0, he.1, he.2));
            // Raised so the box clears the ground it drives on.
            let pos = frame.pos + up * (he.1 + 0.3);
            let filter = fate_sim::QueryFilter {
                groups: fate_sim::CollisionGroups::new(
                    fate_sim::groups::ALL,
                    fate_sim::groups::TERRAIN,
                ),
                exclude_body: Some(a.root),
                exclude_sensors: true,
                exclude_fixed: false,
            };
            p.world
                .shape_cast(&shape, pos, frame.rot, dir, speed * def.lookahead_s, filter)
                .is_some_and(|h| h.normal.dot(-dir) > 0.7)
        };
        let hit = hits.iter().any(|&(ca, cb, imp)| {
            imp >= def.contact_impulse_ns
                && a.parts.iter().any(|pt| {
                    pt.attached && (pt.colliders.contains(&ca) || pt.colliders.contains(&cb))
                })
        });
        let set = |world: &mut fate_sim::RapierWorld, n: u32| {
            for pt in a.parts.iter().filter(|pt| pt.attached) {
                if world.body_exists(pt.body) {
                    world.set_extra_solver_iterations(pt.body, n);
                }
            }
        };
        if hit || ahead || closing[k] || dv > def.delta_v_mps {
            if entry.boost_left == 0 {
                set(&mut p.world, def.iterations);
            }
            entry.boost_left = def.ticks;
        } else if entry.boost_left > 0 {
            entry.boost_left -= 1;
            if entry.boost_left == 0 {
                set(&mut p.world, 0);
            }
        }
    }
}

/// After the physics step: every part whose joint broke becomes debris.
pub fn detach_broken_parts(
    mut commands: Commands,
    mut p: ResMut<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    mut q: Query<(&mut SimBody, &mut BodyShapes)>,
) {
    let Some(mut vehicles) = vehicles else {
        return;
    };
    let broken: Vec<_> = p
        .events
        .iter()
        .filter_map(|e| match e {
            PhysicsEvent::JointBroken { joint, .. } => Some(*joint),
            _ => None,
        })
        .collect();
    for joint in broken {
        for entry in vehicles.0.iter_mut() {
            let Some(idx) = entry
                .assembly
                .parts
                .iter()
                .position(|pt| pt.attached && pt.joint == Some(joint))
            else {
                continue;
            };
            detach_part(&mut commands, &mut p.world, entry, idx, &mut q);
        }
    }
}

/// Detaches part `idx` (and the parts mounted on it) from `entry` as debris:
/// repoints each part entity at its debris body and swaps [`PartOf`] for
/// [`DebrisOf`]. Returns the part indices that came off, or none if the part
/// could not be detached.
pub fn detach_part(
    commands: &mut Commands,
    world: &mut fate_sim::RapierWorld,
    entry: &mut VehicleEntry,
    idx: usize,
    q: &mut Query<(&mut SimBody, &mut BodyShapes)>,
) -> Vec<usize> {
    let Ok(d) = vehicle::detach(world, &mut entry.assembly, idx) else {
        return Vec::new();
    };
    let mut off = Vec::new();
    for (i, body) in std::iter::once((d.part, d.body)).chain(d.carried) {
        let e = entry.parts[i];
        if let Ok((mut sb, mut shapes)) = q.get_mut(e) {
            sb.0 = body;
            let pt = &entry.assembly.parts[i];
            if shapes.shapes.is_empty() {
                // Hidden parts become visible once they break off.
                shapes.shapes = pt.shapes.clone();
            }
        }
        commands
            .entity(e)
            .remove::<PartOf>()
            .insert(DebrisOf(entry.entity));
        off.push(i);
    }
    off
}
