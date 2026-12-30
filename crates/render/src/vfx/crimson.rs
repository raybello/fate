//! crimson-slash-hit (FATE-130): the Storm Host strike.
//!
//! Ported from the 00GameDevs VFX Library's `runtime/crimsonSlashHit.js`.
//! The seven draws (shaders, geometry, starting uniforms) come from
//! `tools/vfx-port` like the other effects; this module ports, by hand, the
//! two parts of the library runtime they need: the procedural atlas
//! (`getSharedRelinkHitAtlas`) and the per-layer timeline (`evaluate`), which
//! sets each draw's visibility, progress and scale uniforms.
//!
//! The library's hit schedule, hitboxes, pools, cancel, seek, callbacks and
//! its own selective-glow pass are not ported: Fate's game owns hits, the
//! manager owns pools, and bloom is Fate's.
//!
//! ```text
//! 00GameDevs exported assets — original code only
//! The MIT License
//! Copyright (c) 2026 00GameDevs (@00vchannel)
//!
//! Third-party dependency: Three.js. The MIT License
//! Copyright © 2010-2026 three.js authors
//!
//! Permission is hereby granted, free of charge, to any person obtaining a
//! copy of this software and associated documentation files (the
//! "Software"), to deal in the Software without restriction, including
//! without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to permit
//! persons to whom the Software is furnished to do so, subject to the
//! following conditions:
//!
//! The above copyright notice and this permission notice shall be included
//! in all copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
//! OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
//! MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN
//! NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
//! DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
//! OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE
//! USE OR OTHER DEALINGS IN THE SOFTWARE.
//! ```

use crate::TextureData;
use glam::Vec3;

/// The library id.
pub const ID: &str = "crimson-slash-hit";

/// The texture uniform the atlas binds to.
pub const ATLAS_UNIFORM: &str = "uAtlas";

/// The library's default cut length and impact radius (the dumped geometry
/// is built at these, so both scales are 1).
const BASE_CUT_LENGTH: f32 = 4.4;
const BASE_IMPACT_RADIUS: f32 = 1.55;

/// The three broken shock-sickles: (start spin, spin delta), radians.
const ARC_SPIN: [(f32, f32); 3] = [(0.1, 2.45), (2.35, -2.25), (-1.7, 2.1)];

fn hash2d(ix: i32, iy: i32, seed: i32) -> f64 {
    let mut n = (ix.wrapping_mul(374_761_393))
        .wrapping_add(iy.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_442_695_041)) as u32;
    n ^= n >> 13;
    n = n.wrapping_mul(1_274_126_177);
    f64::from(n ^ (n >> 16)) / 4_294_967_296.0
}

fn tile_noise(u: f64, v: f64, px: i32, py: i32, seed: i32) -> f64 {
    let x = ((u % 1.0) + 1.0) % 1.0 * f64::from(px);
    let y = ((v % 1.0) + 1.0) % 1.0 * f64::from(py);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let (x0, y0) = (x0 as i32, y0 as i32);
    let (x1, y1) = ((x0 + 1) % px, (y0 + 1) % py);
    let n00 = hash2d(x0 % px, y0 % py, seed);
    let n10 = hash2d(x1, y0 % py, seed);
    let n01 = hash2d(x0 % px, y1, seed);
    let n11 = hash2d(x1, y1, seed);
    (n00 * (1.0 - sx) + n10 * sx) * (1.0 - sy) + (n01 * (1.0 - sx) + n11 * sx) * sy
}

/// The library's 256 × 128 procedural atlas: bristle, splash, wash and
/// smoke noise in R, G, B and A (linear data, repeat-wrapped, mipmapped).
pub fn atlas() -> &'static TextureData {
    ATLAS.get_or_init(|| {
        let (w, h) = ATLAS_SIZE;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for py in 0..h {
            atlas_row(py, &mut rgba);
        }
        atlas_of(rgba)
    })
}

static ATLAS: std::sync::OnceLock<TextureData> = std::sync::OnceLock::new();
const ATLAS_SIZE: (u32, u32) = (256, 128);

fn atlas_of(rgba: Vec<u8>) -> TextureData {
    TextureData {
        width: ATLAS_SIZE.0,
        height: ATLAS_SIZE.1,
        rgba,
        srgb: false,
    }
}

