//! Presentation-only lighting clock. Hours wrap at midnight.

use std::sync::OnceLock;

use glam::{Quat, Vec3};
use serde::Deserialize;

use crate::{Frame, Lighting};

const HOURS: f64 = 24.0;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    hour: f64,
    preset: String,
    grade: (f32, f32, f32),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    day_seconds: f64,
    start_hour: f64,
    max_speed: f64,
    orbit_tilt: f32,
    moon_phase_hours: f64,
    moon_color: (f32, f32, f32),
    sun_fade_degrees: f32,
    moon_fade_degrees: f32,
    lamp_offset: (f32, f32, f32),
    lamp_pitch: f32,
    lamp_range: f32,
    lamp_cos_inner: f32,
    lamp_cos_outer: f32,
    lamp_color: (f32, f32, f32),
    sodium_material: String,
    sodium_day: f32,
    sodium_night: f32,
    keys: Vec<Key>,
}

fn config() -> &'static Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let c: Config = ron::from_str(include_str!("../../../data/day_night.ron"))
            .expect("data/day_night.ron is valid RON");
        assert!(c.day_seconds > 0.0 && c.max_speed >= 1.0);
        assert!(c.keys.len() >= 2 && c.keys[0].hour == 0.0);
        assert!(c.keys.windows(2).all(|p| p[0].hour < p[1].hour));
        assert!(
            c.keys
                .iter()
                .all(|k| k.hour < HOURS && Lighting::preset(&k.preset).is_some())
        );
        assert!(c.sun_fade_degrees > 0.0 && c.moon_fade_degrees > 0.0);
        assert!(c.lamp_range > 0.0 && c.lamp_cos_inner > c.lamp_cos_outer);
        c
    })
}

/// Local clock control for a sandbox or capture.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    hour: f64,
    speed: f64,
}

/// A static preset or a local clock initialized from a launch argument.
pub enum TimeOption {
    /// Use an authored legacy lighting preset.
    Preset(Lighting),
    /// Sample the cycle with a local clock.
    Clock(Clock),
}

impl TimeOption {
    /// `cycle` runs, named legacy presets stay static, and a decimal hour
    /// freezes the cycle at that hour until the sandbox controls resume it.
    pub fn parse(value: &str) -> Option<Self> {
        if value == "cycle" {
            return Some(Self::Clock(Clock::default()));
        }
        if let Ok(hour) = value.parse::<f64>()
            && hour.is_finite()
            && (0.0..=HOURS).contains(&hour)
        {
            return Some(Self::Clock(Clock {
                hour: hour.rem_euclid(HOURS),
                speed: 0.0,
            }));
        }
        if matches!(value, "dawn" | "midnight")
            && let Some(key) = config().keys.iter().find(|key| key.preset == value)
        {
            return Some(Self::Clock(Clock {
                hour: key.hour,
                speed: 0.0,
            }));
        }
        Lighting::preset(value).map(Self::Preset)
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            hour: config().start_hour,
            speed: 1.0,
        }
    }
}

impl Clock {
    /// Advances the local clock. A paused clock has a speed of zero.
    pub fn advance(&mut self, seconds: f64) -> f64 {
        self.hour =
            (self.hour + seconds * self.speed * HOURS / config().day_seconds).rem_euclid(HOURS);
        self.hour
    }

    /// Time from the existing activity server clock, which owns online time.
    pub fn server_hour(tick: f64) -> f64 {
        let c = config();
        (c.start_hour + tick.max(0.0) * fate_core::DT_F64 * HOURS / c.day_seconds).rem_euclid(HOURS)
    }

    /// Sets the capture playback rate within the sandbox range.
    pub fn set_speed(&mut self, speed: f64) {
        self.speed = speed.clamp(0.0, config().max_speed);
    }

    /// Draws the local presentation controls.
    pub fn controls(&mut self, ui: &mut egui::Ui) {
        if ui
            .add(egui::Slider::new(&mut self.hour, 0.0..=HOURS).text("Hour"))
            .changed()
        {
            self.speed = 0.0;
        }
        ui.add(egui::Slider::new(&mut self.speed, 0.0..=config().max_speed).text("Speed ×"));
    }
}

fn orbit(hour: f64, tilt: f32) -> Vec3 {
    let angle = ((hour - HOURS / 2.0) * std::f64::consts::TAU / HOURS) as f32;
    let (s, c) = angle.sin_cos();
    Vec3::new(-s, c * tilt.cos(), -c * tilt.sin())
}

