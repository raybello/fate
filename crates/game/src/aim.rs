//! Aiming, self-excluding aim ray, Sync aim-assist cone, ballistic
//! convergence solver and read-only enemy views for the HUD (FATE-143).
//!
//! All sim-side math uses `libm` exclusively and deterministic entity ordering
//! so replays and multi-threaded runs agree bit-for-bit.

use bevy_ecs::prelude::*;
use fate_core::{InputFrame, Quat, Vec3};
use fate_sim::vehicle::Obb;
use fate_sim::{CollisionGroups, PhysicsWorld, QueryFilter, groups};
use serde::Deserialize;

use crate::ai::{Drone, HollowFile};
use crate::physics::Physics;
use crate::tow::Couplings;
use crate::vehicle::{PartHealth, Vehicles};
use crate::weapons::{
    Hitbox, Hitboxes, ProjectileModel, aim_angles, aim_dir, pick_hit, segment_obb, segment_obb_span,
};

/// `data/aim.ron`, embedded.
pub const AIM_FILE: (&str, &str) = ("data/aim.ron", include_str!("../../../data/aim.ron"));

/// Tunable aim framing, ray and lock parameters (`data/aim.ron`).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AimConfig {
    /// Format version (1).
    pub version: u32,
    /// Chase camera distance behind the vehicle, m.
    pub chase_distance_m: f32,
    /// Chase camera height above the vehicle root, m.
    pub chase_height_m: f32,
    /// Chase camera right shoulder offset, m.
    pub chase_side_m: f32,
    /// Chase camera look-at height above the vehicle root, m.
    pub look_up_m: f32,
    /// Chase camera look-at distance ahead of the vehicle, m.
    pub look_ahead_m: f32,
    /// Orbit view least look-at height above the vehicle root, m (FATE-158).
    pub orbit_look_up_m: f32,
    /// Orbit view look-at distance beyond the vehicle, m.
    pub orbit_look_ahead_m: f32,
    /// Height above the vehicle root the orbit view's line of sight clears, m.
    pub orbit_clear_m: f32,
    /// Half the vehicle length the orbit line of sight clears, m.
    pub orbit_clear_radius_m: f32,
    /// Least orbit eye distance from the vehicle, m.
    pub orbit_min_distance_m: f32,
    /// Lowest orbit pitch above the horizon, radians.
    pub orbit_min_pitch_rad: f32,
    /// Highest orbit pitch, radians.
    pub orbit_max_pitch_rad: f32,
    /// Least orbit eye height above the vehicle root, m.
    pub orbit_min_eye_m: f32,
    /// Fixed vehicle-local reference eye the sim uses to reconstruct the aim
    /// point from `(aim_yaw, aim_pitch, aim_range)`.
    pub reference_eye_local: [f32; 3],
    /// Default max range of the client's aim ray when nothing is hit, m.
    pub aim_max_m: f32,
    /// Seconds an enemy nameplate lingers after lock is lost or last hit.
    pub lock_linger_s: f32,
    /// Seconds a killed enemy's nameplate plays its empty-and-fade animation.
    pub kill_fade_s: f32,
    /// Seconds a floating damage number lives before fading out.
    pub hit_fade_s: f32,
}

impl AimConfig {
    /// Parses `data/aim.ron`.
    pub fn parse(src: &str) -> Result<Self, String> {
        let cfg: Self = ron::from_str(src).map_err(|e| format!("{}: {e}", AIM_FILE.0))?;
        if cfg.version != 1 {
            return Err(format!(
                "{}: unsupported version {}",
                AIM_FILE.0, cfg.version
            ));
        }
        if cfg.aim_max_m <= 0.0 || cfg.chase_distance_m <= 0.0 || cfg.orbit_min_distance_m <= 0.0 {
            return Err(format!("{}: distances must be positive", AIM_FILE.0));
        }
        if cfg.orbit_min_pitch_rad > cfg.orbit_max_pitch_rad {
            return Err(format!("{}: orbit pitch range is empty", AIM_FILE.0));
        }
        Ok(cfg)
    }

