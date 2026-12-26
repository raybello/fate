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
        let back = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch) * Vec3::Z;
        Camera::look_at(self.target + back * self.distance, self.target)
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
    /// Offset to the body's right in metres, for a three-quarter view.
    pub side: f32,
    /// Smoothing rate per second; higher follows more tightly.
    pub stiffness: f32,
    eye: Option<Vec3>,
    target: Vec3,
}

impl Default for ChaseCamera {
    fn default() -> Self {
        Self {
            distance: 9.0,
            height: 3.5,
            side: 3.0,
            stiffness: 4.0,
            eye: None,
            target: Vec3::ZERO,
        }
    }
}

impl ChaseCamera {
    /// Follows a body at `pos` with orientation `rot` (forward −Z) over `dt`
    /// seconds, and returns the camera for this frame.
    pub fn update(&mut self, pos: Vec3, rot: Quat, dt: f32) -> Camera {
        let mut fwd = rot * Vec3::NEG_Z;
        fwd.y = 0.0;
        let fwd = fwd.try_normalize().unwrap_or(Vec3::NEG_Z);
        let right = fwd.cross(Vec3::Y);
        let want = pos - fwd * self.distance + right * self.side + Vec3::Y * self.height;
        let k = 1.0 - (-self.stiffness * dt.max(0.0)).exp();
        let eye = match self.eye {
            Some(e) => e.lerp(want, k),
            None => want,
        };
        self.eye = Some(eye);
        self.target = pos + Vec3::Y * 0.8;
        Camera::look_at(eye, self.target)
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
    fn chase_sits_behind_a_body_facing_minus_z() {
        let mut ch = ChaseCamera::default();
        let c = ch.update(Vec3::ZERO, Quat::IDENTITY, 0.0);
        assert!(c.eye.z > 0.0, "behind a −Z-facing body means +Z");
        assert!(c.eye.y > 0.0);
    }
}
