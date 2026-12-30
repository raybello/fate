//! The forces that drive a vehicle each tick: controls, drivetrain, brakes,
//! suspension and tyres.

use super::*;

/// Speed along the frame's forward axis above which the throttle asked for
/// the other way brakes instead of driving, m/s: the drivetrain changes
/// between reverse and first only below it (playtest finding 11).
const AGAINST_TRAVEL_MPS: f32 = 1.0;

/// The controls for a vehicle moving at `forward_mps` along its nose: a
/// throttle for the other direction brakes to a stop first, then the
/// gearbox changes direction (forward throttle while rolling backwards used
/// to keep reverse and speed the truck up backwards).
fn against_travel(mut c: VehicleController, forward_mps: f32) -> VehicleController {
    let opposed = if c.reverse {
        forward_mps > AGAINST_TRAVEL_MPS
    } else {
        forward_mps < -AGAINST_TRAVEL_MPS
    };
    if opposed && c.throttle > 0.0 {
        c.brake = c.brake.max(c.throttle);
        c.throttle = 0.0;
        // Keep the gear the vehicle is rolling in until it is slow.
        c.reverse = forward_mps < 0.0;
    }
    c
}

/// The frame's velocity along its nose (−Z), m/s.
fn forward_speed(world: &fate_sim::RapierWorld, entry: &VehicleEntry) -> f32 {
    let f = world.body_state(entry.assembly.root);
    f.lin_vel.dot(f.rot * Vec3::NEG_Z)
}

/// Steps the drivetrain from the wheel spin rates and the controls, and
/// applies drag to the frame.
/// The empty cell's governor (FATE-97 follow-up): the throttle fades to 0
/// over the last 2 km/h below `empty_top_kmh`, so the floor's power climbs
/// the steepest road without making the empty vehicle fast on the flat.
fn empty_governor(def: &DrivetrainDef, charge_kwh: f32, speed_kmh: f32) -> f32 {
    if def.battery.capacity_kwh <= 0.0 || charge_kwh > 0.0 {
        return 1.0;
    }
    ((def.power.empty_top_kmh - speed_kmh) / 2.0).clamp(0.0, 1.0)
}

fn step_drivetrain(
    world: &mut fate_sim::RapierWorld,
    entry: &mut VehicleEntry,
    c: VehicleController,
    dt: f32,
) {
    let a = &entry.assembly;
    let mut omegas = vec![0.0f32; a.wheels.len()];
    for (i, w) in a.wheels.iter().enumerate() {
        if a.parts[w.part].attached {
            let s = world.body_state(w.body);
            omegas[i] = -s.ang_vel.dot(s.rot * Vec3::X);
        }
    }
    let fx = entry.effects;
    let speed_kmh = forward_speed(world, entry).abs() * 3.6;
    if let Some((def, dt_state)) = &mut entry.drivetrain {
        let throttle = if fx.engine_dead {
            0.0
        } else {
            c.throttle * empty_governor(def, dt_state.charge_kwh, speed_kmh)
        };
        // A stuck gearbox holds its gear: manual, no shifts, and reverse
        // only if it is already in reverse.
        let input = DriveInput {
            throttle,
            reverse: if fx.gear_stuck {
                dt_state.gear < 0
            } else {
                c.reverse
            },
            manual: c.manual || fx.gear_stuck,
            shift_up: c.shift_up && !fx.gear_stuck,
            shift_down: c.shift_down && !fx.gear_stuck,
            low_range: c.low_range,
            ability_kw: 0.0,
        };
        entry.wheel_torque = dt_state.step(def, dt, &omegas, &input);
        entry.drive_telemetry = dt_state.telemetry(def);
    }
    if let Some(aero) = &entry.aero {
        let f = world.body_state(a.root);
        let v = f.lin_vel;
        let speed = v.length();
        if speed > 1e-4 {
            let mass = a.attached_mass();
            // Below 0.1 m/s rolling resistance fades with speed, so a free
            // wheel's last creep dies away instead of rolling on (FATE-113:
            // a tyre spring has no sphere sunk in the ground to stop it).
            let creep = (speed / 0.1).min(1.0);
            let drag = 0.5 * aero.air_density * aero.cd_a_m2 * speed * speed
                + aero.rolling * mass * 9.81 * creep;
            // On the vehicle's centreline (FATE-104): the frame's origin can
            // sit off it (the art pickup's is 1 cm left), and drag pushed
            // there turned the pickup at speed.
            let off = a.parts.first().map_or(0.0, |p| p.pose_vs.pos.x);
            let at = f.pos + f.rot * Vec3::new(-off, 0.0, 0.0);
            world.apply_force_at(a.root, -v / speed * drag, at);
        }
    }
}

