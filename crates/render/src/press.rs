//! Foliage pressed by vehicles (FATE-128 motion): grass and bushes bend
//! under and around wheels and bodies, then stand back up. The game hands
//! the renderer this frame's circles ([`Renderer::press_foliage`]); the
//! renderer remembers where they were every `sample_s`, so the trail behind
//! a vehicle stays pressed and fades over `recover_s`, and sends the nearest
//! [`MAX_PRESS`] to the lit shader (`press_offset` in `wind.wgsl`).
//! Cosmetic only: nothing here reaches the simulation.
//!
//! [`Renderer::press_foliage`]: crate::Renderer::press_foliage

use glam::{Vec2, Vec3};
use serde::Deserialize;

/// Most circles the shader reads.
pub const MAX_PRESS: usize = 48;

/// Most remembered circles kept (older ones go first).
const MAX_HISTORY: usize = 512;

/// One circle pressing the foliage, in the frame's local coordinates.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Presser {
    /// Centre on the ground.
    pub pos: Vec3,
    /// Radius, m.
    pub radius: f32,
    /// Remembered behind a moving vehicle (wheels); `false` presses only
    /// while it is there (the body, which rides over what its wheels
    /// already pressed).
    pub trail: bool,
}

/// `data/motion.ron`'s `press`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PressParams {
    /// A wheel presses a circle of its rolling radius times this.
    pub wheel_scale: f32,
    /// The body presses a circle of half its track times this.
    pub body_scale: f32,
    /// How often each circle is remembered, s.
    pub sample_s: f32,
    /// How long a remembered circle takes to fade, s.
    pub recover_s: f32,
    /// Only circles this close to the camera count, m.
    pub reach_m: f32,
    /// How far a fully pressed vertex at height h goes down, times h.
    pub flatten: f32,
    /// How far it goes out from the circle's centre, times h.
    pub push: f32,
    /// Vertices above this are not pressed, m.
    pub max_height_m: f32,
}

/// The whole of `data/motion.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionParams {
    /// File format version.
    pub version: u32,
    /// Foliage pressed by vehicles.
    pub press: PressParams,
    /// Dust and mud behind wheels.
    pub trails: crate::trails::TrailParams,
}

/// `data/motion.ron`, compiled in.
pub const MOTION_RON: &str = include_str!("../../../data/motion.ron");

impl MotionParams {
    /// Parses and validates a motion file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: MotionParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        let s = &p.press;
        if s.sample_s <= 0.0 || s.recover_s <= 0.0 || s.reach_m <= 0.0 || s.max_height_m <= 0.0 {
            return Err(
                "press: sample_s, recover_s, reach_m and max_height_m must be positive".into(),
            );
        }
        if s.wheel_scale < 0.0 || s.body_scale < 0.0 || s.flatten < 0.0 || s.push < 0.0 {
            return Err("press: scales must not be negative".into());
        }
        if s.flatten > 1.0 {
            return Err("press: flatten above 1 would push plants into the ground".into());
        }
        p.trails.validate()?;
        Ok(p)
    }

    /// The compiled-in table.
    pub fn builtin() -> &'static MotionParams {
        static T: std::sync::OnceLock<MotionParams> = std::sync::OnceLock::new();
        T.get_or_init(|| MotionParams::parse(MOTION_RON).expect("data/motion.ron is valid"))
    }
}

/// The renderer's pressed foliage: this frame's circles and the remembered
/// ones.
#[derive(Clone, Debug, Default)]
pub(crate) struct PressState {
    /// Off: nothing reaches the shader (captures and frame-time A/B).
    pub off: bool,
    live: Vec<Presser>,
    /// (circle, renderer time it was remembered).
    history: std::collections::VecDeque<(Presser, f32)>,
    last_sample: Option<f32>,
}

/// The shader's view: [`MAX_PRESS`] circles of (x, z, radius, strength),
/// the box around them (min x, min z, max x, max z; empty when none) and
/// (flatten, push, max height, count).
pub(crate) struct PressRaw {
    pub circles: [[f32; 4]; MAX_PRESS],
    pub bounds: [f32; 4],
    pub params: [f32; 4],
}

impl PressState {
    /// This frame's circles, at renderer time `time`.
    pub fn set(&mut self, circles: &[Presser], time: f32) {
        let p = &MotionParams::builtin().press;
        self.live.clear();
        self.live.extend_from_slice(circles);
        if self
            .last_sample
            .is_none_or(|t| time - t >= p.sample_s || time < t)
        {
            self.last_sample = Some(time);
            let recent = self.history.len().saturating_sub(4 * circles.len().max(1));
            for c in circles.iter().filter(|c| c.trail) {
                // A wheel that has not moved refreshes where it was instead
                // of stacking copies, which would crowd the trail out of the
                // shader's slots.
                let same = self
                    .history
                    .range_mut(recent..)
                    .rev()
                    .find(|(h, _)| (h.pos - c.pos).length() < 0.3 * c.radius.max(h.radius));
                match same {
                    Some(h) => h.1 = time,
                    None => self.history.push_back((*c, time)),
                }
            }
        }
        while self
            .history
            .front()
            .is_some_and(|(_, t)| time - *t > p.recover_s || *t > time)
            || self.history.len() > MAX_HISTORY
        {
            self.history.pop_front();
        }
    }

