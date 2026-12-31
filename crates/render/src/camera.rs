//! Cameras: the plain [`Camera`] the renderer takes each frame, and two
//! controllers that produce one, [`OrbitCamera`] and [`ChaseCamera`].

use fate_core::orbit_rig::{OrbitRig, RigHost};
use fate_core::{Mat4, Quat, Vec3};

/// A perspective camera in world space (right-handed, Y-up).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Camera {
    /// Eye position in metres.
    pub eye: Vec3,
    /// Point looked at.
    pub target: Vec3,
    /// Up direction, normally +Y.
    pub up: Vec3,
    /// Vertical field of view in radians.
    pub fov_y: f32,
    /// Near plane in metres.
    pub near: f32,
    /// Far plane in metres.
    pub far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self::look_at(Vec3::new(6.0, 4.0, 8.0), Vec3::ZERO)
    }
}

impl Camera {
    /// A 60° camera at `eye` looking at `target`, near 0.1 m, far 2 km.
    pub fn look_at(eye: Vec3, target: Vec3) -> Self {
        Self {
            eye,
            target,
            up: Vec3::Y,
            fov_y: 60f32.to_radians(),
            near: 0.1,
            far: 2000.0,
        }
    }

    /// World-to-clip matrix for an aspect ratio (width / height). Depth maps
    /// to 0..1, as wgpu expects.
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let proj = glam::camera::rh::proj::directx::perspective(
            self.fov_y,
            aspect.max(1e-3),
            self.near,
            self.far,
        );
        proj * glam::camera::rh::view::look_at_mat4(self.eye, self.target, self.up)
    }
}

/// A camera circling a target: yaw about +Y, pitch above the horizon.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct OrbitCamera {
    /// Point orbited.
    pub target: Vec3,
    /// Angle about +Y in radians; 0 looks along −Z.
    pub yaw: f32,
    /// Angle above the horizon in radians, kept inside ±90° (the orbit
    /// rig looks straight up at −90°).
    pub pitch: f32,
    /// Distance from the target in metres.
    pub distance: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            yaw: 0.6,
            pitch: 0.35,
            distance: 12.0,
        }
    }
}

impl OrbitCamera {
    /// Turns by `dyaw` and `dpitch` radians.
    pub fn rotate(&mut self, dyaw: f32, dpitch: f32) {
        let limit = std::f32::consts::FRAC_PI_2;
        self.yaw += dyaw;
        self.pitch = (self.pitch + dpitch).clamp(-limit, limit);
    }

    /// Moves closer (`factor` < 1) or further away, between 1 m and 500 m.
    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(1.0, 500.0);
    }

    /// The camera for this frame.
    pub fn camera(&self) -> Camera {
        let mut c = Camera::look_at(self.target + self.back() * self.distance, self.target);
        if self.pitch.abs() > 85f32.to_radians() {
            // Near the pole +Y no longer works as up: use the heading.
            c.up = Quat::from_rotation_y(self.yaw) * Vec3::NEG_Z * self.pitch.signum();
        }
        c
    }

    /// Unit vector from the target towards the eye.
    fn back(&self) -> Vec3 {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch) * Vec3::Z
    }
}

/// How far ahead of the eye the rig's [`Camera::target`] sits, m: only its
/// direction matters (the screen-centre reticle's line of fire).
const RIG_LOOK_M: f32 = 100.0;

/// One box of the own vehicle, in world space, for [`RigBody`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct RigBox {
    /// Centre, m.
    pub centre: Vec3,
    /// Orientation.
    pub rot: Quat,
    /// Half extents along its own axes, m.
    pub half: Vec3,
}

/// The vehicle the orbit rig frames: its root and the boxes that bound it
/// (its parts, a coupled trailer, a machine's bodies), world space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RigBody {
    /// The vehicle root the view circles, m.
    pub root: Vec3,
    /// Bounding boxes.
    pub boxes: Vec<RigBox>,
}

