//! The orbit view's aim rig data (FATE-158 orbit pitch): `data/orbit_camera.ron`.
//! The client's camera (`fate_render::camera::rig_pose`) turns it into a
//! camera; it lives here, beside the other visual tables, so the docs
//! generator can draw its curves.

use serde::Deserialize;

/// `data/orbit_camera.ron`, embedded.
pub const ORBIT_RIG_RON: &str = include_str!("../../../data/orbit_camera.ron");

/// One key of the orbit rig's curves (`data/orbit_camera.ron`, FATE-158):
/// at look pitch `pitch_deg`, the boom from the pivot to the eye, the
/// pivot's height above the vehicle's top and how far the pivot slides
/// toward the vehicle's far end along the view's heading.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RigKey {
    /// Look pitch above the horizon, degrees (negative looks down).
    pub pitch_deg: f32,
    /// Boom length, pivot to eye, m (at the reference zoom).
    pub boom_m: f32,
    /// Pivot height above the vehicle's highest point, m.
    pub pivot_up_m: f32,
    /// Pivot slide along the heading, as a share of the vehicle's extent
    /// that way from its root (0 = over the root, 1 = over its far end).
    pub pivot_ahead: f32,
    /// How far the eye has moved to the low pose behind the vehicle,
    /// 0..1 (looking up: the vehicle stays in the bottom of the frame).
    #[serde(default)]
    pub low: f32,
    /// In the low pose, how far below the screen centre the vehicle's
    /// highest point sits, degrees (16° to 30° is the bottom quarter of a
    /// 60° view; past 30° it leaves the frame).
    #[serde(default)]
    pub frame_deg: f32,
    /// In the low pose, the eye's height below the vehicle's top, m.
    #[serde(default)]
    pub eye_drop_m: f32,
}

/// A host's change to the rig (`OrbitRig::hosts`): a longer boom or a
/// higher pivot for a vehicle or machine that needs it.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RigHost {
    /// Boom length multiplier.
    #[serde(default = "one")]
    pub boom_scale: f32,
    /// Added pivot height, m.
    #[serde(default)]
    pub pivot_up_m: f32,
}

fn one() -> f32 {
    1.0
}

impl Default for RigHost {
    fn default() -> Self {
        Self {
            boom_scale: 1.0,
            pivot_up_m: 0.0,
        }
    }
}

/// How the own vehicle fades where it would hide what is aimed at.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeeThroughDef {
    /// Radius of the circle round the reticle, as a share of the screen
    /// height.
    pub reticle_radius: f32,
    /// Radius of the circle round the locked target, share of the height.
    pub target_radius: f32,
    /// Share of the vehicle's pixels removed at a circle's centre, 0..1.
    pub strength: f32,
    /// Seconds to fade in fully, and back out.
    pub fade_in_s: f32,
    /// Seconds to come back fully opaque.
    pub fade_out_s: f32,
}

/// The orbit view's aim rig (FATE-158, `data/orbit_camera.ron`): the
/// player turns the line of fire itself, from `min_pitch_deg` below the
/// horizon to `max_pitch_deg` above it, and the camera moves round the
/// screen-centre reticle, AAA third-person style. It hangs on a boom
/// from a pivot above the vehicle's top, shoulder `shoulder_m` to the
/// right; the boom, the pivot's height and its slide along the heading
/// follow the pitch through monotone cubic curves through `keys`. Looking
/// down, the pivot slides out over the vehicle's far end so the line of
/// fire passes over it and reaches the ground just past it; looking up,
/// the boom swings under toward the ground behind and shortens to stay
/// `ground_clear_m` above the ground and `body_clear_m` off the vehicle.
/// `OrbitCamera::distance` (scroll) scales the boom by distance /
/// `zoom_ref_m`, between `zoom_min` and `zoom_max`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrbitRig {
    /// Format version (1).
    pub version: u32,
    /// Lowest look pitch, degrees (negative: below the horizon).
    pub min_pitch_deg: f32,
    /// Highest look pitch, degrees (90: straight up).
    pub max_pitch_deg: f32,
    /// Look pitch the view starts at when switched to, degrees.
    pub start_pitch_deg: f32,
    /// Pivot offset to the view's right, m.
    pub shoulder_m: f32,
    /// Least eye height above the ground under it, m.
    pub ground_clear_m: f32,
    /// Least gap between the boom (and the line of fire) and the vehicle, m.
    pub body_clear_m: f32,
    /// How softly the pivot's slide meets the least slide that clears the
    /// vehicle, m (a smooth maximum, no kink).
    pub slide_soft_m: f32,
    /// The zoom distance at which the boom is the curve's, m.
    pub zoom_ref_m: f32,
    /// Least and greatest boom multiplier from the zoom.
    pub zoom_min: f32,
    /// Greatest boom multiplier from the zoom.
    pub zoom_max: f32,
    /// The curves' keys, by rising pitch.
    pub keys: Vec<RigKey>,
    /// Per host (`possess.*` or `vehicle.*` id): changes to the rig.
    pub hosts: std::collections::BTreeMap<String, RigHost>,
    /// The own vehicle's fade round the reticle and the target.
    pub see_through: SeeThroughDef,
}