/// Velocity of a body's point `p` (world space).
fn point_vel(s: &fate_sim::BodyState, p: Vec3) -> Vec3 {
    s.lin_vel + s.ang_vel.cross(p - s.pos)
}

/// Re-linearises each corner's spring link for this tick (FATE-107): the
/// progressive spring, end stops and two-rate damper become the joint's
/// rate, rest length and damping, so the solver keeps them implicit. Fills
/// [`VehicleEntry::susp`] either way; the tyre load uses its spring force.
fn apply_suspension(world: &mut fate_sim::RapierWorld, entry: &mut VehicleEntry) {
    let a = &entry.assembly;
    let frame = world.body_state(a.root);
    for i in 0..a.wheels.len() {
        let mut t = SuspensionTelemetry::default();
        let arm = a.parts[a.wheels[i].part]
            .parent
            .and_then(|h| a.parts[h].parent);
        if let Some(arm) = arm {
            t.arm_angle = rel_angle(frame.rot, world.body_state(a.parts[arm].body).rot, 0);
        }
        let Some((ji, rest, k)) = entry.tires[i].spring else {
            entry.susp[i] = t;
            continue;
        };
        let j = &a.joints[ji];
        if !j.alive || !world.joint_exists(j.joint) {
            entry.susp[i] = t;
            continue;
        }
        let sa = world.body_state(j.a);
        let sb = world.body_state(j.b);
        let (pa, pb) = (sa.pos + sa.rot * j.anchor_a, sb.pos + sb.rot * j.anchor_b);
        let d = pb - pa;
        let len = d.length();
        let dir = d / len.max(1e-6);
        let c = rest - len;
        let v = -(point_vel(&sb, pb) - point_vel(&sa, pa)).dot(dir);
        t.compression_m = c;
        t.travel_m = c - entry.ride_compression[i];
        t.speed_mps = v;
        match &entry.suspension {
            Some(s) => {
                let cd = if a.wheels[i].axle == 'f' {
                    &s.front
                } else {
                    &s.rear
                };
                let (f, rate) = cd.spring(k, c);
                let fd = cd.damper(v);
                let damping = if v.abs() > 1e-4 {
                    fd / v
                } else if v >= 0.0 {
                    cd.bump_low_ns_m
                } else {
                    cd.rebound_low_ns_m
                };
                // Tangent at this length: F ≈ rate · ((len + f / rate) − l).
                world.set_spring(j.joint, len + f / rate, rate, damping);
                t.spring_n = f;
                t.damper_n = fd;
                t.bump_stop = c > cd.bump_stop_at_m;
                t.droop_stop = -c > cd.droop_at_m;
            }
            None => t.spring_n = k * c,
        }
        entry.susp[i] = t;
    }
}

/// Wheel load from the anti-roll bars, N per corner: the more compressed
/// side of an axle carries `k_w (c_i − c_j)` more.
fn anti_roll_load(entry: &VehicleEntry) -> Vec<f32> {
    let mut out = vec![0.0; entry.susp.len()];
    for &(l, r, kw) in &entry.anti_roll_rate {
        let d = entry.susp[l].compression_m - entry.susp[r].compression_m;
        out[l] += kw * d;
        out[r] -= kw * d;
    }
    out
}

