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

/// Inputs recorded by a client in play mode (FATE-38): one player's input
/// frames as a change list, and the state hash every 60 ticks, so
/// `fate-sim-run --inputs` can replay them headless and check every hash.
/// RON on disk (`*.fateinputs.ron`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InputLog {
    /// Format version (1).
    pub version: u32,
    /// Scenario id.
    pub scenario: String,
    /// World seed.
    pub seed: u64,
    /// Ticks recorded.
    pub ticks: u32,
    /// `(tick, frame)`: the frame used from `tick` until the next change.
    pub changes: Vec<(u32, InputFrame)>,
    /// `(tick, hash)`: the state hash after `tick` ticks, as the runner
    /// computes it.
    pub hashes: Vec<(u32, u64)>,
}

impl InputLog {
    /// A log for `scenario` with `seed`.
    pub fn new(scenario: &str, seed: u64) -> Self {
        Self {
            version: 1,
            scenario: scenario.to_string(),
            seed,
            ..Default::default()
        }
    }

    /// Records the frame used for `tick` (keeps only changes).
    pub fn record(&mut self, tick: u32, frame: InputFrame) {
        if self.changes.last().is_none_or(|(_, f)| *f != frame) {
            self.changes.push((tick, frame));
        }
        self.ticks = self.ticks.max(tick + 1);
    }

    /// The frame used for `tick`.
    pub fn frame_at(&self, tick: u32) -> InputFrame {
        let i = self.changes.partition_point(|(t, _)| *t <= tick);
        if i == 0 {
            InputFrame::default()
        } else {
            self.changes[i - 1].1
        }
    }

    /// Serialises as RON.
    pub fn to_ron(&self) -> String {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .expect("input log serialises")
    }

    /// Parses RON.
    pub fn from_ron(s: &str) -> Result<Self, String> {
        let l: InputLog = ron::from_str(s).map_err(|e| e.to_string())?;
        if l.version != 1 {
            return Err(format!("unsupported input log version {}", l.version));
        }
        Ok(l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_logs_keep_changes_and_round_trip() {
        let mut l = InputLog::new("smoke.pickup_art", 7);
        let go = InputFrame {
            throttle: 127,
            ..Default::default()
        };
        for t in 0..10 {
            l.record(t, if t < 4 { InputFrame::default() } else { go });
        }
        assert_eq!(l.changes.len(), 2);
        assert_eq!(l.frame_at(3), InputFrame::default());
        assert_eq!(l.frame_at(9), go);
        assert_eq!(l.ticks, 10);
        l.hashes.push((60, 42));
        assert_eq!(InputLog::from_ron(&l.to_ron()).unwrap(), l);
    }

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