impl RigBody {
    /// How far the vehicle reaches along unit `d` from its root, m (the
    /// largest `(p − root)·d` over its boxes; 0 with none).
    pub fn reach(&self, d: Vec3) -> f32 {
        self.boxes
            .iter()
            .map(|b| {
                let a = b.rot * Vec3::X;
                let c = b.rot * Vec3::Y;
                let e = b.rot * Vec3::Z;
                (b.centre - self.root).dot(d)
                    + a.dot(d).abs() * b.half.x
                    + c.dot(d).abs() * b.half.y
                    + e.dot(d).abs() * b.half.z
            })
            .fold(f32::NEG_INFINITY, f32::max)
            .max(0.0)
    }

    /// Every box's eight corners, world space.
    pub fn corners(&self) -> Vec<Vec3> {
        let mut out = Vec::with_capacity(self.boxes.len() * 8);
        for b in &self.boxes {
            for i in 0..8 {
                let s = Vec3::new(
                    if i & 1 == 0 { -1.0 } else { 1.0 },
                    if i & 2 == 0 { -1.0 } else { 1.0 },
                    if i & 4 == 0 { -1.0 } else { 1.0 },
                );
                out.push(b.centre + b.rot * (b.half * s));
            }
        }
        out
    }

    /// The world height of the vehicle's lowest point (its root's with no
    /// boxes), m.
    pub fn floor(&self) -> f32 {
        let down = self
            .boxes
            .iter()
            .map(|b| {
                (self.root.y - b.centre.y)
                    + (b.rot * Vec3::X).y.abs() * b.half.x
                    + (b.rot * Vec3::Y).y.abs() * b.half.y
                    + (b.rot * Vec3::Z).y.abs() * b.half.z
            })
            .fold(0.0, f32::max);
        self.root.y - down
    }

    /// Where the segment from `from` along unit `dir` first meets a box
    /// grown by `pad`, as a distance along it within `len` (0 when `from`
    /// is inside one).
    pub fn first_hit(&self, from: Vec3, dir: Vec3, len: f32, pad: f32) -> Option<f32> {
        let mut best: Option<f32> = None;
        for b in &self.boxes {
            let inv = b.rot.inverse();
            let o = inv * (from - b.centre);
            let d = inv * dir;
            let h = b.half + Vec3::splat(pad);
            let (mut t0, mut t1) = (0.0f32, len);
            let mut miss = false;
            for k in 0..3 {
                if d[k].abs() < 1e-8 {
                    if o[k].abs() > h[k] {
                        miss = true;
                        break;
                    }
                    continue;
                }
                let a = (-h[k] - o[k]) / d[k];
                let c = (h[k] - o[k]) / d[k];
                t0 = t0.max(a.min(c));
                t1 = t1.min(a.max(c));
                if t0 > t1 {
                    miss = true;
                    break;
                }
            }
            if !miss {
                best = Some(best.map_or(t0, |x: f32| x.min(t0)));
            }
        }
        best
    }
}

/// The rig's pose for one frame ([`rig_pose`]): the camera is
/// `boom` back from `pivot` against `dir`, looking along `dir`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct RigPose {
    /// The boom's pivot, m.
    pub pivot: Vec3,
    /// The line of fire through the screen centre, unit.
    pub dir: Vec3,
    /// The camera's up, unit, perpendicular to `dir` (it stays defined
    /// looking straight up).
    pub up: Vec3,
    /// The boom from the curves and the zoom, m.
    pub boom_free: f32,
    /// The boom after the vehicle and ground clamps, m.
    pub boom: f32,
    /// The look pitch, radians above the horizon.
    pub pitch: f32,
    /// The low pose looking up (its eye) and how far the camera has moved
    /// to it, 0..1.
    pub low: Option<(Vec3, f32)>,
    /// Where the blend between the boom and the low pose would put the
    /// line of fire through the vehicle, the least lift along `up` that
    /// clears it (zero elsewhere).
    pub lift: Vec3,
}