/// Runs the tyre model on every wheel of every vehicle (spec 06b §4).
fn apply_tires(
    world: &mut fate_sim::RapierWorld,
    model: &TireModelDef,
    surfaces: &dyn Fn(&RayHit) -> Surface,
    entry: &mut VehicleEntry,
    controls: VehicleController,
    dt: f32,
    springs: &mut Vec<RaySpring>,
) {
    let a = &entry.assembly;
    let frame = world.body_state(a.root);
    let up = frame.rot * Vec3::Y;
    let corner_mass = a.attached_mass() / 4.0;
    let caster = entry
        .controller
        .as_ref()
        .map_or(0.0, |c| c.steering.caster_trail_m);
    let arb = anti_roll_load(entry);
    for (i, w) in a.wheels.iter().enumerate() {
        let wt = &mut entry.tires[i];
        let part = &a.parts[w.part];
        let Some(stats) = &wt.tire else { continue };
        let Some(hub) = part.parent.map(|h| &a.parts[h]) else {
            continue;
        };
        // What the tyre's own spring did last tick (FATE-113).
        let last = wt.ray.and_then(|k| world.ray_spring_out().get(k).copied());
        wt.ray = None;
        if !part.attached || !hub.attached {
            wt.telemetry = TireTelemetry::default();
            continue;
        }
        // The tyre's vertical spring: a ray from the wheel centre down to
        // the ground; the sphere collider, `travel_m` smaller, is the rim's
        // backstop. A flat tyre rides on its rim. The spring is preloaded so
        // that under its nominal load the wheel centre sits at the tyre's
        // radius, as a rigid tyre's would: ride height does not change.
        if let Some(v) = stats.vertical
            && !wt.state.punctured
        {
            let nominal = stats.nominal_load_n.unwrap_or(model.nominal_load_n);
            wt.ray = Some(springs.len());
            springs.push(RaySpring {
                body: part.body,
                origin: Vec3::ZERO,
                dir: -up,
                length: w.radius + nominal / v.stiffness_n_m.max(1.0),
                max_compression: nominal / v.stiffness_n_m.max(1.0) + v.travel_m,
                stiffness: v.stiffness_n_m,
                damping: v.damping_ns_m,
                filter: QueryFilter {
                    groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
                    exclude_body: Some(part.body),
                    exclude_sensors: true,
                    exclude_fixed: false,
                },
            });
        }
        let spring_n = wt.spring.map_or(corner_mass * 9.81, |(ji, _, _)| {
            if a.joints[ji].alive {
                entry.susp[i].spring_n + arb[i]
            } else {
                0.0
            }
        });
        let braked = controls.brake > 0.0 || (controls.handbrake && w.axle != 'f');
        let jack = arm_jacking(world, a, wt, w, up, braked);
        // The estimate: the corner spring carries the contact load plus the
        // moment the tyre's longitudinal force puts on the arm (FATE-121);
        // take that out.
        let estimate = (spring_n + wt.unsprung_kg * 9.81 - jack * wt.telemetry.fx).max(0.0);
        // A compliant tyre's load is its own spring's force (FATE-113): no
        // estimate and no feedback. Squashed onto the rim, the backstop
        // carries the rest, so the estimate counts there too, but it may add
        // at most the spring's own force at the rim: the estimate holds the
        // suspension's end-stop force, a spike of several times the load.
        let load_n = match (last, stats.vertical) {
            (Some(o), Some(v)) => {
                let rim = stats.nominal_load_n.unwrap_or(model.nominal_load_n)
                    / v.stiffness_n_m.max(1.0)
                    + v.travel_m;
                if o.compression >= rim - 1e-4 {
                    o.force.max(estimate.min(o.force + v.stiffness_n_m * rim))
                } else {
                    o.force
                }
            }
            _ => estimate,
        };
        let input = tire::WheelInput {
            wheel: part.body,
            hub: hub.body,
            radius: w.radius,
            spin_inertia: wt.spin_inertia,
            tire: stats,
            load_n,
            corner_mass,
            up,
            brake_hold: braked,
            caster_trail_m: if w.axle == 'f' { caster } else { 0.0 },
        };
        wt.telemetry = tire::apply(world, model, &input, &mut wt.state, dt, surfaces);
        if let Some(o) = last {
            // From the unloaded tyre.
            wt.telemetry.deflection_m = o.compression.max(0.0);
            wt.telemetry.spring_n = o.force;
        }
    }
}

