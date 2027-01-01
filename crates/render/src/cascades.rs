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

/// Which of the far cascade's casters a pass draws (FATE-128 noon perf):
/// a refresh is spread over several frames, every `of`-th caster each.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FarPart {
    /// Every caster, the layer cleared first.
    All,
    /// Casters `k`, `k + of`, `k + 2 of` and so on. Part 0 clears the
    /// layer nothing samples yet; the others draw over it, and the layer
    /// is sampled from the frame of the last part (`of - 1`).
    Slice {
        /// Which part, from 0.
        k: u8,
        /// How many parts.
        of: u8,
    },
}

impl FarPart {
    /// Whether caster `i` (in draw order) is in this part.
    pub fn has(self, i: usize) -> bool {
        match self {
            FarPart::All => true,
            FarPart::Slice { k, of } => i % usize::from(of.max(1)) == usize::from(k),
        }
    }

    /// Whether the pass clears its layer first.
    pub fn clears(self) -> bool {
        matches!(self, FarPart::All | FarPart::Slice { k: 0, .. })
    }
}

/// A far cascade pass to draw this frame: its light, layer and casters.
#[derive(Copy, Clone, Debug)]
pub struct FarDraw {
    /// The light it draws from.
    pub cascade: Cascade,
    /// The shadow array layer it draws into.
    pub layer: u32,
    /// Which casters.
    pub part: FarPart,
}

/// The far cascade's maps across frames (FATE-128 noon perf). It has two
/// layers, the farthest cascade's own (`cascades - 1`) and a spare
/// (`cascades`): one is sampled while the next is drawn into the other,
/// half its casters a frame.
#[derive(Copy, Clone, Debug)]
pub struct FarCache {
    shown: Cascade,
    sun: Vec3,
    layer: u32,
    age: u32,
    cascades: u32,
    size: u32,
    /// The map being drawn into the spare layer, its sun and the parts
    /// drawn so far.
    next: Option<(Cascade, Vec3, u8)>,
}