    /// The embedded config.
    pub fn builtin() -> &'static Self {
        static C: std::sync::OnceLock<AimConfig> = std::sync::OnceLock::new();
        C.get_or_init(|| Self::parse(AIM_FILE.1).expect("embedded data/aim.ron"))
    }

    /// World-space reference eye for a vehicle at `(vehicle_pos, vehicle_rot)`.
    pub fn reference_eye(&self, vehicle_pos: Vec3, vehicle_rot: Quat) -> Vec3 {
        vehicle_pos + vehicle_rot * Vec3::from(self.reference_eye_local)
    }

    /// Encodes a world `aim_point` relative to the vehicle's deterministic
    /// reference eye into `(aim_yaw, aim_pitch, aim_range)`.
    pub fn encode_aim_input(
        &self,
        vehicle_pos: Vec3,
        vehicle_rot: Quat,
        aim_point: Vec3,
    ) -> (i16, i16, u16) {
        let eye = self.reference_eye(vehicle_pos, vehicle_rot);
        let delta = aim_point - eye;
        let dist = delta.length();
        if dist < 1e-4 {
            return (0, 0, 0);
        }
        let (yaw, pitch) = aim_angles(delta / dist);
        (yaw, pitch, InputFrame::encode_aim_range(dist))
    }

    /// Reconstructs the world aim point from `f` and the vehicle pose, or
    /// `None` when `f.aim_range == 0` (direction-only legacy input).
    pub fn decode_aim_point(
        &self,
        vehicle_pos: Vec3,
        vehicle_rot: Quat,
        f: &InputFrame,
    ) -> Option<Vec3> {
        let range = f.aim_range_m()?;
        let eye = self.reference_eye(vehicle_pos, vehicle_rot);
        Some(eye + aim_dir(f.aim_yaw, f.aim_pitch) * range)
    }
}

/// What the aim ray hit first.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AimTarget {
    /// Nothing within max range.
    None,
    /// Terrain or static prop.
    World,
    /// Another vehicle's hit box.
    Vehicle(Entity),
    /// A visible enemy hitbox (Hollow drone).
    Enemy(Entity),
}

/// Result of casting the self-excluding aim ray.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AimRayHit {
    /// World point the reticle rests on.
    pub point: Vec3,
    /// Distance from ray origin, m.
    pub distance: f32,
    /// What was hit.
    pub target: AimTarget,
}

/// Collects `exclude` plus any vehicle coupled to an excluded vehicle via
/// [`Couplings`] (tractors and trailers).
fn expand_excluded(world: &World, exclude: &[Entity]) -> Vec<Entity> {
    let mut out = exclude.to_vec();
    if let Some(couplings) = world.get_resource::<Couplings>() {
        let mut changed = true;
        while changed {
            changed = false;
            for c in &couplings.0 {
                if out.contains(&c.tractor) && !out.contains(&c.trailer) {
                    out.push(c.trailer);
                    changed = true;
                }
                if out.contains(&c.trailer) && !out.contains(&c.tractor) {
                    out.push(c.tractor);
                    changed = true;
                }
            }
        }
    }
    out
}

