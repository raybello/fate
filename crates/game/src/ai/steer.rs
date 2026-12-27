//! Drone steering (FATE-50): seek, lead and an acceleration limit for every
//! drone, and velocity obstacles for Wasps. All of it is arithmetic and
//! square roots (IEEE correctly rounded), so it is the same on every
//! platform; the headings come from a table of exact constants.

use std::f32::consts::FRAC_1_SQRT_2;

use fate_core::Vec3;

use super::AvoidDef;

/// The velocity toward `goal` at `speed`, slowing inside 2 m so a drone
/// stops on its goal instead of circling it.
pub fn seek(pos: Vec3, goal: Vec3, speed: f32) -> Vec3 {
    let mut d = goal - pos;
    d.y = 0.0;
    let len = d.length();
    if len < 1e-3 {
        return Vec3::ZERO;
    }
    d / len * speed.min(speed * len / 2.0)
}

/// Where to aim to meet a target at `t_pos` moving at `t_vel`, for a drone
/// at `pos` running at `speed`: the meeting point of the intercept, the
/// smallest `t > 0` with `|t_pos + t_vel t - pos| = speed t`, at most 3 s
/// ahead. When it cannot catch the target (no meeting), it aims at where
/// the target is.
pub fn lead(pos: Vec3, speed: f32, t_pos: Vec3, t_vel: Vec3) -> Vec3 {
    let r = t_pos - pos;
    let a = t_vel.length_squared() - speed * speed;
    let b = 2.0 * r.dot(t_vel);
    let c = r.length_squared();
    let t = if a.abs() < 1e-4 {
        (b < 0.0).then(|| -c / b)
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            None
        } else {
            let q = disc.sqrt();
            let (t1, t2) = ((-b - q) / (2.0 * a), (-b + q) / (2.0 * a));
            let (lo, hi) = (t1.min(t2), t1.max(t2));
            if lo > 0.0 {
                Some(lo)
            } else if hi > 0.0 {
                Some(hi)
            } else {
                None
            }
        }
    };
    match t {
        Some(t) => t_pos + t_vel * t.min(3.0),
        None => t_pos,
    }
}

/// Is `p` within 45° of the nose of a vehicle at `t_pos` moving at `t_vel`?
/// A parked vehicle has no nose.
pub fn ahead_of(t_pos: Vec3, t_vel: Vec3, p: Vec3) -> bool {
    let v = Vec3::new(t_vel.x, 0.0, t_vel.z);
    let d = Vec3::new(p.x - t_pos.x, 0.0, p.z - t_pos.z);
    let (lv, ld) = (v.length(), d.length());
    lv > 1.0 && ld > 1e-3 && v.dot(d) >= FRAC_1_SQRT_2 * lv * ld
}

/// `vel` moved toward `want` by at most `dv` (horizontal only; the height
/// follows the ground).
pub fn accelerate(vel: Vec3, want: Vec3, dv: f32) -> Vec3 {
    let v = Vec3::new(vel.x, 0.0, vel.z);
    let w = Vec3::new(want.x, 0.0, want.z);
    let d = w - v;
    let len = d.length();
    if len <= dv { w } else { v + d * (dv / len) }
}