/// The monotone cubic (Fritsch–Butland) through `(xs, ys)` at `x`,
/// constant past the ends: smooth, and never overshoots a key.
pub fn monotone(xs: &[f32], ys: &[f32], x: f32) -> f32 {
    let n = xs.len().min(ys.len());
    match n {
        0 => return 0.0,
        1 => return ys[0],
        _ => {}
    }
    if x <= xs[0] {
        return ys[0];
    }
    if x >= xs[n - 1] {
        return ys[n - 1];
    }
    let sec = |k: usize| (ys[k + 1] - ys[k]) / (xs[k + 1] - xs[k]).max(1e-6);
    let tangent = |k: usize| -> f32 {
        if k == 0 {
            return sec(0);
        }
        if k == n - 1 {
            return sec(n - 2);
        }
        let (a, b) = (sec(k - 1), sec(k));
        if a * b <= 0.0 {
            return 0.0;
        }
        let (h0, h1) = (xs[k] - xs[k - 1], xs[k + 1] - xs[k]);
        let (w1, w2) = (2.0 * h1 + h0, h1 + 2.0 * h0);
        (w1 + w2) / (w1 / a + w2 / b)
    };
    let i = (0..n - 1).find(|&k| x < xs[k + 1]).unwrap_or(n - 2);
    let h = xs[i + 1] - xs[i];
    let t = (x - xs[i]) / h;
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * ys[i]
        + (t3 - 2.0 * t2 + t) * h * tangent(i)
        + (-2.0 * t3 + 3.0 * t2) * ys[i + 1]
        + (t3 - t2) * h * tangent(i + 1)
}

impl OrbitRig {
    /// Parses and checks `data/orbit_camera.ron`.
    pub fn parse(src: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(src).map_err(|e| format!("data/orbit_camera.ron: {e}"))?;
        r.validate()?;
        Ok(r)
    }

