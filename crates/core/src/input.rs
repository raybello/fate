//! Player input for one tick. Recorded in replays, sent over the network and
//! read by game systems in `FixedPreUpdate`.

use bevy_ecs::resource::Resource;
use serde::{Deserialize, Serialize};

/// One step of [`InputFrame::aim_range`], metres (FATE-143).
pub const AIM_RANGE_STEP_M: f32 = 0.05;

/// Current [`InputLog`] format version (2 adds `aim_range`, FATE-143).
pub const INPUT_LOG_VERSION: u32 = 2;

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
    /// Aim point range from the vehicle's reference eye, in units of 0.05 m
    /// (FATE-143). `0` means direction-only (legacy behaviour), so existing
    /// replays and goldens replay unchanged.
    #[serde(default)]
    pub aim_range: u16,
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
    /// Aim range in metres, or `None` when 0 (direction-only).
    pub fn aim_range_m(&self) -> Option<f32> {
        (self.aim_range > 0).then(|| f32::from(self.aim_range) * AIM_RANGE_STEP_M)
    }
    /// Quantises an aim distance in metres to `u16` units of [`AIM_RANGE_STEP_M`].
    /// Non-positive values encode as `0` (direction-only); positive values clamp
    /// to at least `1` (0.05 m) and at most `u16::MAX` (3,276.75 m).
    pub fn encode_aim_range(meters: f32) -> u16 {
        if !meters.is_finite() || meters <= 0.0 {
            return 0;
        }
        (meters / AIM_RANGE_STEP_M)
            .round()
            .clamp(1.0, f32::from(u16::MAX)) as u16
    }
}

/// Inputs for the tick being simulated, one per player, in player order.
/// The runner, client or server writes it before each tick.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct CurrentInputs(pub Vec<InputFrame>);

impl CurrentInputs {
    /// The input of player `slot`; no input for an empty slot.
    pub fn slot(&self, slot: usize) -> InputFrame {
        self.0.get(slot).copied().unwrap_or_default()
    }
}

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
            version: INPUT_LOG_VERSION,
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

    /// Parses RON (versions 1 and 2; v1 frames default `aim_range` to 0).
    pub fn from_ron(s: &str) -> Result<Self, String> {
        let l: InputLog = ron::from_str(s).map_err(|e| e.to_string())?;
        if !(1..=INPUT_LOG_VERSION).contains(&l.version) {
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

    #[test]
    fn v1_input_log_decodes_with_zero_aim_range() {
        let v1 = r#"(
            version: 1,
            scenario: "smoke.pickup_art",
            seed: 7,
            ticks: 10,
            changes: [
                (0, (throttle: 127, brake: 0, steer: 0, buttons: 0, aim_yaw: 100, aim_pitch: -50)),
            ],
            hashes: [(60, 42)],
        )"#;
        let l = InputLog::from_ron(v1).expect("v1 decodes");
        assert_eq!(l.version, 1);
        let f = l.frame_at(5);
        assert_eq!(f.aim_yaw, 100);
        assert_eq!(f.aim_pitch, -50);
        assert_eq!(f.aim_range, 0);
        assert_eq!(f.aim_range_m(), None);
    }

    #[test]
    fn aim_range_quantises_at_5cm_steps() {
        assert_eq!(InputFrame::encode_aim_range(0.0), 0);
        assert_eq!(InputFrame::encode_aim_range(-5.0), 0);
        let r = InputFrame::encode_aim_range(125.0);
        let f = InputFrame {
            aim_range: r,
            ..Default::default()
        };
        assert!((f.aim_range_m().unwrap() - 125.0).abs() < 1e-4);
    }
}
