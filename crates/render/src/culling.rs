//! View-frustum culling with bounding spheres (FATE-30).

use fate_core::{Mat4, Vec3, Vec4};

/// The six planes of a view-projection, pointing inwards.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Frustum {
    planes: [Vec4; 6],
}

impl Frustum {
    /// Extracts the planes of `view_proj` (depth 0..1, as wgpu uses).
    pub fn from_view_proj(m: Mat4) -> Self {
        let r = m.transpose();
        let (r0, r1, r2, r3) = (r.x_axis, r.y_axis, r.z_axis, r.w_axis);
        let mut planes = [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r2, r3 - r2];
        for p in &mut planes {
            let len = p.truncate().length();
            if len > 0.0 {
                *p /= len;
            }
        }
        Self { planes }
    }

    /// Whether a sphere touches the frustum.
    pub fn sphere(&self, centre: Vec3, radius: f32) -> bool {
        self.planes
            .iter()
            .all(|p| p.truncate().dot(centre) + p.w >= -radius)
    }

    /// The six inward-pointing plane equations `[nx, ny, nz, d]` for GPU upload.
    pub fn planes_raw(&self) -> [[f32; 4]; 6] {
        self.planes.map(|p| p.to_array())
    }
}

/// A bounding sphere for `positions`: the centre of their box and the
/// furthest point from it.
pub fn bounding_sphere(positions: &[[f32; 3]]) -> (Vec3, f32) {
    let Some(first) = positions.first() else {
        return (Vec3::ZERO, 0.0);
    };
    let (lo, hi) = positions
        .iter()
        .fold((Vec3::from(*first), Vec3::from(*first)), |(lo, hi), p| {
            (lo.min(Vec3::from(*p)), hi.max(Vec3::from(*p)))
        });
    let c = (lo + hi) * 0.5;
    let r = positions
        .iter()
        .map(|p| Vec3::from(*p).distance_squared(c))
        .fold(0.0, f32::max)
        .sqrt();
    (c, r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Camera;

    #[test]
    fn spheres_in_front_are_kept_and_behind_are_culled() {
        let cam = Camera::look_at(Vec3::ZERO, Vec3::NEG_Z);
        let f = Frustum::from_view_proj(cam.view_proj(1.0));
        assert!(f.sphere(Vec3::new(0.0, 0.0, -10.0), 1.0));
        assert!(!f.sphere(Vec3::new(0.0, 0.0, 10.0), 1.0));
        assert!(!f.sphere(Vec3::new(50.0, 0.0, -10.0), 1.0));
        // Straddling the left plane.
        assert!(f.sphere(Vec3::new(-6.5, 0.0, -10.0), 1.0));
        assert!(!f.sphere(Vec3::new(0.0, 0.0, -3000.0), 1.0));
    }

    #[test]
    fn bounding_sphere_contains_every_point() {
        let pts = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 4.0, 1.0]];
        let (c, r) = bounding_sphere(&pts);
        for p in pts {
            assert!(Vec3::from(p).distance(c) <= r + 1e-5);
        }
    }
}