/// Casts an aim ray from `origin` along unit `dir` up to `max_range_m` against
/// terrain/props, other vehicles' part hit boxes, and enemy hitboxes, while
/// excluding every vehicle in `exclude_vehicles` (its parts, mounted weapons,
/// cargo and any coupled trailer/tractor).
pub fn cast_aim_ray(
    world: &World,
    origin: Vec3,
    dir: Vec3,
    max_range_m: f32,
    exclude_vehicles: &[Entity],
) -> AimRayHit {
    let Some(dir) = dir.try_normalize() else {
        return AimRayHit {
            point: origin,
            distance: 0.0,
            target: AimTarget::None,
        };
    };
    let len = max_range_m.max(1.0);
    let end = origin + dir * len;
    let mut best_t = 1.0f32;
    let mut best_target = AimTarget::None;

    // 1. Static world (terrain and props).
    if let Some(p) = world.get_resource::<Physics>() {
        let filter = QueryFilter {
            groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
            exclude_body: None,
            exclude_sensors: true,
            exclude_fixed: false,
        };
        if let Some(hit) = p.world.raycast(origin, dir, len, filter) {
            let t = (hit.toi / len).clamp(0.0, 1.0);
            if t < best_t {
                best_t = t;
                best_target = AimTarget::World;
            }
        }
    }

    // 2. Other vehicles' part hit boxes (excluding player vehicle, its mounted
    //    weapons, cargo, and any towed/coupled vehicle).
    let excluded = expand_excluded(world, exclude_vehicles);
    if let (Some(p), Some(vehicles), Some(boxes)) = (
        world.get_resource::<Physics>(),
        world.get_resource::<Vehicles>(),
        world.get_resource::<Hitboxes>(),
    ) {
        let seg = end - origin;
        let len2 = len * len;
        let mut crossed = Vec::new();
        let mut crossing = Vec::new();
        for v in &vehicles.0 {
            if excluded.contains(&v.entity) || !p.world.body_exists(v.assembly.root) {
                continue;
            }
            let Some(bx) = boxes.0.get(&v.entity) else {
                continue;
            };
            let centre = p.world.body_state(v.assembly.root).pos;
            let proj = ((centre - origin).dot(seg) / len2).clamp(0.0, best_t);
            if (origin + seg * proj).distance_squared(centre) > bx.radius * bx.radius {
                continue;
            }
            crossed.clear();
            crossing.clear();
            for (pi, part) in v.assembly.parts.iter().enumerate() {
                let Some((obb, class)) = bx.parts.get(pi).copied().flatten() else {
                    continue;
                };
                if !part.attached || !p.world.body_exists(part.body) {
                    continue;
                }
                if v.parts
                    .get(pi)
                    .and_then(|e| world.get::<PartHealth>(*e))
                    .is_some_and(|h| h.current <= 0.0)
                {
                    continue;
                }
                let st = p.world.body_state(part.body);
                if let Some((t0, t1)) = segment_obb_span(origin, end, st.pos, st.rot, &obb) {
                    crossed.push((t0, t1, crossing.len()));
                    crossing.push((pi, class));
                }
            }
            if let Some((t, _)) = pick_hit(&crossed, |k| crossing[k].1)
                && t < best_t
            {
                best_t = t;
                best_target = AimTarget::Vehicle(v.entity);
            }
        }
    }

    // 3. Visible enemy hitboxes (Hollow drones). Checked against best_t so an
    //    enemy behind terrain or a building is never locked.
    let mut best_enemy: Option<(f32, Entity)> = None;
    for archetype in world.archetypes().iter() {
        for arch_entity in archetype.entities() {
            let e = arch_entity.id();
            let Some(h) = world.get::<Hitbox>(e) else {
                continue;
            };
            if let Some(d) = world.get::<Drone>(e)
                && d.hp <= 0.0
            {
                continue;
            }
            if let Some(t) = segment_obb(origin, end, h.pos, h.rot, &h.obb)
                && t < best_t
                && best_enemy.is_none_or(|(bt, be)| t < bt || (t == bt && e < be))
            {
                best_enemy = Some((t, e));
            }
        }
    }
    if let Some((t, e)) = best_enemy {
        best_t = t;
        best_target = AimTarget::Enemy(e);
    }

    let dist = best_t * len;
    AimRayHit {
        point: origin + dir * dist,
        distance: dist,
        target: best_target,
    }
}

/// Closest point on an oriented bounding box to the ray `(origin, dir)` (within
/// `0..=max_dist`). Deterministic, `libm`-only.
pub fn closest_point_on_obb(
    origin: Vec3,
    dir: Vec3,
    max_dist: f32,
    pos: Vec3,
    rot: Quat,
    obb: &Obb,
) -> Vec3 {
    let c_world = pos + rot * Vec3::from(obb.centre);
    let t = (c_world - origin).dot(dir).clamp(0.0, max_dist);
    let ray_pt = origin + dir * t;
    let local = rot.inverse() * (ray_pt - pos) - Vec3::from(obb.centre);
    let h = Vec3::from(obb.half);
    let clamped = local.clamp(-h, h);
    pos + rot * (Vec3::from(obb.centre) + clamped)
}

