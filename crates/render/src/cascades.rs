//! Cascaded shadow maps (FATE-30): split distances and one light matrix per
//! cascade.
//!
//! Splits use the practical scheme, a blend of logarithmic and uniform:
//!
//! ```text
//! d_i = λ · n · (f / n)^(i / N) + (1 − λ) · (n + (f − n) · i / N)
//! ```
//!
//! Each cascade fits an orthographic light frustum around the bounding sphere
//! of its slice of the camera frustum. The sphere's size depends only on the
//! slice, never on the camera's rotation, and its centre is snapped to whole
//! shadow texels in light space, so shadows do not shimmer as the camera
//! turns or moves.

use fate_core::{Mat4, Vec3};

use crate::Camera;

/// How far behind each cascade's sphere the light frustum starts, metres, so
/// tall casters outside the view still cast into it.
pub const CASTER_MARGIN: f32 = 120.0;

/// One shadow cascade.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Cascade {
    /// World to light clip space (depth 0..1).
    pub view_proj: Mat4,
    /// Camera-space depth where this cascade ends, metres.
    pub far: f32,
    /// World size of one shadow texel, metres.
    pub texel: f32,
    /// Centre of the bounding sphere of its slice of the view, world.
    pub centre: Vec3,
    /// That sphere's radius, metres.
    pub radius: f32,
}

impl Cascade {
    /// Whether the shadow map drawn for `self` still covers `now`'s slice
    /// of the view (FATE-128 noon perf: the farthest cascade is reused for
    /// a few frames): the same sphere size and light, and the centre moved
    /// by under `share` of the radius, so the slice stays inside the drawn
    /// square but for a sliver at its edge.
    pub fn covers(&self, now: &Cascade, share: f32) -> bool {
        self.radius == now.radius && self.centre.distance(now.centre) <= share * self.radius
    }
}

/// `n + 1` split depths from `near` to `far` for `n` cascades.
pub fn split_distances(near: f32, far: f32, n: u32, lambda: f32) -> Vec<f32> {
    let near = near.max(0.01);
    (0..=n)
        .map(|i| {
            let s = i as f32 / n as f32;
            let log = near * (far / near).powf(s);
            let uni = near + (far - near) * s;
            lambda * log + (1.0 - lambda) * uni
        })
        .collect()
}

/// A unit vector not parallel to `d`, for building light views.
fn up_for(d: Vec3) -> Vec3 {
    if d.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y }
}

/// The light's rotation-only view: looks along −`sun_dir`.
pub fn light_rotation(sun_dir: Vec3) -> Mat4 {
    let d = -sun_dir.normalize_or(Vec3::Y);
    glam::camera::rh::view::look_to_mat4(Vec3::ZERO, d, up_for(d))
}

