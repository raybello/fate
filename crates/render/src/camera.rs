//! Cameras: the plain [`Camera`] the renderer takes each frame, and two
//! controllers that produce one, [`OrbitCamera`] and [`ChaseCamera`].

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
    /// Angle above the horizon in radians, kept inside ±85°.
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
        let limit = 85f32.to_radians();
        self.yaw += dyaw;
        self.pitch = (self.pitch + dpitch).clamp(-limit, limit);
    }

    /// Moves closer (`factor` < 1) or further away, between 1 m and 500 m.
    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(1.0, 500.0);
    }

    /// The camera for this frame.
    pub fn camera(&self) -> Camera {
        Camera::look_at(self.target + self.back() * self.distance, self.target)
    }

    /// Unit vector from the target towards the eye.
    fn back(&self) -> Vec3 {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch) * Vec3::Z
    }

    /// The camera with the aim framing of an orbit view that follows the
    /// player's vehicle (FATE-158): the eye circles the vehicle as in
    /// [`Self::camera`], with the pitch kept inside the framing's range
    /// ([`OrbitFraming::pitch_range`]) and
    /// the distance at least its minimum, but the look-at point sits
    /// `look_ahead` metres beyond the vehicle along the view's level
    /// heading and at least `look_up` above it, raised further when needed
    /// so the line of sight passes `clear` metres above the vehicle's root
    /// across `clear_radius` metres either side of it. The screen-centre
    /// reticle then sits above the roofline with the horizon in view, as in
    /// the chase view.
    pub fn framed(&self, f: &OrbitFraming) -> Camera {
        let distance = self.distance.max(f.min_distance);
        let (lo, hi) = f.pitch_range(distance);
        let o = Self {
            pitch: self.pitch.clamp(lo, hi),
            distance,
            ..*self
        };
        let back = o.back();
        let eye = o.target + back * o.distance;
        let flat = Vec3::new(-back.x, 0.0, -back.z);
        let Some(fwd) = flat.try_normalize() else {
            return Camera::look_at(eye, o.target + Vec3::Y * f.look_up);
        };
        let b = o.distance * o.pitch.cos();
        let h = o.distance * o.pitch.sin();
        let up = f.look_up.max(orbit_look_height(
            b,
            h,
            f.look_ahead,
            f.clear,
            f.clear_radius,
        ));
        Camera::look_at(eye, o.target + fwd * f.look_ahead + Vec3::Y * up)
    }
}

/// The lowest look-at height (above the target) at which the line from an
/// eye `b` metres behind and `h` above the target to a point `a` ahead
/// passes at least `clear` above the target across `r` either side of it.
fn orbit_look_height(b: f32, h: f32, a: f32, clear: f32, r: f32) -> f32 {
    // Along the line, height at horizontal distance x from the eye is
    // h + (L - h) x / (b + a); it must reach `clear` at x = b - r and b + r.
    [b - r, b + r]
        .into_iter()
        .filter(|x| *x > 1e-3)
        .map(|x| h + (clear - h) * (b + a) / x)
        .fold(f32::NEG_INFINITY, f32::max)
}

/// Aim framing for an orbit view around the player's vehicle (FATE-158),
/// from `data/aim.ron`. See [`OrbitCamera::framed`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct OrbitFraming {
    /// Least look-at height above the vehicle root, m.
    pub look_up: f32,
    /// Look-at distance beyond the vehicle along the view's heading, m.
    pub look_ahead: f32,
    /// Height above the vehicle root the line of sight must clear, m.
    pub clear: f32,
    /// Half the length of vehicle the line of sight must clear, m.
    pub clear_radius: f32,
    /// Least eye distance from the vehicle, m.
    pub min_distance: f32,
    /// Lowest pitch, radians above the horizon.
    pub min_pitch: f32,
    /// Highest pitch, radians; above it the vehicle leaves the frame.
    pub max_pitch: f32,
    /// Least eye height above the vehicle root, m: lower, no line of sight
    /// from the eye clears the roof with the horizon still in view.
    pub min_eye: f32,
}

impl OrbitFraming {
    /// The pitch range at eye distance `distance`: `min_pitch` ..
    /// `max_pitch`, raised so the eye is at least `min_eye` up.
    pub fn pitch_range(&self, distance: f32) -> (f32, f32) {
        let eye = (self.min_eye / distance.max(1e-3)).min(1.0).asin();
        let lo = self.min_pitch.max(eye).min(self.max_pitch);
        (lo, self.max_pitch)
    }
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
        assert!(o.pitch < 1.49);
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
}
