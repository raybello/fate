//! Wheel trails (FATE-128 motion): the dust plumes behind vehicles on dry
//! ground and the mud they spray on wet ground, tuned in
//! `data/motion.ron`'s `trails` and emitted by the client into the
//! renderer's particle pools. Cosmetic only: nothing here reaches the
//! simulation.

use serde::Deserialize;

/// A dust plume's look on one surface: linear RGB and the plume's opacity.
pub type Tint = [f32; 4];

/// The dust plume behind a wheel on dry ground.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DustParams {
    /// No dust below this ground speed, m/s.
    pub min_speed_mps: f32,
    /// Particles a second per m/s over `min_speed_mps`, per wheel.
    pub per_mps: f32,
    /// Slip (|κ| + |tan α|) multiplies the rate by 1 + this × slip.
    pub slip_boost: f32,
    /// Puff size at birth and death at `full_speed_mps`, m (smaller when
    /// slower, down to a third).
    pub size_m: (f32, f32),
    /// Lifetime range, s.
    pub life_s: (f32, f32),
    /// Gravity on a puff, m/s² (negative: it rises, like warm dust).
    pub rise: f32,
    /// Drag, 1/s.
    pub drag: f32,
    /// Start speed upwards, m/s.
    pub lift_mps: f32,
    /// Start velocity against the wheel's motion, times its speed.
    pub behind: f32,
    /// Start velocity along the wind, times the wind speed.
    pub wind: f32,
    /// Plume colour on dirt and grass.
    pub dirt: Tint,
    /// On sand.
    pub sand: Tint,
    /// On rock.
    pub rock: Tint,
}

/// Mud thrown up by a wheel on wet ground.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MudParams {
    /// No spray below this ground speed, m/s.
    pub min_speed_mps: f32,
    /// Clods a second per m/s over `min_speed_mps`, per wheel.
    pub per_mps: f32,
    /// Slip multiplies the rate by 1 + this × slip.
    pub slip_boost: f32,
    /// Clod size at birth and death, m.
    pub size_m: (f32, f32),
    /// Lifetime range, s.
    pub life_s: (f32, f32),
    /// Start speed upwards, m/s.
    pub lift_mps: f32,
    /// Start velocity against the wheel's motion, times its speed.
    pub behind: f32,
    /// Colour.
    pub color: Tint,
}

/// `data/motion.ron`'s `trails`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrailParams {
    /// Only wheels this close to the camera leave trails, m.
    pub reach_m: f32,
    /// Seconds between bursts.
    pub burst_s: f32,
    /// Most particles a second across every wheel (times the preset's VFX
    /// density).
    pub max_per_s: f32,
    /// The speed at which puffs reach their full size, m/s.
    pub full_speed_mps: f32,
    /// Dust on dry ground.
    pub dust: DustParams,
    /// Mud on wet ground.
    pub mud: MudParams,
}

impl TrailParams {
    /// Checks the numbers.
    pub fn validate(&self) -> Result<(), String> {
        let t = self;
        if t.reach_m <= 0.0 || t.burst_s <= 0.0 || t.max_per_s < 0.0 || t.full_speed_mps <= 0.0 {
            return Err("trails: reach_m, burst_s and full_speed_mps must be positive".into());
        }
        for (name, life, size) in [
            ("dust", t.dust.life_s, t.dust.size_m),
            ("mud", t.mud.life_s, t.mud.size_m),
        ] {
            if life.0 <= 0.0 || life.1 < life.0 || size.0 <= 0.0 || size.1 <= 0.0 {
                return Err(format!(
                    "trails.{name}: lifetimes and sizes must be positive"
                ));
            }
        }
        if t.dust.per_mps < 0.0 || t.mud.per_mps < 0.0 {
            return Err("trails: rates must not be negative".into());
        }
        Ok(())
    }
}

/// Particles a second one wheel sheds at `speed` m/s with `slip` over a
/// `min` speed threshold, `per` particles per m/s and `boost` per unit slip.
pub fn rate(speed: f32, slip: f32, min: f32, per: f32, boost: f32) -> f32 {
    if speed <= min {
        return 0.0;
    }
    (speed - min) * per * (1.0 + boost * slip.clamp(0.0, 2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_starts_at_the_threshold_and_grows_with_speed_and_slip() {
        assert_eq!(rate(1.0, 0.0, 2.0, 1.5, 3.0), 0.0);
        assert!(rate(4.0, 0.0, 2.0, 1.5, 3.0) > rate(3.0, 0.0, 2.0, 1.5, 3.0));
        assert!(rate(4.0, 0.5, 2.0, 1.5, 3.0) > rate(4.0, 0.0, 2.0, 1.5, 3.0));
        // Slip is clamped, so a wheel spinning in place cannot flood the pool.
        assert_eq!(
            rate(4.0, 50.0, 2.0, 1.5, 3.0),
            rate(4.0, 2.0, 2.0, 1.5, 3.0)
        );
    }

    #[test]
    fn builtin_trails_are_valid() {
        crate::press::MotionParams::builtin()
            .trails
            .validate()
            .unwrap();
    }
}
