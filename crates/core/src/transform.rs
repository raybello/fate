//! Pose components and render interpolation.

use bevy_ecs::component::Component;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// A body's pose in sim space: metres, right-handed, Y-up.
#[derive(Component, Copy, Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Transform {
    /// Position in metres.
    pub pos: Vec3,
    /// Orientation (unit quaternion).
    pub rot: Quat,
}

/// The pose at the start of the current tick, copied from [`Transform`] by
/// the `TickStart` system set before any fixed system runs.
#[derive(Component, Copy, Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct PrevTransform(pub Transform);

/// Interpolates between the previous and current sim pose for rendering:
/// linear for position, spherical (shortest path) for rotation.
/// `alpha` is [`crate::FixedStep::alpha`]; 0 gives `prev`, 1 gives `cur`.
pub fn interp(prev: &Transform, cur: &Transform, alpha: f32) -> Transform {
    Transform {
        pos: prev.pos.lerp(cur.pos, alpha),
        rot: prev.rot.slerp(cur.rot, alpha),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poses() -> (Transform, Transform) {
        let a = Transform {
            pos: Vec3::new(1.0, 2.0, 3.0),
            rot: Quat::from_rotation_y(0.3),
        };
        let b = Transform {
            pos: Vec3::new(-4.0, 0.5, 9.0),
            rot: Quat::from_rotation_y(1.7) * Quat::from_rotation_x(0.4),
        };
        (a, b)
    }

    #[test]
    fn interp_returns_the_endpoints() {
        let (a, b) = poses();
        let at0 = interp(&a, &b, 0.0);
        let at1 = interp(&a, &b, 1.0);
        assert!(at0.pos.abs_diff_eq(a.pos, 1e-6) && at0.rot.abs_diff_eq(a.rot, 1e-6));
        assert!(at1.pos.abs_diff_eq(b.pos, 1e-6) && at1.rot.abs_diff_eq(b.rot, 1e-6));
    }

    #[test]
    fn interp_midpoint_is_halfway_and_normalised() {
        let (a, b) = poses();
        let mid = interp(&a, &b, 0.5);
        assert!(mid.pos.abs_diff_eq((a.pos + b.pos) * 0.5, 1e-6));
        assert!((mid.rot.length() - 1.0).abs() < 1e-6);
        assert!((mid.rot.angle_between(a.rot) - mid.rot.angle_between(b.rot)).abs() < 1e-5);
    }
}