/// Sync core-chip aim-assist cone (FATE-143 addendum, spec 07a): when
/// `cone_rad > 0`, finds the visible enemy hitbox whose nearest point lies
/// within `cone_rad` of `(origin, dir)` and returns `(snapped_point, entity)`.
/// Returns `None` immediately when `cone_rad <= 0.0`.
pub fn apply_sync_aim_assist<'a>(
    p: &Physics,
    origin: Vec3,
    dir: Vec3,
    max_range_m: f32,
    cone_rad: f32,
    enemies: impl Iterator<Item = (Entity, &'a Hitbox)>,
) -> Option<(Vec3, Entity)> {
    if cone_rad <= 0.0 {
        return None;
    }
    let dir = dir.try_normalize()?;
    let cos_cone = libm::cosf(cone_rad);
    let static_filter = QueryFilter {
        groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
        exclude_body: None,
        exclude_sensors: true,
        exclude_fixed: false,
    };
    let mut candidates: Vec<(Entity, Hitbox)> = enemies.map(|(e, h)| (e, *h)).collect();
    candidates.sort_unstable_by_key(|(e, _)| *e);

    let mut best: Option<(f32, f32, Entity, Vec3)> = None;
    for (e, h) in candidates {
        let snap = closest_point_on_obb(origin, dir, max_range_m, h.pos, h.rot, &h.obb);
        let to_snap = snap - origin;
        let dist = to_snap.length();
        if dist < 1e-3 || dist > max_range_m {
            continue;
        }
        let cos_ang = (to_snap / dist).dot(dir).clamp(-1.0, 1.0);
        if cos_ang < cos_cone {
            continue;
        }
        // Visibility check: terrain must not block the line of sight to the
        // snapped point on the enemy.
        if let Some(hit) = p.world.raycast(
            origin,
            to_snap / dist,
            (dist - 0.05).max(0.0),
            static_filter,
        ) && hit.toi + 0.05 < dist
        {
            continue;
        }
        // Prefer smallest angular offset (largest cos_ang), then nearest, then Entity.
        let better = match best {
            None => true,
            Some((bcos, bdist, be, _)) => {
                cos_ang > bcos + 1e-6
                    || ((cos_ang - bcos).abs() <= 1e-6
                        && (dist < bdist - 1e-3 || ((dist - bdist).abs() <= 1e-3 && e < be)))
            }
        };
        if better {
            best = Some((cos_ang, dist, e, snap));
        }
    }
    best.map(|(_, _, e, pt)| (pt, e))
}

/// Converged firing solution from a muzzle to an aim point.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FiringSolution {
    /// Unit world launch direction for the barrel.
    pub dir: Vec3,
    /// Horizontal shortfall in metres when the target is beyond max ballistic
    /// range (`0.0` when reachable).
    pub shortfall_m: f32,
}

#[derive(Copy, Clone)]
struct Ballistic2d {
    speed: f32,
    g: f32,
    drag: f32,
    thrust: f32,
    burn_s: f32,
}