/// One frame of the far cascade with the view's fit `fit`: the cascade and
/// layer to sample, and the pass to draw, if any. A map is kept while the
/// sun holds (dot over 0.99999) and it covers `fit` (centre within 4 % of
/// its radius). Every `every` frames the next map is drawn into the spare
/// layer over the last `parts` of them (one part of the casters each;
/// `parts` is clamped to 1..=`every`, and 1 draws it whole) and then
/// sampled; when the view or sun outruns it, or the cascade count or map
/// size change, it is drawn whole at once.
pub fn far_step(
    cache: &mut Option<FarCache>,
    fit: Cascade,
    sun: Vec3,
    cascades: u32,
    size: u32,
    every: u32,
    parts: u32,
) -> (Cascade, u32, Option<FarDraw>) {
    let of = parts.clamp(1, every.max(1)).min(u32::from(u8::MAX)) as u8;
    let fi = cascades.saturating_sub(1);
    let spare = |l: u32| if l == fi { cascades } else { fi };
    let holds = |c: &Cascade, s: Vec3| s.dot(sun) > 0.999_99 && c.covers(&fit, 0.04);
    let mut layer = fi;
    if let Some(k) = cache
        .as_mut()
        .filter(|k| k.cascades == cascades && k.size == size)
    {
        layer = k.layer;
        if holds(&k.shown, k.sun) {
            if let Some((c, s, done)) = k.next.take() {
                if holds(&c, s) {
                    let to = spare(k.layer);
                    let part = FarPart::Slice { k: done, of };
                    let draw = FarDraw {
                        cascade: c,
                        layer: to,
                        part,
                    };
                    if done + 1 < of {
                        k.age += 1;
                        k.next = Some((c, s, done + 1));
                        return (k.shown, k.layer, Some(draw));
                    }
                    *k = FarCache {
                        shown: c,
                        sun: s,
                        layer: to,
                        age: 0,
                        next: None,
                        ..*k
                    };
                    return (c, to, Some(draw));
                }
            } else if k.age + 1 < every {
                k.age += 1;
                let mut draw = None;
                if of >= 2 && k.age + u32::from(of) == every + 1 {
                    k.next = Some((fit, sun, 1));
                    draw = Some(FarDraw {
                        cascade: fit,
                        layer: spare(k.layer),
                        part: FarPart::Slice { k: 0, of },
                    });
                }
                return (k.shown, k.layer, draw);
            }
        }
    }
    *cache = Some(FarCache {
        shown: fit,
        sun,
        layer,
        age: 0,
        cascades,
        size,
        next: None,
    });
    let draw = FarDraw {
        cascade: fit,
        layer,
        part: FarPart::All,
    };
    (fit, layer, Some(draw))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn far(x: f32) -> Cascade {
        Cascade {
            view_proj: Mat4::IDENTITY,
            far: 150.0,
            texel: 0.1,
            centre: Vec3::new(x, 0.0, 0.0),
            radius: 100.0,
        }
    }

    #[test]
    fn the_far_cascade_refreshes_over_two_frames_into_the_spare_layer() {
        let mut cache = None;
        let sun = Vec3::Y;
        let parts: Vec<_> = (0..9)
            .map(|_| {
                let (_, layer, d) = far_step(&mut cache, far(0.0), sun, 3, 2048, 4, 2);
                (layer, d.map(|d| (d.layer, d.part)))
            })
            .collect();
        use FarPart::*;
        let half = |k| Slice { k, of: 2 };
        assert_eq!(
            parts,
            vec![
                (2, Some((2, All))),
                (2, None),
                (2, None),
                (2, Some((3, half(0)))),
                (3, Some((3, half(1)))),
                (3, None),
                (3, None),
                (3, Some((2, half(0)))),
                (2, Some((2, half(1)))),
            ]
        );
    }

    #[test]
    fn the_far_cascade_can_refresh_a_quarter_each_frame() {
        let mut cache = None;
        let sun = Vec3::Y;
        let parts: Vec<_> = (0..9)
            .map(|_| {
                let (_, layer, d) = far_step(&mut cache, far(0.0), sun, 3, 2048, 4, 4);
                (layer, d.map(|d| (d.layer, d.part)))
            })
            .collect();
        use FarPart::*;
        let q = |k| Slice { k, of: 4 };
        assert_eq!(
            parts,
            vec![
                (2, Some((2, All))),
                (2, Some((3, q(0)))),
                (2, Some((3, q(1)))),
                (2, Some((3, q(2)))),
                (3, Some((3, q(3)))),
                (3, Some((2, q(0)))),
                (3, Some((2, q(1)))),
                (3, Some((2, q(2)))),
                (2, Some((2, q(3)))),
            ]
        );
        // One part (or more parts than frames) draws each map whole.
        let mut cache = None;
        let whole: Vec<_> = (0..5)
            .map(|_| {
                far_step(&mut cache, far(0.0), sun, 3, 2048, 4, 1)
                    .2
                    .map(|d| d.part)
            })
            .collect();
        assert_eq!(whole, vec![Some(All), None, None, None, Some(All)]);
    }

    #[test]
    fn a_far_map_the_view_outran_is_drawn_whole_at_once() {
        let mut cache = None;
        let sun = Vec3::Y;
        far_step(&mut cache, far(0.0), sun, 3, 2048, 4, 2);
        for _ in 0..3 {
            far_step(&mut cache, far(0.0), sun, 3, 2048, 4, 2);
        }
        // Half drawn into layer 3; the view jumps 10 m (over 4 % of 100 m).
        let (c, layer, d) = far_step(&mut cache, far(10.0), sun, 3, 2048, 4, 2);
        let d = d.unwrap();
        assert_eq!((layer, d.layer, d.part), (2, 2, FarPart::All));
        assert_eq!(c.centre.x, 10.0);
        // The sun moving does the same.
        let (_, _, d) = far_step(
            &mut cache,
            far(10.0),
            Vec3::new(0.1, 1.0, 0.0).normalize(),
            3,
            2048,
            4,
            2,
        );
        assert_eq!(d.unwrap().part, FarPart::All);
    }

    #[test]
    fn a_far_part_takes_every_of_th_caster() {
        let first: Vec<_> = (0..5)
            .filter(|i| FarPart::Slice { k: 0, of: 2 }.has(*i))
            .collect();
        let second: Vec<_> = (0..5)
            .filter(|i| FarPart::Slice { k: 1, of: 2 }.has(*i))
            .collect();
        assert_eq!((first, second), (vec![0, 2, 4], vec![1, 3]));
        let third: Vec<_> = (0..9)
            .filter(|i| FarPart::Slice { k: 2, of: 4 }.has(*i))
            .collect();
        assert_eq!(third, vec![2, 6]);
        assert!(FarPart::All.clears() && FarPart::Slice { k: 0, of: 4 }.clears());
        assert!(!FarPart::Slice { k: 1, of: 2 }.clears());
    }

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