/// Unit headings every 22.5° in the ground plane (cos, sin to 9 places).
const HEADINGS: [(f32, f32); 16] = [
    (1.0, 0.0),
    (0.923_879_5, 0.382_683_4),
    (FRAC_1_SQRT_2, FRAC_1_SQRT_2),
    (0.382_683_4, 0.923_879_5),
    (0.0, 1.0),
    (-0.382_683_4, 0.923_879_5),
    (-FRAC_1_SQRT_2, FRAC_1_SQRT_2),
    (-0.923_879_5, 0.382_683_4),
    (-1.0, 0.0),
    (-0.923_879_5, -0.382_683_4),
    (-FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
    (-0.382_683_4, -0.923_879_5),
    (0.0, -1.0),
    (0.382_683_4, -0.923_879_5),
    (FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
    (0.923_879_5, -0.382_683_4),
];

/// Time until two discs (relative position `p` of the other, relative
/// velocity `v` of this one, combined radius `r`) touch, if they do within
/// `horizon` s. Overlapping discs count as hitting now unless `v` moves
/// them apart, so overlapping drones spread out.
fn time_to_hit(p: Vec3, v: Vec3, r: f32, horizon: f32) -> Option<f32> {
    let c = p.x * p.x + p.z * p.z - r * r;
    // Closing when this one moves toward the other.
    let b = -(p.x * v.x + p.z * v.z);
    if c <= 0.0 {
        return (b <= 0.0).then_some(0.0);
    }
    let a = v.x * v.x + v.z * v.z;
    if a < 1e-6 || b >= 0.0 {
        return None;
    }
    let disc = b * b - a * c;
    if disc < 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    (t <= horizon).then_some(t)
}

/// A push away from crowding drones (Skitters): for each other drone
/// closer than the two radii plus `separation_m`, a velocity away from it
/// that grows from 0 at that gap to `push_mps` when they touch. Horizontal
/// only; `me` skips itself.
pub fn separate(
    me: u32,
    pos: Vec3,
    radius: f32,
    others: &[(u32, Vec3, Vec3, f32)],
    d: &AvoidDef,
) -> Vec3 {
    let mut out = Vec3::ZERO;
    for o in others.iter().filter(|o| o.0 != me) {
        let gap = radius + o.3 + d.separation_m;
        let away = Vec3::new(pos.x - o.1.x, 0.0, pos.z - o.1.z);
        let dist = away.length();
        if dist >= gap {
            continue;
        }
        // Exactly on top: split them by id, the same way every run.
        let dir = if dist > 1e-4 {
            away / dist
        } else if me < o.0 {
            Vec3::X
        } else {
            Vec3::NEG_X
        };
        let k = ((gap - dist) / (gap - radius - o.3).max(1e-3)).min(1.0);
        out += dir * (d.push_mps * k);
    }
    out
}

/// A velocity near `pref` that does not hit another drone within the
/// horizon (velocity obstacles, sampled): the preferred velocity, then each
/// heading at full and half speed, scored by the distance from `pref` plus
/// a penalty that grows as a collision gets closer. `others` holds every
/// drone as `(id, pos, vel, radius)`; `me` skips itself.
pub fn avoid(
    me: u32,
    pos: Vec3,
    pref: Vec3,
    radius: f32,
    max_speed: f32,
    others: &[(u32, Vec3, Vec3, f32)],
    d: &AvoidDef,
) -> Vec3 {
    let near: Vec<&(u32, Vec3, Vec3, f32)> = others
        .iter()
        .filter(|o| o.0 != me)
        .filter(|o| (o.1 - pos).length() < 2.0 * max_speed * d.horizon_s + o.3 + radius)
        .collect();
    if near.is_empty() {
        return pref;
    }
    let cost = |v: Vec3| -> f32 {
        let mut worst: Option<f32> = None;
        for o in &near {
            let rel_p = o.1 - pos;
            let rel_v = v - o.2;
            if let Some(t) = time_to_hit(rel_p, rel_v, radius + o.3 + d.separation_m, d.horizon_s) {
                worst = Some(worst.map_or(t, |w: f32| w.min(t)));
            }
        }
        let miss = (v - pref).length();
        match worst {
            None => miss,
            Some(t) => miss + 4.0 * max_speed * (d.horizon_s - t) / d.horizon_s + 1.0,
        }
    };
    let mut best = (cost(pref), pref);
    let step = (16 / d.samples.max(1)) as usize;
    for (c, s) in HEADINGS.iter().step_by(step.max(1)) {
        for k in [1.0, 0.5] {
            let v = Vec3::new(*c, 0.0, *s) * (max_speed * k);
            let j = cost(v);
            if j < best.0 {
                best = (j, v);
            }
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headings_are_unit_vectors() {
        for (c, s) in HEADINGS {
            assert!((c * c + s * s - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn two_wasps_head_on_turn_aside() {
        let d = crate::ai::hollow().avoid;
        let others = [
            (0, Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), 0.5),
            (
                1,
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(-10.0, 0.0, 0.0),
                0.5,
            ),
        ];
        let v = avoid(
            0,
            Vec3::ZERO,
            Vec3::new(10.0, 0.0, 0.0),
            0.5,
            22.0,
            &others,
            &d,
        );
        assert_ne!(v, Vec3::new(10.0, 0.0, 0.0));
        let rel = time_to_hit(
            others[1].1,
            v - others[1].2,
            1.0 + d.separation_m,
            d.horizon_s,
        );
        assert!(rel.is_none_or(|t| t > 0.5), "{v:?} {rel:?}");
    }

    #[test]
    fn lead_meets_a_crossing_and_an_oncoming_target() {
        // Crossing: a 3-4-5 triangle, met after 2.5 s.
        let p = lead(
            Vec3::ZERO,
            20.0,
            Vec3::new(0.0, 0.0, -40.0),
            Vec3::new(12.0, 0.0, 0.0),
        );
        assert!((p - Vec3::new(30.0, 0.0, -40.0)).length() < 1e-3, "{p:?}");
        // Oncoming at 16 m/s from 60 m: they meet after 2 s, 28 m out.
        let p = lead(
            Vec3::ZERO,
            14.0,
            Vec3::new(0.0, 0.0, 60.0),
            Vec3::new(0.0, 0.0, -16.0),
        );
        assert!((p.z - 28.0).abs() < 1e-3, "{p:?}");
        // Too fast to catch from behind: aim at it.
        let t = Vec3::new(0.0, 0.0, -10.0);
        assert_eq!(lead(Vec3::ZERO, 14.0, t, Vec3::new(0.0, 0.0, -25.0)), t);
        assert_eq!(
            accelerate(Vec3::ZERO, Vec3::new(3.0, 0.0, 4.0), 1.0).length(),
            1.0
        );
    }
}