/// Simulates a 2D ballistic trajectory `(x, y)` launched at pitch `theta`
/// (rad) with fixed step `dt`, returning the height `y` when it crosses
/// horizontal distance `target_x`, or `None` if it falls below `min_y` or
/// runs out of steps before reaching `target_x`. Also returns the maximum
/// horizontal reach achieved at height `>= target_y`.
fn simulate_ballistic_2d(
    theta: f32,
    target_x: f32,
    target_y: f32,
    b: Ballistic2d,
    dt: f32,
) -> (Option<f32>, f32) {
    let mut px = 0.0f32;
    let mut py = 0.0f32;
    let mut vx = b.speed * libm::cosf(theta);
    let mut vy = b.speed * libm::sinf(theta);
    let mut age = 0.0f32;
    let mut max_x = 0.0f32;
    let max_steps = 1200; // 20 s at 60 Hz
    for _ in 0..max_steps {
        let (ax, ay) = ballistic_accel(vx, vy, b.g, b.drag, b.thrust, b.burn_s, age);
        let nvx = vx + ax * dt;
        let nvy = vy + ay * dt;
        let nx = px + (vx + nvx) * 0.5 * dt;
        let ny = py + (vy + nvy) * 0.5 * dt;
        if ny >= target_y {
            max_x = max_x.max(nx);
        } else if py >= target_y && py > ny {
            let f = (py - target_y) / (py - ny);
            max_x = max_x.max(px + (nx - px) * f);
        }
        if nx >= target_x && nx > px {
            let f = (target_x - px) / (nx - px);
            return (Some(py + (ny - py) * f), max_x.max(target_x));
        }
        px = nx;
        py = ny;
        vx = nvx;
        vy = nvy;
        age += dt;
        if vy < 0.0 && py < target_y - 20.0 {
            break;
        }
    }
    (None, max_x)
}

/// 2D acceleration for ballistic integration (gravity + optional linear drag +
/// optional rocket thrust along velocity while `age < burn_s`).
#[inline]
pub fn ballistic_accel(
    vx: f32,
    vy: f32,
    g: f32,
    drag: f32,
    thrust: f32,
    burn_s: f32,
    age: f32,
) -> (f32, f32) {
    let mut ax = -drag * vx;
    let mut ay = -g - drag * vy;
    if thrust > 0.0 && age < burn_s {
        let spd = libm::sqrtf(vx * vx + vy * vy);
        if spd > 1e-4 {
            ax += thrust * (vx / spd);
            ay += thrust * (vy / spd);
        }
    }
    (ax, ay)
}

/// Computes the deterministic launch direction from `muzzle` to `target` for
/// `model`, using `libm` only. Takes the low arc for ballistic models; when
/// out of range, uses the 45° maximum-range angle and reports `shortfall_m`.
pub fn solve_firing_solution(
    muzzle: Vec3,
    target: Vec3,
    model: ProjectileModel,
    dt: f32,
) -> FiringSolution {
    let delta = target - muzzle;
    let dist = delta.length();
    if dist < 1e-4 {
        return FiringSolution {
            dir: Vec3::NEG_Z,
            shortfall_m: 0.0,
        };
    }
    let straight = delta / dist;
    let ProjectileModel::Ballistic {
        speed,
        gravity_scale,
        drag,
        thrust,
        burn_s,
    } = model
    else {
        return FiringSolution {
            dir: straight,
            shortfall_m: 0.0,
        };
    };

    let g = 9.81 * gravity_scale;
    let horiz = Vec3::new(delta.x, 0.0, delta.z);
    let x = horiz.length();
    let y = delta.y;
    if x < 1e-4 || (g.abs() < 1e-5 && thrust <= 0.0 && drag <= 0.0) {
        return FiringSolution {
            dir: straight,
            shortfall_m: 0.0,
        };
    }
    let h_dir = horiz / x;

    // Closed-form analytic low-arc solution when there is no drag or thrust.
    if drag <= 0.0 && (thrust <= 0.0 || burn_s <= 0.0) && g > 0.0 {
        let v2 = speed * speed;
        let v4 = v2 * v2;
        let disc = v4 - g * (g * x * x + 2.0 * y * v2);
        if disc >= 0.0 {
            let tan_theta = (v2 - libm::sqrtf(disc)) / (g * x);
            let theta = libm::atanf(tan_theta);
            let dir = (h_dir * libm::cosf(theta) + Vec3::Y * libm::sinf(theta)).normalize();
            return FiringSolution {
                dir,
                shortfall_m: 0.0,
            };
        }
        // Out of range: use 45° max-range angle and report shortfall.
        let theta = std::f32::consts::FRAC_PI_4;
        let dir = (h_dir * libm::cosf(theta) + Vec3::Y * libm::sinf(theta)).normalize();
        let inner = 1.0 - (2.0 * g * y) / v2;
        let x_max = if inner >= 0.0 {
            (v2 / (2.0 * g)) * (1.0 + libm::sqrtf(inner))
        } else {
            0.0
        };
        return FiringSolution {
            dir,
            shortfall_m: (x - x_max).max(0.0),
        };
    }

    // Numeric fixed-iteration bisection for drag / rocket thrust, using the
    // same fixed step `dt` as `fly_projectiles`.
    let b = Ballistic2d {
        speed,
        g,
        drag,
        thrust,
        burn_s,
    };
    let hi_angle = std::f32::consts::FRAC_PI_4;
    let (hi_y, hi_max_x) = simulate_ballistic_2d(hi_angle, x, y, b, dt);
    if hi_y.is_none_or(|hy| hy < y) {
        let dir = (h_dir * libm::cosf(hi_angle) + Vec3::Y * libm::sinf(hi_angle)).normalize();
        return FiringSolution {
            dir,
            shortfall_m: (x - hi_max_x).max(0.0),
        };
    }

    let mut lo = libm::atan2f(y, x).clamp(-1.4, hi_angle);
    let mut hi = hi_angle;
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        let (my, _) = simulate_ballistic_2d(mid, x, y, b, dt);
        if my.is_some_and(|hy| hy >= y) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let theta = 0.5 * (lo + hi);
    let dir = (h_dir * libm::cosf(theta) + Vec3::Y * libm::sinf(theta)).normalize();
    FiringSolution {
        dir,
        shortfall_m: 0.0,
    }
}