impl RigPose {
    /// The eye with the boom at `boom` m (blended toward the low pose).
    pub fn eye(&self, boom: f32) -> Vec3 {
        let on_boom = self.pivot - self.dir * boom.max(0.0);
        match self.low {
            Some((e, w)) => on_boom.lerp(e, w) + self.lift,
            None => on_boom,
        }
    }

    /// The camera with the boom at `boom` m.
    pub fn camera(&self, boom: f32) -> Camera {
        let eye = self.eye(boom);
        Camera {
            up: self.up,
            ..Camera::look_at(eye, eye + self.dir * RIG_LOOK_M)
        }
    }
}

/// A smooth maximum of `a` and `b`, at least the larger, equal to it
/// once they are `k` apart (C1).
fn soft_max(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.max(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.max(b) + h * h * k * 0.25
}

/// The orbit rig's pose (FATE-158) for `orbit` (its yaw, pitch and zoom; its target is
/// ignored) around `body`, with `host`'s changes. `ground(p)` is the
/// ground height under `p`, if any. The line of fire never meets the
/// body: the pivot sits above the body's top and, looking down, far
/// enough along the heading that the ray from it clears the body by
/// `body_clear_m`; the boom is cut where it would meet the body or
/// come within `ground_clear_m` of the ground.
pub fn rig_pose(
    rig: &OrbitRig,
    orbit: &OrbitCamera,
    body: &RigBody,
    host: Option<&RigHost>,
    ground: impl Fn(Vec3) -> Option<f32>,
) -> RigPose {
    let pitch = rig.look_pitch(orbit.pitch);
    let (boom, up, ahead) = rig.sample(pitch.to_degrees());
    let host = host.copied().unwrap_or_default();
    let zoom = (orbit.distance / rig.zoom_ref_m.max(1e-3)).clamp(rig.zoom_min, rig.zoom_max);
    let boom = (boom * host.boom_scale * zoom).max(0.0);
    let up = up + host.pivot_up_m;
    let fwd = Vec3::new(-orbit.yaw.sin(), 0.0, -orbit.yaw.cos());
    let right = fwd.cross(Vec3::Y);
    let dir = fwd * pitch.cos() + Vec3::Y * pitch.sin();
    let cam_up = right.cross(dir).normalize_or(Vec3::Y);
    // Looking down at `pitch` < 0, the ray from a pivot `up` above the
    // top and `a` along the heading descends by tan(−pitch) per metre:
    // it clears the body (reach `e` that way) when
    // a ≥ e − (up − clear) / tan(−pitch).
    let reach = body.reach(fwd);
    let top = body.reach(Vec3::Y);
    let mut slide = ahead * reach;
    let tan = (-pitch).tan();
    if pitch < 0.0 && tan > 1e-4 {
        let need = reach - (up - rig.body_clear_m).max(0.0) / tan;
        slide = soft_max(slide, need, rig.slide_soft_m);
    }
    let pivot = body.root + fwd * slide + Vec3::Y * (top + up) + right * rig.shoulder_m;
    // The boom swings behind the pivot; cut it where it meets the body.
    let mut b = boom;
    if let Some(t) = body.first_hit(pivot, -dir, boom, rig.body_clear_m) {
        b = b.min(t);
    }
    // And keep the eye above the ground (twice: the ground under the
    // pulled-in eye may differ).
    for _ in 0..2 {
        let eye = pivot - dir * b;
        if let Some(g) = ground(eye) {
            let least = g + rig.ground_clear_m;
            if eye.y < least && dir.y > 1e-4 {
                b = ((pivot.y - least) / dir.y).clamp(0.0, b);
            }
        }
    }
    let low = low_pose(rig, body, pitch, fwd, right, &ground);
    // Both ends of the blend clear the vehicle, a point between may not:
    // lift it (the reticle stays the line of fire) until it does.
    let mut lift = Vec3::ZERO;
    if let Some((e, w)) = low {
        let eye = (pivot - dir * b).lerp(e, w);
        let hits = |t: f32| body.first_hit(eye + cam_up * t, dir, 400.0, 0.0).is_some();
        if hits(0.0) {
            let (mut lo, mut hi) = (0.0f32, 30.0f32);
            for _ in 0..30 {
                let mid = 0.5 * (lo + hi);
                if hits(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            // A hair over the least, so it eases in from nothing.
            lift = cam_up * (hi + 0.02);
        }
    }
    RigPose {
        pivot,
        dir,
        up: cam_up,
        boom_free: boom,
        boom: b,
        pitch,
        low,
        lift,
    }
}

/// The low pose looking up at `pitch` (FATE-158): the eye behind the
/// vehicle along the view's heading `fwd`, `eye_drop_m` under its top
/// (and above the ground), as close as it can be with the vehicle's
/// outline under the line of fire (its cut by the line's vertical plane)
/// at least `frame_deg` below it; where the vehicle
/// is lower than that even from 0.8 m behind it, the eye comes down
/// instead, to the ground clearance at the lowest. The vehicle's
/// highest point as seen from the eye then sits that far below the screen
/// centre, and the line of fire passes above all of it. `None` where the
/// curves give it no weight or the frame angle leaves no room.
fn low_pose(
    rig: &OrbitRig,
    body: &RigBody,
    pitch: f32,
    fwd: Vec3,
    right: Vec3,
    ground: &impl Fn(Vec3) -> Option<f32>,
) -> Option<(Vec3, f32)> {
    let (w, frame_deg, drop) = rig.sample_low(pitch.to_degrees());
    let frame = frame_deg.to_radians();
    if w <= 1e-3 || body.boxes.is_empty() || pitch - frame < 5f32.to_radians() {
        return None;
    }
    let corners = body.corners();
    let top = body.root.y + body.reach(Vec3::Y);
    let back = body.root - fwd * body.reach(-fwd) + right * rig.shoulder_m;
    let mut eye_y = top - drop;
    // The vehicle cut by the vertical plane of the line of fire (the
    // points the camera frames: they sit at the screen's centre column),
    // from each box edge that crosses it.
    let mut section = Vec::new();
    for c in corners.chunks(8) {
        for i in 0..8usize {
            for bit in [1usize, 2, 4] {
                let j = i | bit;
                if j == i {
                    continue;
                }
                let (da, db) = ((c[i] - back).dot(right), (c[j] - back).dot(right));
                if (da <= 0.0) != (db <= 0.0) {
                    section.push(c[i].lerp(c[j], da / (da - db)));
                }
            }
        }
    }
    // The eye lies in that plane, so it only has to stay behind the
    // section's rear-most point to be outside the vehicle.
    let back = if section.is_empty() {
        section = corners.clone();
        back
    } else {
        let rear = section
            .iter()
            .map(|p| (*p - body.root).dot(fwd))
            .fold(f32::INFINITY, f32::min);
        back + fwd * (rear + body.reach(-fwd))
    };
    // The angle below the line of fire of the highest of `pts`, seen from
    // `e` behind the vehicle (in the view's vertical plane, as on screen:
    // the camera's forward and up both lie in it). It grows as the eye
    // backs away or rises.
    let below = |pts: &[Vec3], e: Vec3| {
        pts.iter()
            .map(|c| {
                let v = *c - e;
                pitch - v.y.atan2(v.dot(fwd).max(1e-4))
            })
            .fold(f32::INFINITY, f32::min)
    };
    // Framed: the section's top at the frame angle or lower. The line of
    // fire lies in the section's plane, so it can only meet the vehicle
    // there: with the frame angle at least 5°, it clears it.
    let low_enough = |e: Vec3| below(&section, e) >= frame;
    // The nearest the eye comes behind the vehicle, m.
    const NEAREST_M: f32 = 0.8;
    let floor_y = |p: Vec3| ground(p).map_or(f32::NEG_INFINITY, |g| g + rig.ground_clear_m);
    let at = |d: f32, y: f32| Vec3::new(back.x, y, back.z) - fwd * d;
    // Back away until the vehicle drops to the frame angle; where it is
    // already lower at the nearest, bring the eye down instead (never
    // under the ground).
    let lowest = floor_y(at(NEAREST_M, eye_y));
    eye_y = eye_y.max(lowest);
    let eye = if !low_enough(at(NEAREST_M, eye_y)) {
        let (mut lo, mut hi) = (NEAREST_M, 40.0f32);
        for _ in 0..30 {
            let mid = 0.5 * (lo + hi);
            if low_enough(at(mid, eye_y)) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let e = at(hi, eye_y);
        Vec3::new(e.x, e.y.max(floor_y(e)), e.z)
    } else {
        let (mut lo, mut hi) = (lowest.max(eye_y - 20.0), eye_y);
        for _ in 0..30 {
            let mid = 0.5 * (lo + hi);
            if low_enough(at(NEAREST_M, mid)) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        if hi - lowest.max(eye_y - 20.0) > 1e-3 {
            at(NEAREST_M, hi)
        } else {
            // Down at the ground and still too low in the frame (a view
            // across a corner): come nearer, never inside the vehicle.
            let y = hi;
            let (mut lo, mut hi) = (0.1f32, NEAREST_M);
            for _ in 0..30 {
                let mid = 0.5 * (lo + hi);
                if low_enough(at(mid, y)) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            at(hi, y)
        }
    };
    Some((eye, w))
}

/// A camera that follows a body from behind and above, with exponential
/// smoothing so it does not shake with the suspension.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ChaseCamera {
    /// Distance behind the target in metres.
    pub distance: f32,
    /// Height above the target in metres.
    pub height: f32,
    /// Offset to the body's right in metres, for a slight shoulder view.
    pub side: f32,
    /// Look-at height above the body in metres (aim framing: keeps the
    /// screen-centre reticle clear above the vehicle's roofline, FATE-143).
    pub look_up: f32,
    /// Look-at distance ahead of the body along its forward axis, metres.
    pub look_ahead: f32,
    /// Smoothing rate per second; higher follows more tightly.
    pub stiffness: f32,
    /// Smoothed position the eye hangs off (the body's position, lagged).
    anchor: Option<Vec3>,
    /// Smoothed heading (yaw about +Y, 0 = facing −Z) that both the eye and
    /// the look-ahead target are placed along, so a turn or spin swings the
    /// whole view around the body and never slides the body off to a side.
    yaw: Option<f32>,
    target: Vec3,
    /// The boom's length after collision (FATE-37 playtest finding 12):
    /// cut short at once when something comes between the camera and the
    /// target, let back out smoothly.
    boom: Option<f32>,
}

/// The shortest the chase camera's boom gets when pulled in, m.
pub const CHASE_MIN_BOOM_M: f32 = 1.2;
/// How fast a pulled-in boom lets back out, per second (exponential).
pub const CHASE_RELEASE_PER_S: f32 = 2.5;

impl Default for ChaseCamera {
    fn default() -> Self {
        Self {
            distance: 8.5,
            height: 2.9,
            side: 0.6,
            look_up: 2.25,
            look_ahead: 14.0,
            stiffness: 4.0,
            anchor: None,
            yaw: None,
            target: Vec3::ZERO,
            boom: None,
        }
    }
}

impl ChaseCamera {
    /// The smoothed heading (yaw about +Y, 0 = facing −Z), once it has
    /// followed a body.
    pub fn heading(&self) -> Option<f32> {
        self.yaw
    }

    /// Follows a body at `pos` with orientation `rot` (forward −Z) over `dt`
    /// seconds, and returns the camera for this frame.
    pub fn update(&mut self, pos: Vec3, rot: Quat, dt: f32) -> Camera {
        self.update_occluded(pos, rot, dt, |_, _, _| None)
    }

    /// [`Self::update`] that keeps the camera out of walls. `sweep(from,
    /// dir, len)` sweeps the camera's clearance sphere from the target along
    /// the unit `dir` and returns how far it gets before touching something,
    /// if it does within `len`. The boom is cut to that at once, never
    /// shorter than [`CHASE_MIN_BOOM_M`], and lets back out at
    /// [`CHASE_RELEASE_PER_S`], so the view never shows a wall's inside and
    /// does not pop back when the wall is passed.
    pub fn update_occluded(
        &mut self,
        pos: Vec3,
        rot: Quat,
        dt: f32,
        sweep: impl Fn(Vec3, Vec3, f32) -> Option<f32>,
    ) -> Camera {
        let body_fwd = rot * Vec3::NEG_Z;
        let body_yaw = if body_fwd.x.abs() + body_fwd.z.abs() > 1e-6 {
            body_fwd.x.atan2(-body_fwd.z)
        } else {
            self.yaw.unwrap_or(0.0)
        };
        let k = 1.0 - (-self.stiffness * dt.max(0.0)).exp();
        // The heading and the anchor are smoothed at the same rate, and both
        // the eye and the look-ahead target hang off the smoothed heading:
        // the eye alone lagging behind a target that swung with the body at
        // once pushed the body to the screen edge after a turn (FATE-143).
        let yaw = match self.yaw {
            Some(y) => {
                let d = (body_yaw - y + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI;
                (y + d * k + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI
            }
            None => body_yaw,
        };
        self.yaw = Some(yaw);
        let fwd = Vec3::new(yaw.sin(), 0.0, -yaw.cos());
        let right = fwd.cross(Vec3::Y);
        let anchor = match self.anchor {
            Some(a) => a.lerp(pos, k),
            None => pos,
        };
        self.anchor = Some(anchor);
        let eye = anchor - fwd * self.distance + right * self.side + Vec3::Y * self.height;
        // Aim framing (FATE-143): look above the roofline and ahead along the
        // travel direction so the reticle sits clear of the player's vehicle.
        // The side offset moves only the eye: a scene's three-quarter view
        // (several metres to the side) would otherwise look past the body.
        self.target = pos + fwd * self.look_ahead + Vec3::Y * self.look_up;
        // Sweep occlusion from the vehicle's cab pivot toward the eye so walls
        // pull the boom in around the vehicle without hitting the target ahead.
        let pivot = pos + Vec3::Y * 1.2;
        let boom = eye - pivot;
        let len = boom.length();
        let Some(dir) = boom.try_normalize() else {
            return Camera::look_at(eye, self.target);
        };
        let allowed = sweep(pivot, dir, len)
            .map_or(len, |hit| hit.max(CHASE_MIN_BOOM_M))
            .min(len);
        let k = 1.0 - (-CHASE_RELEASE_PER_S * dt.max(0.0)).exp();
        let shown = match self.boom {
            Some(b) if b < allowed => b + (allowed - b) * k,
            _ => allowed,
        };
        self.boom = Some(shown);
        Camera::look_at(pivot + dir * shown, self.target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_projects_to_the_centre() {
        let c = Camera::look_at(Vec3::new(3.0, 2.0, 5.0), Vec3::new(0.0, 1.0, 0.0));
        let p = c.view_proj(16.0 / 9.0).project_point3(c.target);
        assert!(p.x.abs() < 1e-5 && p.y.abs() < 1e-5);
        assert!(p.z > 0.0 && p.z < 1.0, "depth {} in 0..1", p.z);
    }

    #[test]
    fn orbit_keeps_its_distance_and_clamps_pitch() {
        let mut o = OrbitCamera::default();
        o.rotate(1.0, 10.0);
        assert!(o.pitch <= std::f32::consts::FRAC_PI_2);
        // Straight down still has a usable up.
        let c = o.camera();
        assert!(c.up.cross(c.target - c.eye).length() > 0.1);
        let c = o.camera();
        assert!(((c.eye - c.target).length() - o.distance).abs() < 1e-4);
    }

    #[test]
    fn chase_pulls_in_at_once_and_lets_out_smoothly() {
        let mut ch = ChaseCamera::default();
        let pivot = Vec3::Y * 1.2;
        let free = ch.update(Vec3::ZERO, Quat::IDENTITY, 0.0);
        let full = (free.eye - pivot).length();
        // A wall 3 m behind the vehicle pivot.
        let c = ch.update_occluded(Vec3::ZERO, Quat::IDENTITY, 1.0 / 60.0, |_, _, l| {
            (l > 3.0).then_some(3.0)
        });
        assert!(((c.eye - pivot).length() - 3.0).abs() < 1e-4);
        // Clear again: one frame later it is only a little way out.
        let c = ch.update_occluded(Vec3::ZERO, Quat::IDENTITY, 1.0 / 60.0, |_, _, _| None);
        let out = (c.eye - pivot).length();
        assert!(out > 3.0 && out < 3.3, "{out}");
        // And all the way out after a few seconds.
        for _ in 0..600 {
            ch.update(Vec3::ZERO, Quat::IDENTITY, 1.0 / 60.0);
        }
        let c = ch.update(Vec3::ZERO, Quat::IDENTITY, 1.0 / 60.0);
        assert!(((c.eye - pivot).length() - full).abs() < 1e-2);
        // Never shorter than the minimum, even against a wall at the pivot.
        let c = ch.update_occluded(Vec3::ZERO, Quat::IDENTITY, 0.0, |_, _, _| Some(0.0));
        assert!(((c.eye - pivot).length() - CHASE_MIN_BOOM_M).abs() < 1e-4);
    }

    #[test]
    fn chase_sits_behind_a_body_facing_minus_z() {
        let mut ch = ChaseCamera::default();
        let c = ch.update(Vec3::ZERO, Quat::IDENTITY, 0.0);
        assert!(c.eye.z > 0.0, "behind a −Z-facing body means +Z");
        assert!(c.eye.y > 0.0);
    }

    #[test]
    fn chase_frames_the_body_lower_centre_at_rest() {
        let mut ch = ChaseCamera::default();
        for _ in 0..120 {
            ch.update(Vec3::ZERO, Quat::IDENTITY, 1.0 / 60.0);
        }
        let c = ch.update(Vec3::ZERO, Quat::IDENTITY, 1.0 / 60.0);
        let vp = c.view_proj(16.0 / 9.0);
        let centre = vp.project_point3(Vec3::Y * 0.8);
        assert!(centre.x.abs() < 0.15 && centre.y < 0.0, "{centre}");
        // The screen-centre reticle sits above a 2 m roof.
        let roof = vp.project_point3(Vec3::Y * 2.0);
        assert!(roof.y < 0.0, "{roof}");
    }

    #[test]
    fn chase_keeps_the_body_in_the_middle_third_through_a_spin() {
        let mut ch = ChaseCamera::default();
        let dt = 1.0 / 60.0;
        for _ in 0..120 {
            ch.update(Vec3::ZERO, Quat::IDENTITY, dt);
        }
        // The body spins 180 degrees at once and the camera swings round it.
        let spun = Quat::from_rotation_y(std::f32::consts::PI);
        for i in 0..240 {
            let c = ch.update(Vec3::ZERO, spun, dt);
            let p = c.view_proj(16.0 / 9.0).project_point3(Vec3::Y * 0.8);
            assert!(
                p.z > 0.0 && p.z < 1.0,
                "frame {i}: body off screen, depth {}",
                p.z
            );
            assert!(p.x.abs() < 1.0 / 3.0, "frame {i}: body at x {}", p.x);
        }
        // Settled: behind the spun body, which faces +Z.
        let c = ch.update(Vec3::ZERO, spun, dt);
        assert!(c.eye.z < 0.0, "{}", c.eye);
    }

    #[test]
    fn chase_keeps_a_three_quarter_view_on_the_body() {
        // A scene's own wide side offset (the showcase views use about 4.3 m).
        let mut ch = ChaseCamera {
            side: 4.3,
            ..ChaseCamera::default()
        };
        let c = ch.update(Vec3::ZERO, Quat::IDENTITY, 0.0);
        let p = c.view_proj(16.0 / 9.0).project_point3(Vec3::Y * 0.8);
        assert!(p.z > 0.0 && p.z < 1.0 && p.x.abs() < 1.0 / 3.0, "{p}");
    }

    /// A pickup-sized box: 4.8 m long, 1.9 m tall, root 0.5 m up.
    fn pickup() -> RigBody {
        RigBody {
            root: Vec3::new(0.0, 0.9, 0.0),
            boxes: vec![RigBox {
                centre: Vec3::new(0.0, 1.0, 0.0),
                rot: Quat::IDENTITY,
                half: Vec3::new(0.95, 0.95, 2.4),
            }],
        }
    }

    #[test]
    fn the_rig_looks_where_the_player_pitches_and_never_through_the_vehicle() {
        let rig = OrbitRig::builtin();
        let body = pickup();
        for deg in (-80..=90).step_by(5) {
            let o = OrbitCamera {
                pitch: -(deg as f32).to_radians(),
                yaw: 0.0,
                ..OrbitCamera::default()
            };
            let p = rig_pose(rig, &o, &body, None, |_| Some(0.05));
            let c = p.camera(p.boom);
            let dir = (c.target - c.eye).normalize();
            assert!(
                (dir.y.asin().to_degrees() - deg as f32).abs() < 0.05,
                "{deg}"
            );
            assert!(body.first_hit(c.eye, dir, 400.0, 0.0).is_none(), "{deg}°");
            assert!(
                c.eye.y >= 0.05 + rig.ground_clear_m - 1e-4,
                "{deg}°: {}",
                c.eye
            );
            // The reticle stays the screen centre.
            let n = c.view_proj(16.0 / 9.0).project_point3(c.eye + dir * 20.0);
            assert!(n.x.abs() < 1e-4 && n.y.abs() < 1e-4, "{deg}°: {n}");
        }
    }

    #[test]
    fn looking_down_the_pivot_slides_over_the_bumper_and_up_the_boom_meets_the_ground() {
        let rig = OrbitRig::builtin();
        let body = pickup();
        let at = |deg: f32| {
            let o = OrbitCamera {
                pitch: -deg.to_radians(),
                yaw: 0.0,
                ..OrbitCamera::default()
            };
            rig_pose(rig, &o, &body, None, |_| Some(0.05))
        };
        // Yaw 0 looks along −Z: the pivot moves forward (−z) looking down.
        assert!(at(-80.0).pivot.z < -2.0, "{}", at(-80.0).pivot);
        assert!(at(0.0).pivot.z.abs() < 0.1);
        // Looking up steeply the boom is cut short by the ground.
        let up = at(60.0);
        assert!(up.boom < up.boom_free, "{up:?}");
    }

    #[test]
    fn soft_max_is_at_least_the_larger_and_exact_when_apart() {
        assert_eq!(soft_max(1.0, -5.0, 1.0), 1.0);
        assert!(soft_max(1.0, 1.0, 1.0) > 1.0);
        assert!((soft_max(1.0, 0.9, 1.0) - 1.0).abs() < 0.25);
    }
}