/// Below this wheel speed the foot brake holds without ABS, m/s: slip
/// ratios mean nothing near a standstill, and a parked vehicle must hold.
pub const ABS_MIN_SPEED_MPS: f32 = 3.0;

/// Ticks the ABS takes to correct a slip error: 6 (0.1 s) keeps a heavy
/// rig's wheels from chattering; 3 shook the semi's coupling.
const ABS_TICKS: f32 = 6.0;

/// The foot brake's torque on wheel `i` (FATE-121), as ABS gives it: the
/// tyre's own torque `|Fx| r` plus a correction that drives the slip ratio
/// to `abs_slip` (near peak grip) within [`ABS_TICKS`], capped by the
/// pedal's `full` torque. Each wheel's brake force then follows its own
/// load, so the lightly loaded rear does not lock first and the front keeps
/// steering. Below [`ABS_MIN_SPEED_MPS`] the pedal acts directly.
fn foot_brake(
    entry: &VehicleEntry,
    i: usize,
    full: f32,
    abs_slip: f32,
    speed: f32,
    dt: f32,
) -> f32 {
    let (Some(t), Some(w)) = (entry.tires.get(i), entry.assembly.wheels.get(i)) else {
        return full;
    };
    let tl = &t.telemetry;
    if !tl.contact || speed < ABS_MIN_SPEED_MPS {
        return full;
    }
    // Torque per unit of slip error that closes it in ABS_TICKS: a slip
    // change Δκ needs Δω = Δκ v / r.
    let gain = t.spin_inertia * speed / (w.radius * ABS_TICKS * dt);
    (tl.fx.abs() * w.radius + gain * (tl.kappa - abs_slip)).clamp(0.0, full)
}

/// How much of a braked tyre's longitudinal force the spring mistakes for
/// load (FATE-121): the spring reads `N + jack · Fx`. The brake reacts on the
/// hub or arm, so the wheel and arm turn as one about the arm's pivot, so `Fx` at the contact patch has a moment about
/// the pivot that compresses or extends the spring as a change in the normal
/// force `N` would (anti-dive, anti-lift and anti-squat).
///
/// `jack = ((d_patch × heading) · x) / ((d_patch × up) · x)`, with `d_patch`
/// from the pivot to the patch and `x` the pivot axis. 0 when the wheel is
/// not braked or has no sprung arm. An unbraked wheel passes `Fx` to the arm
/// at its axle, near the pivot's height; that small term is left out,
/// because feeding a one-tick-old `Fx` back into the load only added noise
/// over kerbs. A live axle's drive torque also reacts on the arm (the
/// pickup); its tests are calibrated without the term, so it is left out
/// too (see docs/architecture/sim.md, FATE-121).
fn arm_jacking(
    world: &fate_sim::RapierWorld,
    a: &VehicleAssembly,
    wt: &WheelTire,
    w: &vehicle::WheelRef,
    up: Vec3,
    braked: bool,
) -> f32 {
    if !braked {
        return 0.0;
    }
    let Some((ji, _, _)) = wt.spring else {
        return 0.0;
    };
    let spring = &a.joints[ji];
    let Some(arm) = a.parts.iter().position(|p| p.body == spring.b) else {
        return 0.0;
    };
    let Some(mount) = a.joints.iter().find(|j| j.child == Some(arm) && j.alive) else {
        return 0.0;
    };
    let parent = world.body_state(mount.a);
    let pivot = parent.pos + parent.rot * mount.anchor_a;
    let x = parent.rot * a.parts[arm].joint_axis.normalize_or_zero();
    let patch = world.body_state(w.body).pos - up * w.radius;
    let heading = up.cross(x).normalize_or_zero();
    let lever = (patch - pivot).cross(up).dot(x);
    if lever.abs() < 0.05 {
        return 0.0;
    }
    (patch - pivot).cross(heading).dot(x) / lever
}