/// Read-only view of an enemy for HUD nameplates (FATE-143).
#[derive(Clone, Debug, PartialEq)]
pub struct EnemyView {
    /// Enemy entity.
    pub entity: Entity,
    /// Display name.
    pub name: String,
    /// Current HP.
    pub hp: f32,
    /// Max HP.
    pub max_hp: f32,
    /// Whether this enemy is an elite (shows tier badge).
    pub elite: bool,
    /// Whether this enemy is a boss (kept on the top-centre boss bar).
    pub boss: bool,
    /// Threat tier / level badge number.
    pub tier: u8,
    /// World position of the enemy's centre.
    pub pos: Vec3,
    /// World height above `pos` for the nameplate anchor, m.
    pub top_y: f32,
}

/// Read-only snapshot of every living (or recently present) Hollow drone for
/// the HUD. The HUD never writes sim state.
pub fn enemy_views(world: &World) -> Vec<EnemyView> {
    let Some(hw) = world.get_resource::<HollowFile>() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for archetype in world.archetypes().iter() {
        for arch_entity in archetype.entities() {
            let e = arch_entity.id();
            let Some(d) = world.get::<Drone>(e) else {
                continue;
            };
            let Some(kind) = hw.kinds.get(d.kind) else {
                continue;
            };
            let top_y = world
                .get::<Hitbox>(e)
                .map_or(1.4, |h| h.obb.centre.1 + h.obb.half.1 + 0.45);
            let elite = kind.hp >= 150.0;
            let boss = kind.hp >= 500.0;
            let tier = if boss {
                3
            } else if elite {
                2
            } else {
                1
            };
            out.push(EnemyView {
                entity: e,
                name: kind.name.clone(),
                hp: d.hp.max(0.0),
                max_hp: kind.hp.max(1.0),
                elite,
                boss,
                tier,
                pos: d.pos,
                top_y,
            });
        }
    }
    out.sort_unstable_by_key(|v| v.entity);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aim_config_parses_builtin() {
        let cfg = AimConfig::builtin();
        assert_eq!(cfg.version, 1);
        assert!(cfg.look_up_m > 1.8);
        assert!(cfg.aim_max_m >= 200.0);
    }

    #[test]
    fn aim_point_encode_decode_round_trips() {
        let cfg = AimConfig::builtin();
        let vpos = Vec3::new(10.0, 1.0, -20.0);
        let vrot = Quat::from_rotation_y(0.4);
        let pt = Vec3::new(15.0, 4.5, -120.0);
        let (yaw, pitch, range) = cfg.encode_aim_input(vpos, vrot, pt);
        assert!(range > 0);
        let f = InputFrame {
            aim_yaw: yaw,
            aim_pitch: pitch,
            aim_range: range,
            ..Default::default()
        };
        let got = cfg.decode_aim_point(vpos, vrot, &f).unwrap();
        assert!(
            got.distance(pt) < 0.06,
            "round-trip error {:.4} m",
            got.distance(pt)
        );
    }

    #[test]
    fn ballistic_solver_lands_within_25cm_at_50_and_150m() {
        let dt = 1.0 / 60.0;
        let cannon = ProjectileModel::Ballistic {
            speed: 120.0,
            gravity_scale: 1.0,
            drag: 0.0,
            thrust: 0.0,
            burn_s: 0.0,
        };
        let rocket = ProjectileModel::Ballistic {
            speed: 45.0,
            gravity_scale: 0.6,
            drag: 0.02,
            thrust: 35.0,
            burn_s: 1.5,
        };
        for model in [cannon, rocket] {
            for dist in [50.0f32, 150.0] {
                let muzzle = Vec3::new(-1.0, 1.5, 0.0);
                let target = Vec3::new(0.0, 2.0, -dist);
                let sol = solve_firing_solution(muzzle, target, model, dt);
                assert_eq!(sol.shortfall_m, 0.0, "dist {dist} should be in range");
                // Integrate with the same fixed step and check closest approach.
                let ProjectileModel::Ballistic {
                    speed,
                    gravity_scale,
                    drag,
                    thrust,
                    burn_s,
                } = model
                else {
                    unreachable!()
                };
                let g = 9.81 * gravity_scale;
                let mut pos = muzzle;
                let mut vel = sol.dir * speed;
                let mut age = 0.0f32;
                let mut best = f32::MAX;
                for _ in 0..600 {
                    let mut acc = Vec3::new(0.0, -g, 0.0) - vel * drag;
                    if thrust > 0.0 && age < burn_s {
                        let spd = vel.length();
                        if spd > 1e-4 {
                            acc += (vel / spd) * thrust;
                        }
                    }
                    let nvel = vel + acc * dt;
                    let npos = pos + (vel + nvel) * 0.5 * dt;
                    let seg = npos - pos;
                    let t =
                        ((target - pos).dot(seg) / seg.length_squared().max(1e-8)).clamp(0.0, 1.0);
                    best = best.min((pos + seg * t).distance(target));
                    pos = npos;
                    vel = nvel;
                    age += dt;
                    if pos.z < target.z - 5.0 {
                        break;
                    }
                }
                assert!(
                    best < 0.25,
                    "model {model:?} at {dist} m missed by {best:.3} m"
                );
            }
        }
    }

    #[test]
    fn ballistic_out_of_range_uses_45_deg_and_reports_shortfall() {
        let model = ProjectileModel::Ballistic {
            speed: 30.0,
            gravity_scale: 1.0,
            drag: 0.0,
            thrust: 0.0,
            burn_s: 0.0,
        };
        let sol = solve_firing_solution(Vec3::ZERO, Vec3::new(0.0, 0.0, -300.0), model, 1.0 / 60.0);
        assert!(sol.shortfall_m > 150.0, "shortfall {}", sol.shortfall_m);
        let pitch_deg = libm::asinf(sol.dir.y).to_degrees();
        assert!((pitch_deg - 45.0).abs() < 0.5, "pitch {pitch_deg}");
    }

    #[test]
    fn ballistic_solver_is_deterministic() {
        let model = ProjectileModel::Ballistic {
            speed: 55.0,
            gravity_scale: 0.8,
            drag: 0.015,
            thrust: 25.0,
            burn_s: 1.2,
        };
        let a = solve_firing_solution(
            Vec3::new(-1.0, 1.5, 0.0),
            Vec3::new(2.0, 3.0, -140.0),
            model,
            1.0 / 60.0,
        );
        let b = solve_firing_solution(
            Vec3::new(-1.0, 1.5, 0.0),
            Vec3::new(2.0, 3.0, -140.0),
            model,
            1.0 / 60.0,
        );
        assert_eq!(a, b);
    }
}
