//! Player input for one tick. Recorded in replays, sent over the network and
//! read by game systems in `FixedPreUpdate`.

use bevy_ecs::resource::Resource;
use serde::{Deserialize, Serialize};

/// One player's input for one tick (spec 06a §6). Quantised so replays and
/// packets stay small: axes are `i8` in −127..=127.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InputFrame {
    /// Throttle, −127 (full reverse) to 127 (full forward).
    pub throttle: i8,
    /// Brake, 0 to 255.
    pub brake: u8,
    /// Steering, −127 (full left) to 127 (full right).
    pub steer: i8,
    /// Button bitfield. Bit meanings are defined by the game crate.
    pub buttons: u32,
    /// Aim yaw in units of 2π/65536 rad.
    pub aim_yaw: i16,
    /// Aim pitch in units of 2π/65536 rad.
    pub aim_pitch: i16,
}

impl InputFrame {
    /// Throttle as −1..=1.
    pub fn throttle_f32(&self) -> f32 {
        f32::from(self.throttle) / 127.0
    }
    /// Brake as 0..=1.
    pub fn brake_f32(&self) -> f32 {
        f32::from(self.brake) / 255.0
    }
    /// Steering as −1..=1 (positive is right).
    pub fn steer_f32(&self) -> f32 {
        f32::from(self.steer) / 127.0
    }
    /// Quantises a −1..=1 axis to `i8`, clamping out-of-range values.
    pub fn axis(v: f32) -> i8 {
        (v.clamp(-1.0, 1.0) * 127.0).round() as i8
    }
}

/// Inputs for the tick being simulated, one per player, in player order.
/// The runner, client or server writes it before each tick.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct CurrentInputs(pub Vec<InputFrame>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_round_trip_through_quantisation() {
        let f = InputFrame {
            throttle: InputFrame::axis(1.0),
            steer: InputFrame::axis(-0.5),
            brake: 255,
            ..Default::default()
        };
        assert_eq!(f.throttle, 127);
        assert_eq!(f.steer, -64);
        assert_eq!(InputFrame::axis(7.0), 127);
        assert!((f.brake_f32() - 1.0).abs() < 1e-6);
    }
}