    /// The nearest circles to `eye` for the shader at renderer time `time`.
    pub fn raw(&self, eye: Vec3, time: f32) -> PressRaw {
        let p = &MotionParams::builtin().press;
        let flat = |v: Vec3| Vec2::new(v.x, v.z);
        let e = flat(eye);
        let mut all: Vec<(f32, Presser, f32)> = self
            .live
            .iter()
            .map(|c| (1.0, *c))
            .chain(
                self.history
                    .iter()
                    // The newest copies sit where the live circles are.
                    .filter(|(_, t)| time - t >= 0.5 * p.sample_s)
                    .map(|(c, t)| (1.0 - (time - t) / p.recover_s, *c)),
            )
            .filter(|(s, c)| {
                !self.off && *s > 0.0 && (flat(c.pos) - e).length() < p.reach_m + c.radius
            })
            .map(|(s, c)| ((flat(c.pos) - e).length_squared(), c, s))
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut circles = [[0.0; 4]; MAX_PRESS];
        let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        let n = all.len().min(MAX_PRESS);
        for (slot, (_, c, s)) in circles.iter_mut().zip(&all) {
            // A smooth fade: plants stand up quickly at first, then settle.
            let s = s * s * (3.0 - 2.0 * s);
            *slot = [c.pos.x, c.pos.z, c.radius, s];
            lo = lo.min(flat(c.pos) - Vec2::splat(c.radius + p.max_height_m));
            hi = hi.max(flat(c.pos) + Vec2::splat(c.radius + p.max_height_m));
        }
        let bounds = if n == 0 {
            [1.0, 1.0, -1.0, -1.0]
        } else {
            [lo.x, lo.y, hi.x, hi.y]
        };
        PressRaw {
            circles,
            bounds,
            params: [p.flatten, p.push, p.max_height_m, n as f32],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, z: f32) -> Presser {
        Presser {
            pos: Vec3::new(x, 0.0, z),
            radius: 0.5,
            trail: true,
        }
    }

    #[test]
    fn builtin_parses() {
        assert!(MotionParams::builtin().press.recover_s > 0.0);
    }

    #[test]
    fn nothing_pressed_is_an_empty_box() {
        let s = PressState::default();
        let r = s.raw(Vec3::ZERO, 0.0);
        assert_eq!(r.params[3], 0.0);
        assert!(r.bounds[0] > r.bounds[2]);
    }

    #[test]
    fn a_trail_fades_behind_a_moving_circle() {
        let p = &MotionParams::builtin().press;
        let mut s = PressState::default();
        let mut t = 0.0;
        for k in 0..60 {
            s.set(&[at(k as f32 * 0.2, 0.0)], t);
            t += 1.0 / 60.0;
        }
        let r = s.raw(Vec3::ZERO, t);
        let n = r.params[3] as usize;
        assert!(n > 2, "{n}");
        // The live circle is at full strength; older ones less, none gone
        // past recover_s.
        let live = r.circles[..n]
            .iter()
            .find(|c| (c[0] - 59.0 * 0.2).abs() < 1e-4);
        assert_eq!(live.map(|c| c[3]), Some(1.0));
        assert!(r.circles[..n].iter().all(|c| c[3] > 0.0 && c[3] <= 1.0));
        // Stopped pressing: everything is gone after recover_s.
        s.set(&[], t + p.recover_s + 0.1);
        assert_eq!(s.raw(Vec3::ZERO, t + p.recover_s + 0.1).params[3], 0.0);
    }

    #[test]
    fn a_parked_wheel_does_not_stack_copies() {
        let mut s = PressState::default();
        let mut t = 0.0;
        for _ in 0..600 {
            s.set(&[at(3.0, 0.0), at(4.0, 2.0)], t);
            t += 1.0 / 60.0;
        }
        assert_eq!(s.history.len(), 2);
        assert!(s.history.iter().all(|(_, h)| t - h < 0.5));
    }

    #[test]
    fn the_nearest_circles_win_and_far_ones_are_dropped() {
        let p = &MotionParams::builtin().press;
        let mut s = PressState::default();
        let circles: Vec<Presser> = (0..80).map(|k| at(k as f32, 0.0)).collect();
        s.set(&circles, 0.0);
        let r = s.raw(Vec3::ZERO, 0.0);
        assert_eq!(r.params[3] as usize, MAX_PRESS);
        assert!(r.circles.iter().all(|c| c[0] < p.reach_m + 1.0));
        let far = r.circles.iter().map(|c| c[0]).fold(0.0, f32::max);
        assert!(far < MAX_PRESS as f32, "{far}");
    }
}