fn above_horizon(direction: Vec3, fade_degrees: f32) -> f32 {
    let ramp = (direction.y / fade_degrees.to_radians().sin()).clamp(0.0, 1.0);
    ramp * ramp * (3.0 - 2.0 * ramp)
}

/// Samples the cycle, including the segment from the last key to midnight.
pub fn sample(hour: f64) -> Lighting {
    let c = config();
    let hour = hour.rem_euclid(HOURS);
    let next = c.keys.partition_point(|k| k.hour <= hour);
    let a = &c.keys[next - 1];
    let b = &c.keys[next % c.keys.len()];
    let end = if next == c.keys.len() { HOURS } else { b.hour };
    let t = ((hour - a.hour) / (end - a.hour)) as f32;
    let t = t * t * (3.0 - 2.0 * t);
    let (la, lb) = (
        Lighting::preset(&a.preset).unwrap(),
        Lighting::preset(&b.preset).unwrap(),
    );
    let mix = |x, y| x + (y - x) * t;
    let tilt = c.orbit_tilt.to_radians();
    let sun_dir = orbit(hour, tilt);
    let moon_dir = orbit(hour + c.moon_phase_hours, tilt);
    let sun = above_horizon(sun_dir, c.sun_fade_degrees);
    let moon = above_horizon(moon_dir, c.moon_fade_degrees);
    Lighting {
        sun_dir,
        sun_color: la.sun_color.lerp(lb.sun_color, t) * sun,
        moon_dir,
        moon_color: Vec3::from(c.moon_color) * moon,
        sky: la.sky.lerp(lb.sky, t),
        horizon: la.horizon.lerp(lb.horizon, t),
        ground: la.ground.lerp(lb.ground, t),
        fog_density: mix(la.fog_density, lb.fog_density),
        height_fog: (
            mix(la.height_fog.0, lb.height_fog.0),
            mix(la.height_fog.1, lb.height_fog.1),
            mix(la.height_fog.2, lb.height_fog.2),
        ),
        exposure: mix(la.exposure, lb.exposure),
        grade: Vec3::from(a.grade).lerp(Vec3::from(b.grade), t),
        headlight: 1.0 - sun,
    }
}

pub(crate) fn sodium_material(name: &str) -> bool {
    name == config().sodium_material
}

pub(crate) fn sodium_emission(night: f32) -> f32 {
    let c = config();
    c.sodium_day + (c.sodium_night - c.sodium_day) * night
}

/// Places the focused vehicle's headlight in the render origin's coordinates.
pub fn headlight(frame: &mut Frame, pos: Vec3, rot: Quat, intensity: f32) {
    let c = config();
    let origin = pos + rot * Vec3::from(c.lamp_offset);
    let dir = rot * Quat::from_rotation_x(-c.lamp_pitch.to_radians()) * Vec3::NEG_Z;
    let color = Vec3::from(c.lamp_color) * intensity;
    frame.headlight = [
        origin.extend(1.0 / c.lamp_range).to_array(),
        dir.extend(c.lamp_cos_outer).to_array(),
        color.extend(c.lamp_cos_inner).to_array(),
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_wraps_and_static_capture_stays_at_selected_hour() {
        let Some(TimeOption::Clock(mut clock)) = TimeOption::parse("23.5") else {
            panic!("expected a frozen clock");
        };
        assert_eq!(clock.advance(60.0), 23.5);
        clock.set_speed(1.0);
        let half_hour = config().day_seconds / 48.0;
        assert!(clock.advance(half_hour).abs() < 1e-9);
        assert_eq!(sample(24.0), sample(0.0));
    }

    #[test]
    fn activity_epoch_and_celestial_visibility() {
        let c = config();
        let cycle_ticks = c.day_seconds / fate_core::DT_F64;
        let noon = sample(Clock::server_hour(cycle_ticks));
        let midnight = sample(Clock::server_hour(cycle_ticks * 0.5));
        assert!(noon.sun_dir.y > 0.0);
        assert_eq!(noon.moon_color, Vec3::ZERO);
        assert!(midnight.moon_dir.y > 0.0);
        assert_eq!(midnight.sun_color, Vec3::ZERO);
        assert_eq!(midnight.headlight, 1.0);
    }
}