/// Turns each vehicle's controls into joint motors and anti-roll torques,
/// before the physics step:
///
/// - **Steering:** the target angle is `−steer × steer_limit(speed)`; the
///   commanded angle moves toward it at most `rate_rad_s`; each front hub's
///   motor drives its angle to the command with a proportional gain.
/// - **Drivetrain (FATE-24):** the wheel torques from
///   [`fate_sim::drivetrain`] go through the spin-joint motors; the brake
///   holds all four wheels and the handbrake the rear two. Drag acts on the frame.
/// - **Anti-roll bars:** a torque `k (θ_left − θ_right)` twists the two arms
///   of an axle toward each other about the frame's X axis.
#[allow(clippy::too_many_arguments)] // Bevy system: one parameter per resource.
pub fn apply_vehicle_controls(
    mut p: ResMut<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    model: Option<Res<TireModel>>,
    surfaces: Option<Res<GroundSurfaces>>,
    terrain: Option<Res<crate::terrain::Terrain>>,
    origin: Option<Res<fate_core::WorldOrigin>>,
    couplings: Option<ResMut<crate::tow::Couplings>>,
    mut power: Option<ResMut<crate::power::PowerState>>,
    mut q: Query<(&VehicleController, &mut ControlState, Option<&DriverInput>)>,
    aliens: Option<Res<crate::ability_systems::Aliens>>,
) {
    let Some(mut vehicles) = vehicles else { return };
    let dt = p.cfg.dt;
    // Voxel terrain (FATE-28): a ray that hits a terrain collider reads the
    // material just under the hit point.
    let origin = origin.map(|o| *o).unwrap_or_default();
    let surface_of = |h: &RayHit| -> Surface {
        if let Some(t) = &terrain
            && t.colliders.owns(h.body)
        {
            let (_, m) = t
                .world
                .sample_exact(origin.to_world(h.point - h.normal * 0.05));
            if let Some(props) = fate_world::MaterialTable::builtin().get(m) {
                return surface_from_world(props.surface);
            }
        }
        surfaces.as_ref().map_or(Surface::Asphalt, |s| s.at(h))
    };
    // A towed vehicle brakes with its tractor, after the air brakes' lag
    // (FATE-109).
    let mut couplings = couplings;
    if let Some(c) = couplings.as_mut() {
        c.step_brakes(&p.world, dt, |e| q.get(e).map_or(0.0, |(c, _, _)| c.brake));
    }
    let mut springs = Vec::new();
    for entry in vehicles.0.iter_mut() {
        // At LOD tier 2 and 3 its parts are set aside (§20, `crate::lod`).
        if !entry.full_sim() {
            continue;
        }
        let tow_brake = couplings.as_ref().and_then(|c| c.brake_for(entry.entity));
        if p.world.body_exists(entry.assembly.root) {
            apply_suspension(&mut p.world, entry);
        }
        if let (Some(model), Some(_)) = (&model, &surfaces)
            && p.world.body_exists(entry.assembly.root)
        {
            let mut controls = against_travel(
                q.get(entry.entity).map(|(c, _, _)| *c).unwrap_or_default(),
                forward_speed(&p.world, entry),
            );
            if let Some(b) = tow_brake {
                controls.brake = b;
            }
            apply_tires(
                &mut p.world,
                &model.0,
                &surface_of,
                entry,
                controls,
                dt,
                &mut springs,
            );
        }
        if p.world.body_exists(entry.assembly.root) {
            let controls = against_travel(
                q.get(entry.entity).map(|(c, _, _)| *c).unwrap_or_default(),
                forward_speed(&p.world, entry),
            );
            step_drivetrain(&mut p.world, entry, controls, dt);
            // The power cell: grid-point charging and the readout (FATE-97).
            if let Some(ps) = power.as_deref_mut() {
                let s = p.world.body_state(entry.assembly.root);
                let o = origin;
                crate::power::tick(ps, entry, s.pos, s.lin_vel.length(), o, dt);
            }
        }
        let entry = &*entry;
        let a = &entry.assembly;
        if !p.world.body_exists(a.root) {
            continue;
        }
        let frame = p.world.body_state(a.root);
        let forward = frame.lin_vel.dot(frame.rot * Vec3::NEG_Z);
        if let (Some(def), Ok((c, mut st, driver))) = (&entry.controller, q.get_mut(entry.entity)) {
            let speed = frame.lin_vel.length();
            let s = &def.steering;
            // With the wheel near centre the hold eases off, so the tyres'
            // aligning torque (pneumatic plus caster trail) centres the wheels.
            // Only at speed: parked or crawling, the hold stays firm.
            let at_speed = ((speed - 3.0) / 5.0).clamp(0.0, 1.0);
            let centring = (1.0 - c.steer.abs() / 0.1).clamp(0.0, 1.0) * at_speed;
            let mut target = -c.steer * steer_limit(s, speed);
            // Added only when set, so a vehicle without trim keeps its exact
            // arithmetic (adding 0.0 turns a -0.0 command into +0.0).
            if s.trim_rad != 0.0 {
                target += s.trim_rad;
            }
            let hold_torque = s.max_torque_nm + (s.centred_torque_nm - s.max_torque_nm) * centring;
            // Sync (FATE-53, 07a §12): the driver's chips raise the steering
            // rate by stat × 0.15%.
            let rate = match driver
                .and_then(|d| crate::ability_systems::chips_of(aliens.as_deref(), d.0))
            {
                Some(t) => s.rate_rad_s * crate::abilities::chips().steer_mult(&t),
                None => s.rate_rad_s,
            };
            let step = rate * dt;
            st.steer_cmd += (target - st.steer_cmd).clamp(-step, step);
            let (wheelbase, track) = entry.steer_geometry;
            let angles = s.wheel_angles(st.steer_cmd, wheelbase, track);
            // The front axle steers: left wheel k = 0, right k = 1. First each
            // hub's angle error.
            let mut hubs: Vec<(usize, usize, JointHandle, usize, f32)> = Vec::with_capacity(2);
            for (wi, w) in a.wheels.iter().enumerate().filter(|(_, w)| w.axle == 'f') {
                let k = if w.left { 0 } else { 1 };
                let Some(hub) = a.parts[w.part].parent else {
                    continue;
                };
                let part = &a.parts[hub];
                // Only hubs on a steering joint (a trailer's front axle is fixed).
                if !part
                    .anchor
                    .as_deref()
                    .is_some_and(|n| n.starts_with("ANCHOR_steer"))
                {
                    continue;
                }
                let (Some(joint), Some(arm)) = (part.joint, part.parent) else {
                    continue;
                };
                if !part.attached || !p.world.joint_exists(joint) {
                    continue;
                }
                let ra = p.world.body_state(a.parts[arm].body).rot;
                let rh = p.world.body_state(part.body).rot;
                // Bump steer: a compressed wheel steers outward (left wheel
                // left, right wheel right) for a positive coefficient.
                let outward = if k == 0 { 1.0 } else { -1.0 };
                let bump = s.bump_steer_rad_per_m * entry.susp[wi].travel_m * outward;
                let err = angles[k] + bump - twist_angle(ra, rh, part.joint_axis);
                hubs.push((k, hub, joint, arm, err));
            }
            // Tie rods (FATE-109): the rack may go soft around centre (hands
            // off), but toe may not. Split the errors into the common part
            // (steering) and the differential part (toe): the hold torque
            // rises from the soft hold to the full hold with the toe's share,
            // so drive torque at the scrub radius cannot splay the wheels.
            let (e_c, e_d) = match hubs.as_slice() {
                [l, r] => (0.5 * (l.4 + r.4), 0.5 * (l.4 - r.4)),
                _ => (0.0, 0.0),
            };
            let toe_share = e_d.abs() / (e_c.abs() + e_d.abs() + 1e-4);
            let hold = hold_torque + (s.max_torque_nm - hold_torque) * toe_share;
            for &(k, hub, joint, arm, err) in &hubs {
                let part = &a.parts[hub];
                // Anti-windup: the integral term may add at most 0.5 rad/s.
                let cap = 0.5 / s.integral_gain.max(1e-6);
                st.steer_integral[k] = (st.steer_integral[k] + err * dt).clamp(-cap, cap);
                let rate = s.gain * err + s.integral_gain * st.steer_integral[k];
                p.world.set_motor(joint, rate, hold);
                if s.damper_nms_rad > 0.0 {
                    let arm_s = p.world.body_state(a.parts[arm].body);
                    let hub_s = p.world.body_state(part.body);
                    let axis = arm_s.rot * part.joint_axis.normalize_or_zero();
                    let w = (hub_s.ang_vel - arm_s.ang_vel).dot(axis);
                    let t = axis * (-s.damper_nms_rad * w);
                    p.world.apply_torque(part.body, t);
                    p.world.apply_torque(a.parts[arm].body, -t);
                }
            }
            let b = &def.brakes;
            let abs_slip = model.as_ref().map_or(-0.12, |m| m.0.abs_slip);
            for (i, w) in a.wheels.iter().enumerate() {
                if !a.parts[w.part].attached || !p.world.joint_exists(w.joint) {
                    continue;
                }
                let rear = w.axle != 'f';
                let brake = tow_brake.unwrap_or(against_travel(*c, forward).brake);
                if brake > 0.0 {
                    let full = b.brake_torque_nm * brake;
                    let speed = p.world.body_state(w.body).lin_vel.length();
                    let t = foot_brake(entry, i, full, abs_slip, speed, dt);
                    p.world.set_motor(w.joint, 0.0, t);
                } else if c.handbrake && rear {
                    p.world.set_motor(w.joint, 0.0, b.handbrake_torque_nm);
                } else {
                    // The drivetrain torque goes through the spin joint's
                    // motor: a target far beyond any speed, in the torque's
                    // direction, with the torque as the limit (forward spin
                    // is negative about +X).
                    let t = entry.wheel_torque[i];
                    let target = if t >= 0.0 { -400.0 } else { 400.0 };
                    p.world.set_motor(w.joint, target, t.abs());
                    // The motor reacts on the hub, as a live axle does. With
                    // the diff on the chassis, move the reaction there, so the
                    // arm carries only the tyre's force and the chassis pitches.
                    if let Some(hub) = a.parts[w.part].parent
                        && t != 0.0
                        && entry.reaction == fate_sim::vehicle::DriveReaction::Chassis
                    {
                        let hub_rot = p.world.body_state(a.parts[hub].body).rot;
                        let axis = hub_rot * a.parts[w.part].joint_axis.normalize_or_zero();
                        p.world.apply_torque(a.parts[hub].body, axis * -t);
                        p.world.apply_torque(a.root, axis * t);
                    }
                }
            }
        }
        let axis = frame.rot * Vec3::X;
        for &(l, r, k) in &entry.anti_roll {
            let (pl, pr) = (&a.parts[l], &a.parts[r]);
            if !pl.attached || !pr.attached {
                continue;
            }
            let tl = rel_angle(frame.rot, p.world.body_state(pl.body).rot, 0);
            let tr = rel_angle(frame.rot, p.world.body_state(pr.body).rot, 0);
            let torque = k * (tl - tr);
            p.world.apply_torque(pl.body, axis * -torque);
            p.world.apply_torque(pr.body, axis * torque);
        }
    }
    // Every vehicle's tyre springs, cast again each substep (FATE-113).
    p.world.set_ray_springs(&springs);
}