/// Makes [`atlas`] ahead of its first use, a row at a time until `over`
/// (FATE-65: it took 6 ms of a frame on the web); true once it is made.
pub fn prepare_atlas(over: impl Fn() -> bool) -> bool {
    static ROWS: std::sync::Mutex<(u32, Vec<u8>)> = std::sync::Mutex::new((0, Vec::new()));
    if ATLAS.get().is_some() {
        return true;
    }
    let mut rows = ROWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (w, h) = ATLAS_SIZE;
    rows.1.resize((w * h * 4) as usize, 0);
    while rows.0 < h {
        let py = rows.0;
        atlas_row(py, &mut rows.1);
        rows.0 += 1;
        if over() {
            return false;
        }
    }
    let _ = ATLAS.set(atlas_of(std::mem::take(&mut rows.1)));
    true
}

/// Row `py` of the atlas, into its place in `rgba`.
fn atlas_row(py: u32, rgba: &mut [u8]) {
    let (w, h) = ATLAS_SIZE;
    let q = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    let v = f64::from(py) / f64::from(h);
    for px in 0..w {
        let u = f64::from(px) / f64::from(w);
        let w1 = tile_noise(u, v, 4, 6, 11) - 0.5;
        let w2 = tile_noise(u + 0.37, v + 0.19, 8, 10, 23) - 0.5;
        let wu = u + w1 * 0.11 + w2 * 0.05;
        let wv = v + w2 * 0.08;
        let bristle = 0.52 * tile_noise(wu, v, 3, 14, 31)
            + 0.34 * tile_noise(u + w2 * 0.04, v, 6, 28, 47)
            + 0.14 * tile_noise(u, v, 10, 36, 59);
        let splash = 0.56 * tile_noise(wu, wv, 5, 10, 71)
            + 0.3 * tile_noise(u - w1 * 0.1, v + w2 * 0.08, 10, 20, 83)
            + 0.14 * tile_noise(u, v, 16, 28, 97);
        let wash = 0.52 * tile_noise(wu, wv, 4, 8, 107)
            + 0.32 * tile_noise(u + w2 * 0.09, v - w1 * 0.07, 8, 16, 127)
            + 0.16 * tile_noise(u, v, 14, 24, 139);
        let smoke = 0.56 * tile_noise(u + w1 * 0.12, v + w2 * 0.12, 4, 4, 151)
            + 0.3 * tile_noise(wu, wv, 8, 8, 173)
            + 0.14 * tile_noise(u - w2 * 0.06, v + w1 * 0.06, 14, 14, 199);
        let i = ((py * w + px) * 4) as usize;
        rgba[i] = q(bristle);
        rgba[i + 1] = q(splash);
        rgba[i + 2] = q(wash);
        rgba[i + 3] = q(smoke);
    }
}

fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp01((x - e0) / (e1 - e0).max(1e-6));
    t * t * (3.0 - 2.0 * t)
}

/// Eases out: `1 − (1 − p)^k`.
fn ease(p: f32, k: f32) -> f32 {
    1.0 - (1.0 - p).powf(k)
}

/// One draw's state at a time: whether it draws, the uniforms the timeline
/// sets, and a scale on its object (the ground bounce grows).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawState {
    /// Draws this frame.
    pub visible: bool,
    /// Uniform overrides (name, values).
    pub uniforms: Vec<(&'static str, Vec<f32>)>,
    /// Object scale, multiplied after its matrix.
    pub scale: Vec3,
}

/// The effect's layered timeline, from the library defaults: 0.9 s, the hit
/// at 0, cut length 4.4 and impact radius 1.55.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Timeline {
    /// Total length, s.
    pub duration: f32,
    /// When the blade connects, s.
    pub hit_time: f32,
    /// `cutLength / 4.4`.
    pub cut_scale: f32,
    /// `impactRadius / 1.55`.
    pub rad_scale: f32,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            duration: 0.9,
            hit_time: 0.0,
            cut_scale: 4.4 / BASE_CUT_LENGTH,
            rad_scale: 1.55 / BASE_IMPACT_RADIUS,
        }
    }
}