    /// The compiled-in rig.
    pub fn builtin() -> &'static Self {
        static R: std::sync::OnceLock<OrbitRig> = std::sync::OnceLock::new();
        R.get_or_init(|| Self::parse(ORBIT_RIG_RON).expect("data/orbit_camera.ron is valid"))
    }

    /// The look pitch for an orbit's `pitch` (radians above the horizon,
    /// inside the rig's range). The orbit's pitch raises the eye, so the
    /// view looks down by as much: dragging works as in the free orbit.
    pub fn look_pitch(&self, orbit_pitch: f32) -> f32 {
        (-orbit_pitch).clamp(
            self.min_pitch_deg.to_radians(),
            self.max_pitch_deg.to_radians(),
        )
    }

    /// The orbit pitch range that [`Self::look_pitch`] keeps: `(lo, hi)`.
    pub fn orbit_pitch_range(&self) -> (f32, f32) {
        (
            -self.max_pitch_deg.to_radians(),
            -self.min_pitch_deg.to_radians(),
        )
    }

    /// The curves at look pitch `deg`: (boom m, pivot up m, pivot ahead).
    pub fn sample(&self, deg: f32) -> (f32, f32, f32) {
        let xs: Vec<f32> = self.keys.iter().map(|k| k.pitch_deg).collect();
        let pick = |f: fn(&RigKey) -> f32| {
            let ys: Vec<f32> = self.keys.iter().map(f).collect();
            monotone(&xs, &ys, deg)
        };
        (
            pick(|k| k.boom_m),
            pick(|k| k.pivot_up_m),
            pick(|k| k.pivot_ahead),
        )
    }

    /// The low pose's curves at look pitch `deg`: (weight 0..1, frame
    /// angle degrees, eye drop m).
    pub fn sample_low(&self, deg: f32) -> (f32, f32, f32) {
        let xs: Vec<f32> = self.keys.iter().map(|k| k.pitch_deg).collect();
        let pick = |f: fn(&RigKey) -> f32| {
            let ys: Vec<f32> = self.keys.iter().map(f).collect();
            monotone(&xs, &ys, deg)
        };
        (
            pick(|k| k.low).clamp(0.0, 1.0),
            pick(|k| k.frame_deg),
            pick(|k| k.eye_drop_m),
        )
    }

    /// Checks the rig: a non-empty pitch range inside ±90°, keys rising
    /// in pitch and covering it, non-negative lengths.
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("orbit rig version {} (want 1)", self.version));
        }
        if !(self.min_pitch_deg < self.max_pitch_deg
            && self.min_pitch_deg >= -90.0
            && self.max_pitch_deg <= 90.0)
        {
            return Err("orbit rig pitch range must rise inside ±90°".into());
        }
        if self.keys.len() < 2
            || self
                .keys
                .windows(2)
                .any(|w| w[0].pitch_deg >= w[1].pitch_deg)
        {
            return Err("orbit rig keys must rise in pitch (two or more)".into());
        }
        let (first, last) = (
            self.keys[0].pitch_deg,
            self.keys[self.keys.len() - 1].pitch_deg,
        );
        if first > self.min_pitch_deg || last < self.max_pitch_deg {
            return Err("orbit rig keys must cover its pitch range".into());
        }
        if self
            .keys
            .iter()
            .any(|k| k.boom_m < 0.0 || k.pivot_up_m <= self.body_clear_m)
        {
            return Err("orbit rig booms must be ≥ 0 and pivots above body_clear_m".into());
        }
        if self
            .keys
            .iter()
            .any(|k| !(0.0..=1.0).contains(&k.low) || !(0.0..=80.0).contains(&k.frame_deg))
        {
            return Err("orbit rig low weights must be in 0..1 and frame angles in 0..80°".into());
        }
        if !(0.0..=1.0).contains(&self.see_through.strength) {
            return Err("orbit rig see-through strength must be in 0..1".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_rig_checks_and_looks_straight_up() {
        let r = OrbitRig::builtin();
        assert_eq!(r.max_pitch_deg, 90.0);
        assert!(r.min_pitch_deg < -45.0);
        // The orbit's pitch is the look pitch turned over.
        let (lo, hi) = r.orbit_pitch_range();
        assert!((r.look_pitch(lo) - r.max_pitch_deg.to_radians()).abs() < 1e-6);
        assert!((r.look_pitch(hi) - r.min_pitch_deg.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn the_curves_pass_through_their_keys_and_never_overshoot() {
        let r = OrbitRig::builtin();
        for k in &r.keys {
            let (b, u, a) = r.sample(k.pitch_deg);
            assert!((b - k.boom_m).abs() < 1e-4 && (u - k.pivot_up_m).abs() < 1e-4);
            assert!((a - k.pivot_ahead).abs() < 1e-4);
        }
        for w in r.keys.windows(2) {
            for i in 1..20 {
                let p = w[0].pitch_deg + (w[1].pitch_deg - w[0].pitch_deg) * i as f32 / 20.0;
                let (b, ..) = r.sample(p);
                let (lo, hi) = (w[0].boom_m.min(w[1].boom_m), w[0].boom_m.max(w[1].boom_m));
                assert!(
                    b >= lo - 1e-4 && b <= hi + 1e-4,
                    "{p}°: {b} outside {lo}..{hi}"
                );
            }
        }
    }

    #[test]
    fn a_rig_that_misses_its_range_is_refused() {
        let mut r = OrbitRig::builtin().clone();
        r.keys.pop();
        assert!(r.validate().is_err());
        let mut r = OrbitRig::builtin().clone();
        r.max_pitch_deg = 95.0;
        assert!(r.validate().is_err());
    }
}