/// Fits `n` cascades out to `distance` metres for `cam` at `aspect`, with
/// `size`² texels each.
pub fn fit(
    cam: &Camera,
    aspect: f32,
    sun_dir: Vec3,
    distance: f32,
    n: u32,
    lambda: f32,
    size: u32,
) -> Vec<Cascade> {
    let fwd = (cam.target - cam.eye).normalize_or(Vec3::NEG_Z);
    let ty = (cam.fov_y * 0.5).tan();
    let tx = ty * aspect.max(1e-3);
    let splits = split_distances(cam.near, distance.min(cam.far), n, lambda);
    let rot = light_rotation(sun_dir);
    splits
        .windows(2)
        .map(|w| {
            let (d0, d1) = (w[0], w[1]);
            // Sphere through the slice: its centre on the view axis at
            // depth c, equidistant from the near and far corner rings.
            let k = tx * tx + ty * ty;
            let c = ((d0 + d1) * 0.5 * (1.0 + k)).min(d1);
            let r_near = ((d0 - c).powi(2) + d0 * d0 * k).sqrt();
            let r_far = ((d1 - c).powi(2) + d1 * d1 * k).sqrt();
            // Quantise the radius so tiny float changes cannot resize it.
            let radius = (r_near.max(r_far) * 16.0).ceil() / 16.0;
            let centre = cam.eye + fwd * c;
            let texel = 2.0 * radius / size as f32;
            let ls = rot.transform_point3(centre);
            let sx = (ls.x / texel).floor() * texel;
            let sy = (ls.y / texel).floor() * texel;
            let proj = glam::camera::rh::proj::directx::orthographic(
                sx - radius,
                sx + radius,
                sy - radius,
                sy + radius,
                -ls.z - radius - CASTER_MARGIN,
                -ls.z + radius,
            );
            Cascade {
                view_proj: proj * rot,
                far: d1,
                texel,
                centre,
                radius,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_start_at_near_and_end_at_far() {
        let s = split_distances(0.1, 150.0, 3, 0.8);
        assert_eq!(s.len(), 4);
        assert!((s[0] - 0.1).abs() < 1e-5);
        assert!((s[3] - 150.0).abs() < 1e-3);
        assert!(s.windows(2).all(|w| w[1] > w[0]));
        // Logarithmic weighting puts the first split well inside a third.
        assert!(s[1] < 50.0);
    }

    #[test]
    fn lambda_zero_is_uniform() {
        let s = split_distances(1.0, 100.0, 4, 0.0);
        for (i, d) in s.iter().enumerate() {
            assert!((d - (1.0 + 99.0 * i as f32 / 4.0)).abs() < 1e-3);
        }
    }

    #[test]
    fn every_slice_corner_lands_inside_its_cascade() {
        let cam = Camera::look_at(Vec3::new(3.0, 5.0, 9.0), Vec3::new(-4.0, 0.0, -20.0));
        let aspect = 16.0 / 9.0;
        let sun = Vec3::new(0.4, 0.8, 0.3);
        let cs = fit(&cam, aspect, sun, 150.0, 3, 0.8, 2048);
        let splits = split_distances(cam.near, 150.0, 3, 0.8);
        let fwd = (cam.target - cam.eye).normalize();
        let right = fwd.cross(Vec3::Y).normalize();
        let up = right.cross(fwd);
        let ty = (cam.fov_y * 0.5).tan();
        let tx = ty * aspect;
        for (i, c) in cs.iter().enumerate() {
            for d in [splits[i], splits[i + 1]] {
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let p = cam.eye + fwd * d + right * (sx * tx * d) + up * (sy * ty * d);
                    let q = c.view_proj * p.extend(1.0);
                    assert!(
                        q.x.abs() <= 1.0 + 1e-3 && q.y.abs() <= 1.0 + 1e-3,
                        "{i} {q}"
                    );
                    assert!((0.0..=1.0).contains(&q.z), "{i} depth {}", q.z);
                }
            }
        }
    }

    #[test]
    fn a_cascade_covers_small_moves_of_the_view_only() {
        let sun = Vec3::new(0.4, 0.8, 0.3);
        let a = Camera::look_at(Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, 0.0, -30.0));
        let far = |c: &Camera| fit(c, 1.5, sun, 150.0, 3, 0.8, 2048)[2];
        let mut b = a;
        b.eye.x += 0.5;
        b.target.x += 0.5;
        assert!(far(&a).covers(&far(&b), 0.05));
        // Turned round: the slice is elsewhere.
        let c = Camera::look_at(a.eye, Vec3::new(30.0, 0.0, 0.0));
        assert!(!far(&a).covers(&far(&c), 0.05));
    }

    #[test]
    fn small_camera_moves_shift_shadows_by_whole_texels() {
        let sun = Vec3::new(0.4, 0.8, 0.3);
        let a = Camera::look_at(Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, 0.0, -30.0));
        let mut b = a;
        b.eye.x += 0.013;
        b.target.x += 0.013;
        let ca = fit(&a, 1.5, sun, 150.0, 3, 0.8, 2048)[0];
        let cb = fit(&b, 1.5, sun, 150.0, 3, 0.8, 2048)[0];
        assert_eq!(ca.texel, cb.texel);
        // The same world point moves by a whole number of texels in the map.
        let p = Vec3::new(1.0, 0.0, -5.0).extend(1.0);
        let (qa, qb) = (ca.view_proj * p, cb.view_proj * p);
        let texels = (qa.x - qb.x) * 2048.0 / 2.0;
        assert!((texels - texels.round()).abs() < 1e-2, "{texels}");
    }
}
