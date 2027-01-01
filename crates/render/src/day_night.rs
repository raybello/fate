//! Presentation-only lighting clock. Hours wrap at midnight.

use glam::{Quat, Vec3};

use crate::{Frame, Lighting};

const HOURS: f64 = 24.0;

struct Key {
    hour: f64,
    preset: &'static str,
    grade: (f32, f32, f32),
}

/// The cycle's tuning (docs/architecture/world-rendering.md). A Rust
/// constant, not a `data/*.ron` file: a parsed table costs the web build its
/// deserialiser, and the web client sits at its size budget. Multipliers use
/// linear HDR RGB.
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
    sodium_material: &'static str,
    sodium_day: f32,
    sodium_night: f32,
    /// Hours on the local lighting clock, ascending from 0.
    keys: &'static [Key],
}

const CONFIG: Config = Config {
    day_seconds: 1200.0,
    start_hour: 12.0,
    max_speed: 120.0,
    orbit_tilt: 28.0,
    moon_phase_hours: 12.0,
    moon_color: (0.115, 0.175, 0.30),
    sun_fade_degrees: 7.0,
    moon_fade_degrees: 14.0,
    lamp_offset: (0.0, 0.45, -1.65),
    lamp_pitch: 3.0,
    lamp_range: 70.0,
    lamp_cos_inner: 0.985,
    lamp_cos_outer: 0.92,
    lamp_color: (8.0, 7.1, 5.6),
    sodium_material: "lamp_sodium",
    sodium_day: 0.20,
    sodium_night: 2.30,
    keys: &[
        Key {
            hour: 0.0,
            preset: "midnight",
            grade: (0.90, 0.97, 1.08),
        },
        Key {
            hour: 6.5,
            preset: "dawn",
            grade: (1.04, 1.0, 0.95),
        },
        Key {
            hour: 12.0,
            preset: "noon",
            grade: (1.0, 1.0, 1.0),
        },
        Key {
            hour: 17.5,
            preset: "dusk",
            grade: (1.06, 0.99, 0.94),
        },
    ],
};

fn config() -> &'static Config {
    &CONFIG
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

    /// Draws the local presentation controls: two bars at the top left,
    /// dragged or clicked to set the hour (which pauses the clock) and the
    /// speed. Painted directly like the game menus: egui's Window and Slider
    /// widgets would link about 140 KB of gzip into the web build.
    pub fn controls(&mut self, ctx: &egui::Context) {
        let max_speed = config().max_speed;
        let hour = format!("Hour {:05.2}", self.hour);
        let speed = format!("Speed x{:.1}", self.speed);
        if let Some(t) = bar(ctx, 0, &hour, self.hour / HOURS) {
            self.hour = (t * HOURS).min(HOURS - 1e-3);
            self.speed = 0.0;
        }
        if let Some(t) = bar(ctx, 1, &speed, self.speed / max_speed) {
            self.set_speed(t * max_speed);
        }
    }
}

/// One control bar, row `row` from the top left; returns the pointer's
/// fraction along it while it is pressed or dragged.
fn bar(ctx: &egui::Context, row: usize, label: &str, fill: f64) -> Option<f64> {
    use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
    let rect = Rect::from_min_size(pos2(18.0, 18.0 + row as f32 * 30.0), vec2(220.0, 24.0));
    let id = egui::Id::unique(("fate-day-night-bar", row));
    let resp = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| ui.allocate_rect(rect, Sense::click_and_drag()))
        .inner;
    let p = ctx.layer_painter(resp.layer_id);
    p.rect_filled(rect, 3.0, Color32::from_black_alpha(170));
    let w = rect.width() * fill.clamp(0.0, 1.0) as f32;
    p.rect_filled(
        Rect::from_min_size(rect.min, vec2(w, rect.height())),
        3.0,
        Color32::from_rgba_unmultiplied(60, 170, 200, 150),
    );
    p.rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0, Color32::GRAY),
        StrokeKind::Inside,
    );
    p.text(
        rect.left_center() + vec2(8.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        Color32::WHITE,
    );
    let pressed = resp.is_pointer_button_down_on() || resp.clicked();
    let x = resp.interact_pointer_pos().filter(|_| pressed)?.x;
    Some(f64::from(
        ((x - rect.left()) / rect.width()).clamp(0.0, 1.0),
    ))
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
        Lighting::preset(a.preset).unwrap(),
        Lighting::preset(b.preset).unwrap(),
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
    fn config_is_valid() {
        let c = config();
        assert!(c.day_seconds > 0.0 && c.max_speed >= 1.0);
        assert!(c.keys.len() >= 2 && c.keys[0].hour == 0.0);
        assert!(c.keys.windows(2).all(|p| p[0].hour < p[1].hour));
        assert!(
            c.keys
                .iter()
                .all(|k| k.hour < HOURS && Lighting::preset(k.preset).is_some())
        );
        assert!(c.sun_fade_degrees > 0.0 && c.moon_fade_degrees > 0.0);
        assert!(c.lamp_range > 0.0 && c.lamp_cos_inner > c.lamp_cos_outer);
    }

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