impl Timeline {
    /// Draw `name`'s state at effect time `t` (the library's `evaluate`).
    pub fn evaluate(&self, name: &str, t: f32) -> DrawState {
        let t = t.clamp(0.0, self.duration);
        let active_dur = (self.duration - self.hit_time).max(0.35);
        let after = t - self.hit_time;
        let active = after >= -1e-5 && t < self.duration - 1e-4;
        let mut s = DrawState {
            visible: false,
            uniforms: Vec::new(),
            scale: Vec3::ONE,
        };
        if !active {
            return s;
        }
        let (cx, rs) = (self.cut_scale, self.rad_scale);
        let ah = after.max(0.0);
        let on = |dur: f32| ah <= dur;
        let b = |x: bool| f32::from(u8::from(x));
        let mut set = |n: &'static str, v: Vec<f32>| s.uniforms.push((n, v));
        let visible = match name {
            "batchGroundBounce" => {
                let dur = 0.42f32.min(active_dur * 0.48);
                let gp = clamp01(ah / dur);
                let g = (0.86 + 0.26 * gp) * (0.68 + 0.32 * rs);
                s.scale = Vec3::new(g * (0.76 + 0.24 * cx), 1.0, g);
                set("uProgress", vec![gp]);
                on(dur)
            }
            "batchBackAtmosphere" => {
                let smoke_dur = 0.76f32.min(active_dur * 0.86);
                let smoke = ah >= 0.008 && on(smoke_dur);
                let wash_dur = 0.38f32.min(active_dur * 0.44);
                let wash = on(wash_dur);
                let smp = clamp01((ah - 0.008) / (smoke_dur - 0.008).max(0.05));
                let se = 0.74 + 0.6 * ease(smp, 1.9);
                let wp = clamp01(ah / wash_dur);
                set("uVis2", vec![b(smoke), b(wash)]);
                set("uTime", vec![ah]);
                set("uScale0", vec![se * (0.72 + 0.28 * cx), se * rs, se * rs]);
                set(
                    "uScale1",
                    vec![
                        (0.88 + 0.26 * wp) * cx,
                        (0.94 + 0.24 * wp) * rs,
                        (0.94 + 0.24 * wp) * rs,
                    ],
                );
                set("uProg2", vec![smp, wp]);
                smoke || wash
            }
            "batchMidSplashInk" => {
                let ring_dur = 0.21f32.min(active_dur * 0.25);
                let splash_dur = 0.46f32.min(active_dur * 0.52);
                let ink_dur = 0.5f32.min(active_dur * 0.58);
                let (rp, plp, ip) = (
                    clamp01(ah / ring_dur),
                    clamp01(ah / splash_dur),
                    clamp01(ah / ink_dur),
                );
                let re = (0.5 + 1.06 * ease(rp, 2.4)) * rs;
                let pe = 0.72 + 0.54 * ease(plp, 2.3);
                let ie = 0.74 + 0.52 * ease(ip, 2.2);
                let lat = 0.65 + 0.35 * cx;
                set(
                    "uVis3",
                    vec![b(on(ring_dur)), b(on(splash_dur)), b(on(ink_dur))],
                );
                set("uTime", vec![ah]);
                set("uScale0", vec![re, re, re]);
                set("uScale1", vec![pe * lat, pe * rs, pe * rs]);
                set("uScale2", vec![ie * lat, ie * rs, ie * rs]);
                set("uProg3", vec![rp, plp, ip]);
                on(ring_dur) || on(splash_dur) || on(ink_dur)
            }
            "batchRotatingArcs" => {
                let dur = 0.56f32.min(active_dur * 0.64);
                let ap = clamp01(ah / dur);
                let e = ease(ap, 2.0);
                set("uArcScale", vec![(0.7 + 0.74 * e) * rs]);
                set(
                    "uArcSpin",
                    ARC_SPIN.iter().map(|(a, d)| a + d * e).collect(),
                );
                set("uProgress", vec![ap]);
                set("uTime", vec![ah]);
                on(dur)
            }
            "batchHeroCutCrackle" => {
                let fis_dur = 0.42f32.min(active_dur * 0.48);
                let cross_dur = 0.165f32.min(active_dur * 0.2);
                let crack_dur = 0.28f32.min(active_dur * 0.32);
                let (fp, xp, kp) = (
                    clamp01(ah / fis_dur),
                    clamp01(ah / cross_dur),
                    clamp01(ah / crack_dur),
                );
                let fsy = (1.04 - 0.32 * smoothstep(0.18, 1.0, fp)) * rs;
                let xsy = (1.06 - 0.54 * xp) * rs;
                set(
                    "uVis3",
                    vec![b(on(fis_dur)), b(on(cross_dur)), b(on(crack_dur))],
                );
                set("uTime", vec![ah]);
                set(
                    "uScale0",
                    vec![(0.92 + 0.28 * ease(fp, 2.4)) * cx, fsy, fsy],
                );
                set(
                    "uScale1",
                    vec![(0.94 + 0.32 * xp) * (0.6 + 0.4 * cx), xsy, xsy],
                );
                set("uScale2", vec![(0.88 + 0.32 * kp) * cx, rs, rs]);
                set("uProg3", vec![fp, xp, kp]);
                on(fis_dur) || on(cross_dur) || on(crack_dur)
            }
            "batchGpuParticles" => {
                set("uAfterHit", vec![ah]);
                set("uRadScale", vec![rs]);
                set("uLayerVis", vec![1.0; 4]);
                true
            }
            "batchFrontCoreSpikes" => {
                let star_dur = 0.175f32.min(active_dur * 0.22);
                let core_dur = 0.095f32.min(active_dur * 0.12);
                let sp = clamp01(ah / star_dur);
                let cp = clamp01(ah / core_dur);
                let thrust = (0.94 + 0.36 * ease(sp, 2.2)) * rs;
                let pinch = (1.0 - sp * 0.54).max(0.2);
                let c =
                    (0.94 + 0.14 * (cp * std::f32::consts::PI * 0.72).sin() - 0.56 * cp * cp) * rs;
                set("uVis2", vec![b(on(star_dur)), b(on(core_dur))]);
                set(
                    "uScale0",
                    vec![thrust * (0.65 + 0.35 * cx), thrust * pinch, thrust * pinch],
                );
                set("uScale1", vec![c * (0.82 + 0.18 * cx), c, c]);
                set("uProg2", vec![sp, cp]);
                on(star_dur) || on(core_dur)
            }
            _ => true,
        };
        s.visible = visible;
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_matches_the_library() {
        // Texels of the library's `getSharedRelinkHitAtlas` (three r187,
        // Node 25), RGBA at (0, 0), (100, 50) and (255, 127).
        let a = atlas();
        let px = |x: u32, y: u32| {
            let i = ((y * 256 + x) * 4) as usize;
            [a.rgba[i], a.rgba[i + 1], a.rgba[i + 2], a.rgba[i + 3]]
        };
        assert_eq!((a.width, a.height), (256, 128));
        assert_eq!(px(0, 0), ATLAS_PROBES[0]);
        assert_eq!(px(100, 50), ATLAS_PROBES[1]);
        assert_eq!(px(255, 127), ATLAS_PROBES[2]);
    }

    const ATLAS_PROBES: [[u8; 4]; 3] = [
        [106, 130, 127, 189],
        [158, 120, 150, 76],
        [104, 142, 129, 189],
    ];

    fn get(s: &DrawState, n: &str) -> Vec<f32> {
        s.uniforms
            .iter()
            .find(|(k, _)| *k == n)
            .map(|(_, v)| v.clone())
            .unwrap()
    }

    fn close(a: &[f32], b: &[f32]) {
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() < 1e-4, "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn uniforms_match_the_library() {
        // The library's values at t = 0.1 s and 0.3 s (stepped at 1/120 s).
        let tl = Timeline::default();
        let s = tl.evaluate("batchRotatingArcs", 0.1);
        close(&get(&s, "uArcSpin"), &[0.896_875, 1.618_176, -1.016_964]);
        close(&get(&s, "uArcScale"), &[0.940_688_8]);
        let s = tl.evaluate("batchBackAtmosphere", 0.1);
        close(&get(&s, "uScale0"), &[0.871_757_5; 3]);
        close(&get(&s, "uProg2"), &[0.122_340_4, 0.263_157_9]);
        let s = tl.evaluate("batchHeroCutCrackle", 0.1);
        close(
            &get(&s, "uScale0"),
            &[1.054_212_7, 1.035_408_9, 1.035_408_9],
        );
        close(
            &get(&s, "uScale1"),
            &[1.133_939_4, 0.732_727_3, 0.732_727_3],
        );
        let s = tl.evaluate("batchFrontCoreSpikes", 0.1);
        close(&get(&s, "uVis2"), &[1.0, 0.0]);
        close(
            &get(&s, "uScale0"),
            &[1.244_184_7, 0.860_264_8, 0.860_264_8],
        );
        let s = tl.evaluate("batchMidSplashInk", 0.3);
        close(&get(&s, "uVis3"), &[0.0, 1.0, 1.0]);
        close(&get(&s, "uScale1"), &[1.212_408_8; 3]);
        close(&get(&s, "uScale2"), &[1.190_731_6; 3]);
        assert!(!tl.evaluate("batchFrontCoreSpikes", 0.3).visible);
    }

    #[test]
    fn layers_follow_the_library_windows() {
        let tl = Timeline::default();
        // The white-hot core is gone by 0.095 s, the star by 0.175 s.
        assert!(tl.evaluate("batchFrontCoreSpikes", 0.05).visible);
        assert!(!tl.evaluate("batchFrontCoreSpikes", 0.2).visible);
        // Smoke lingers to 0.76 s; nothing draws at the end.
        assert!(tl.evaluate("batchBackAtmosphere", 0.7).visible);
        assert!(!tl.evaluate("batchBackAtmosphere", 0.9).visible);
        assert!(!tl.evaluate("batchGpuParticles", 0.9).visible);
    }
}
