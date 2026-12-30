//! Client prediction and reconciliation of your own vehicle (FATE-57, spec
//! 07b §4), independent of the physics engine.
//!
//! - [`ClockSync`] keeps the client's tick ahead of the server's by about
//!   RTT/2 plus a tick, so each input reaches the server before its tick,
//!   by slewing the client's tick rate up to ±2 %.
//! - [`Predictor`] steps your vehicle on every local input through a
//!   [`PredictedSim`] and keeps a [`PredictionRing`] of the last 128 ticks.
//!   When the server's state for a tick disagrees beyond the thresholds, it
//!   resets the vehicle to the server's exact state at that tick and
//!   re-runs the stored inputs up to now.
//! - [`Smoother`] hides the jump: the drawn pose carries the error as an
//!   offset that decays with τ = 33 ms, unless it is over 2 m, which snaps.
//!
//! Tick numbers count completed ticks: the state "at tick S" is the state
//! after the inputs of ticks 0 to S − 1, as in a snapshot for tick S.

use fate_core::{InputFrame, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::config::MAX_WHEELS;
use crate::entity::{EntityState, WheelState};
use crate::messages::{OwnVehicleState, TimeSync};

/// `data/prediction.ron`, built in.
pub const PREDICTION_FILE: (&str, &str) = (
    "data/prediction.ron",
    include_str!("../../../data/prediction.ron"),
);

/// One tick, µs.
pub const TICK_US: f64 = 1_000_000.0 / 60.0;

/// The numbers in `data/prediction.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PredictionConfig {
    /// Ticks the ring keeps.
    pub ring_ticks: u32,
    /// Chassis position error that triggers a correction, m.
    pub position_m: f32,
    /// [`PredictionConfig::position_m`] while another vehicle is posed as a
    /// stand-in within `contact_radius_m`: the stand-in has no part poses,
    /// so a pushing vehicle rests about 2 cm off the server's (FATE-57).
    pub position_touching_m: f32,
    /// Chassis velocity error that triggers a correction, m/s: a hit from
    /// outside shows in the velocity a tick or two before the position
    /// error reaches `position_m` (FATE-57). Not compared while touching.
    pub velocity_mps: f32,
    /// Chassis rotation error that triggers a correction, degrees.
    pub rotation_deg: f32,
    /// Wheel spin error, rad.
    pub wheel_spin_rad: f32,
    /// Wheel steer error, rad.
    pub wheel_steer_rad: f32,
    /// Suspension compression error, m.
    pub suspension_m: f32,
    /// Time constant of the visual error decay, s.
    pub smoothing_tau_s: f32,
    /// Errors larger than this teleport, m.
    pub snap_m: f32,
    /// Ticks of lead beyond RTT/2.
    pub lead_ticks: f64,
    /// Jitter deviations of lead.
    pub lead_jitter_sigmas: f64,
    /// Largest tick-rate change, as a share.
    pub max_slew: f64,
    /// Farther off than this, the clock jumps.
    pub jump_ticks: f64,
    /// Other vehicles nearer than this are posed at each predicted tick, m.
    pub contact_radius_m: f32,
    /// They stay so until this many radii away.
    pub contact_release: f32,
}

impl PredictionConfig {
    /// This config with the position threshold for touching another vehicle.
    pub fn touching(&self) -> Self {
        Self {
            position_m: self.position_touching_m,
            velocity_mps: f32::INFINITY,
            ..self.clone()
        }
    }

    /// Parses a config.
    pub fn from_ron(text: &str) -> Result<Self, String> {
        let c: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if c.ring_ticks < 8 || c.max_slew <= 0.0 || c.smoothing_tau_s <= 0.0 {
            return Err("ring_ticks ≥ 8, max_slew > 0 and smoothing_tau_s > 0".into());
        }
        Ok(c)
    }

    /// The built-in `data/prediction.ron`.
    pub fn builtin() -> Self {
        Self::from_ron(PREDICTION_FILE.1).expect("data/prediction.ron is valid")
    }
}

/// What reconciliation compares: the chassis pose and the wheels.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Chassis {
    /// Absolute position, m (f64, so it is exact anywhere in the world).
    pub pos: [f64; 3],
    /// Orientation.
    pub rot: Quat,
    /// Linear velocity, m/s, when known (an own state carries it; a
    /// snapshot's is not compared).
    pub vel: Option<Vec3>,
    /// Wheels in use.
    pub wheel_count: u8,
    /// Wheels.
    pub wheels: [WheelState; MAX_WHEELS],
}

impl Default for Chassis {
    fn default() -> Self {
        Self {
            pos: [0.0; 3],
            rot: Quat::IDENTITY,
            vel: None,
            wheel_count: 0,
            wheels: [WheelState::default(); MAX_WHEELS],
        }
    }
}

fn angle_deg(a: Quat, b: Quat) -> f32 {
    let d = a.dot(b).abs().min(1.0);
    2.0 * d.acos().to_degrees()
}

fn wrap_pi(a: f32) -> f32 {
    let t = core::f32::consts::TAU;
    (a + core::f32::consts::PI).rem_euclid(t) - core::f32::consts::PI
}

impl Chassis {
    /// From a decoded snapshot record.
    pub fn from_entity(s: &EntityState) -> Self {
        let p = |a: usize| {
            s.pos.chunk[a] as f64 * f64::from(fate_core::CHUNK_SIZE) + f64::from(s.pos.local[a])
        };
        Self {
            pos: [p(0), p(1), p(2)],
            rot: s.rot,
            vel: None,
            wheel_count: s.wheel_count,
            wheels: s.wheels,
        }
    }

    /// Position error to `o`, m.
    pub fn distance(&self, o: &Chassis) -> f32 {
        let d: f64 = (0..3).map(|a| (self.pos[a] - o.pos[a]).powi(2)).sum();
        d.sqrt() as f32
    }

    /// True when `server` is far enough from this prediction to correct.
    /// Wheels are compared only when both sides carry them.
    pub fn needs_correction(&self, server: &Chassis, cfg: &PredictionConfig) -> bool {
        if self.distance(server) > cfg.position_m
            || angle_deg(self.rot, server.rot) > cfg.rotation_deg
            || matches!((self.vel, server.vel), (Some(a), Some(b)) if (a - b).length() > cfg.velocity_mps)
        {
            return true;
        }
        let n = usize::from(self.wheel_count.min(server.wheel_count));
        self.wheels[..n]
            .iter()
            .zip(&server.wheels[..n])
            .any(|(a, b)| {
                wrap_pi(a.spin - b.spin).abs() > cfg.wheel_spin_rad
                    || (a.steer - b.steer).abs() > cfg.wheel_steer_rad
                    || (a.compression_m - b.compression_m).abs() > cfg.suspension_m
            })
    }
}

/// What the predictor needs from the simulation of your own vehicle: in
/// the game, a small prediction world holding the vehicle, the static
/// colliders near it and kinematic stand-ins for nearby objects
/// (ADR 0013).
pub trait PredictedSim {
    /// Everything needed to rewind exactly.
    type State: Clone;
    /// The state now.
    fn save(&self) -> Self::State;
    /// Goes back to a saved state.
    fn load(&mut self, s: &Self::State);
    /// Puts the vehicle in the server's exact state for `own.tick`.
    fn apply_server(&mut self, own: &OwnVehicleState);
    /// Simulates one tick with `input`.
    fn step(&mut self, input: &InputFrame);
    /// The vehicle's chassis now.
    fn chassis(&self) -> Chassis;
}

/// One tick of the ring.
#[derive(Clone, Debug)]
pub struct Slot<S> {
    /// The completed tick the state is at.
    pub tick: u32,
    /// The input of tick `tick − 1`, which led here.
    pub input: InputFrame,
    /// The state at `tick`.
    pub state: S,
    /// Its chassis.
    pub chassis: Chassis,
}

/// The last `ring_ticks` ticks of prediction.
#[derive(Clone, Debug)]
pub struct PredictionRing<S> {
    slots: Vec<Option<Slot<S>>>,
}

impl<S> PredictionRing<S> {
    /// An empty ring of `n` ticks.
    pub fn new(n: u32) -> Self {
        Self {
            slots: (0..n).map(|_| None).collect(),
        }
    }

    /// Stores a tick, replacing what was there.
    pub fn put(&mut self, slot: Slot<S>) {
        let n = self.slots.len();
        let i = slot.tick as usize % n;
        self.slots[i] = Some(slot);
    }

    /// The tick, if the ring still holds it.
    pub fn get(&self, tick: u32) -> Option<&Slot<S>> {
        let n = self.slots.len();
        self.slots[tick as usize % n]
            .as_ref()
            .filter(|s| s.tick == tick)
    }
}

/// The visual offset that hides a correction.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Smoother {
    /// Added to the predicted position when drawing, m.
    pub pos: Vec3,
    /// Applied before the predicted rotation when drawing.
    pub rot: Quat,
}

impl Default for Smoother {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
        }
    }
}

impl Smoother {
    /// Lets `dt` seconds of decay pass.
    pub fn decay(&mut self, dt: f32, tau: f32) {
        let k = (-dt / tau).exp();
        self.pos *= k;
        self.rot = Quat::IDENTITY.slerp(self.rot, k);
    }

    /// The drawn pose for a predicted one.
    pub fn apply(&self, pos: [f64; 3], rot: Quat) -> ([f64; 3], Quat) {
        (
            [
                pos[0] + f64::from(self.pos.x),
                pos[1] + f64::from(self.pos.y),
                pos[2] + f64::from(self.pos.z),
            ],
            (self.rot * rot).normalize(),
        )
    }
}

/// What the predictor has done, for the debug overlay.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct PredictionStats {
    /// Ticks predicted.
    pub predicted: u64,
    /// Corrections (rewind and re-run).
    pub corrections: u32,
    /// Of those, the ones that snapped instead of smoothing.
    pub snaps: u32,
    /// Ticks re-run in all.
    pub resim_ticks: u64,
    /// The last correction's error, m.
    pub last_error_m: f32,
    /// The largest correction error, m.
    pub max_error_m: f32,
    /// Server states too old for the ring, dropped.
    pub too_old: u32,
}

/// Predicts your own vehicle and reconciles it with the server.
pub struct Predictor<P: PredictedSim> {
    /// The simulation of your vehicle.
    pub sim: P,
    ring: PredictionRing<P::State>,
    tick: u32,
    pending_since: Option<u32>,
    /// The drawn-pose offset.
    pub smoother: Smoother,
    /// What it has done.
    pub stats: PredictionStats,
    cfg: PredictionConfig,
}

impl<P: PredictedSim> Predictor<P> {
    /// Starts predicting at completed tick `tick`, from `sim` as it is.
    pub fn new(sim: P, tick: u32, cfg: &PredictionConfig) -> Self {
        let mut ring = PredictionRing::new(cfg.ring_ticks);
        ring.put(Slot {
            tick,
            input: InputFrame::default(),
            state: sim.save(),
            chassis: sim.chassis(),
        });
        Self {
            sim,
            ring,
            tick,
            pending_since: None,
            smoother: Smoother::default(),
            stats: PredictionStats::default(),
            cfg: cfg.clone(),
        }
    }

    /// The completed tick the prediction is at.
    pub fn tick(&self) -> u32 {
        self.tick
    }

    /// Simulates the next tick with `input` (the frame also sent to the
    /// server for this tick).
    pub fn predict(&mut self, input: InputFrame) {
        self.sim.step(&input);
        self.tick += 1;
        self.stats.predicted += 1;
        self.ring.put(Slot {
            tick: self.tick,
            input,
            state: self.sim.save(),
            chassis: self.sim.chassis(),
        });
    }

    /// The input stored for the tick from `tick − 1` to `tick`.
    pub fn input_for(&self, tick: u32) -> Option<InputFrame> {
        self.ring.get(tick).map(|s| s.input)
    }

    /// A snapshot shows the server's chassis at `tick`. If it disagrees
    /// with the prediction, the next [`OwnVehicleState`] at or after it
    /// corrects. Returns whether it disagreed.
    pub fn on_snapshot(&mut self, tick: u32, server: &Chassis) -> bool {
        let Some(slot) = self.ring.get(tick) else {
            return false;
        };
        let off = slot.chassis.needs_correction(server, &self.cfg);
        if off {
            self.pending_since = Some(self.pending_since.map_or(tick, |p| p.min(tick)));
        }
        off
    }

    /// The server's exact state at `own.tick`: corrects if it disagrees, or
    /// if a snapshot disagreed. Returns whether it corrected.
    pub fn on_own_state(&mut self, own: &OwnVehicleState, server: &Chassis) -> bool {
        let t = own.tick;
        if t > self.tick {
            // The server is ahead of the prediction: start again from it.
            self.sim.apply_server(own);
            self.tick = t;
            self.ring.put(Slot {
                tick: t,
                input: InputFrame::default(),
                state: self.sim.save(),
                chassis: self.sim.chassis(),
            });
            self.pending_since = None;
            return true;
        }
        let Some(slot) = self.ring.get(t) else {
            self.stats.too_old += 1;
            return false;
        };
        let off = slot.chassis.needs_correction(server, &self.cfg);
        if !off && self.pending_since.is_none_or(|p| p > t) {
            return false;
        }
        self.pending_since = None;
        self.correct(own);
        true
    }

    /// Resets to the server's state at `own.tick` and re-runs the stored
    /// inputs up to now.
    fn correct(&mut self, own: &OwnVehicleState) {
        let t = own.tick;
        let (drawn_pos, drawn_rot) = {
            let c = self.sim.chassis();
            self.smoother.apply(c.pos, c.rot)
        };
        if let Some(slot) = self.ring.get(t) {
            let s = slot.state.clone();
            self.sim.load(&s);
        }
        self.sim.apply_server(own);
        let first_input = self.ring.get(t).map(|s| s.input).unwrap_or_default();
        self.ring.put(Slot {
            tick: t,
            input: first_input,
            state: self.sim.save(),
            chassis: self.sim.chassis(),
        });
        for k in t..self.tick {
            let input = self.ring.get(k + 1).map(|s| s.input).unwrap_or_default();
            self.sim.step(&input);
            self.ring.put(Slot {
                tick: k + 1,
                input,
                state: self.sim.save(),
                chassis: self.sim.chassis(),
            });
        }
        let now = self.sim.chassis();
        let err = Vec3::new(
            (drawn_pos[0] - now.pos[0]) as f32,
            (drawn_pos[1] - now.pos[1]) as f32,
            (drawn_pos[2] - now.pos[2]) as f32,
        );
        let e = err.length();
        self.stats.corrections += 1;
        self.stats.resim_ticks += u64::from(self.tick - t);
        self.stats.last_error_m = e;
        self.stats.max_error_m = self.stats.max_error_m.max(e);
        if e > self.cfg.snap_m {
            self.stats.snaps += 1;
            self.smoother = Smoother::default();
        } else {
            self.smoother = Smoother {
                pos: err,
                rot: (drawn_rot * now.rot.inverse()).normalize(),
            };
        }
    }

    /// Advances the visual smoothing by one frame of `dt` seconds.
    pub fn frame(&mut self, dt: f32) {
        self.smoother.decay(dt, self.cfg.smoothing_tau_s);
    }

    /// The pose to draw: the prediction plus the smoothing offset.
    pub fn drawn(&self) -> ([f64; 3], Quat) {
        let c = self.sim.chassis();
        self.smoother.apply(c.pos, c.rot)
    }
}

/// Keeps the client's tick ahead of the server's (07b §4).
#[derive(Clone, Debug)]
pub struct ClockSync {
    cfg: PredictionConfig,
    rtt_us: Option<f64>,
    rtt_var_us: f64,
    /// The server tick estimated at local time `at_us`.
    anchor: Option<(f64, u64)>,
}

impl ClockSync {
    /// A clock with no samples yet.
    pub fn new(cfg: &PredictionConfig) -> Self {
        Self {
            cfg: cfg.clone(),
            rtt_us: None,
            rtt_var_us: 0.0,
            anchor: None,
        }
    }

    /// Takes a TimeSync that arrived at local `now_us` (the clock its ping
    /// carried, wrapping u32 µs).
    pub fn on_time_sync(&mut self, ts: &TimeSync, now_us: u64) {
        let rtt = f64::from((now_us as u32).wrapping_sub(ts.echo_client_time_us));
        if rtt > 5_000_000.0 {
            return;
        }
        match self.rtt_us {
            None => {
                self.rtt_us = Some(rtt);
                self.rtt_var_us = rtt / 2.0;
            }
            Some(s) => {
                // RFC 6298 smoothing.
                self.rtt_var_us = 0.75 * self.rtt_var_us + 0.25 * (s - rtt).abs();
                self.rtt_us = Some(0.875 * s + 0.125 * rtt);
            }
        }
        // The server stamped its tick about half a round trip ago.
        let server_now = f64::from(ts.server_tick) + rtt / 2.0 / TICK_US;
        self.anchor = Some((server_now, now_us));
    }

    /// Smoothed RTT, ms.
    pub fn rtt_ms(&self) -> Option<f64> {
        self.rtt_us.map(|r| r / 1000.0)
    }

    /// The server's tick now, estimated.
    pub fn server_tick(&self, now_us: u64) -> Option<f64> {
        let (t, at) = self.anchor?;
        Some(t + (now_us as f64 - at as f64) / TICK_US)
    }

    /// The tick whose input the client should send now: the server's tick
    /// plus RTT/2, plus the lead ticks, plus a jitter margin, so the input
    /// arrives about `lead_ticks` before the server simulates that tick.
    pub fn target_tick(&self, now_us: u64) -> Option<f64> {
        let rtt = self.rtt_us?;
        Some(
            self.server_tick(now_us)?
                + (rtt / 2.0 + self.cfg.lead_jitter_sigmas * self.rtt_var_us / 2.0) / TICK_US
                + self.cfg.lead_ticks,
        )
    }

    /// The local tick-rate factor (1 ± max_slew) that brings `client_tick`
    /// (fractional) to the target within about a second, or `None` to jump
    /// to [`ClockSync::target_tick`] (no estimate yet, or too far off). On
    /// joining, jump to the target rather than slew to it.
    pub fn rate(&self, client_tick: f64, now_us: u64) -> Option<f64> {
        let e = self.target_tick(now_us)? - client_tick;
        if e.abs() > self.cfg.jump_ticks {
            return None;
        }
        // Close a one-tick error in about a second (60 ticks at 1/60 rate).
        Some(1.0 + (e / 60.0).clamp(-self.cfg.max_slew, self.cfg.max_slew))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_config_follows_07b() {
        let c = PredictionConfig::builtin();
        assert_eq!(c.ring_ticks, 128);
        assert_eq!(c.position_m, 0.02);
        assert_eq!(c.position_touching_m, 0.05);
        assert_eq!(c.rotation_deg, 2.0);
        assert_eq!(c.max_slew, 0.02);
    }

    #[test]
    fn the_smoothing_offset_is_gone_in_about_100_ms() {
        let mut s = Smoother {
            pos: Vec3::new(0.5, 0.0, 0.0),
            rot: Quat::from_rotation_y(0.2),
        };
        for _ in 0..6 {
            s.decay(1.0 / 60.0, 0.033);
        }
        assert!(s.pos.x < 0.5 * 0.05 + 1e-3, "{}", s.pos.x);
        assert!(angle_deg(s.rot, Quat::IDENTITY) < 0.2_f32.to_degrees() * 0.05 + 0.05);
    }

    #[test]
    fn the_clock_leads_by_half_the_rtt_plus_a_tick() {
        let cfg = PredictionConfig::builtin();
        let mut c = ClockSync::new(&cfg);
        // Steady 100 ms RTT: a ping sent at t, answered at server tick n.
        for i in 0..20u64 {
            let sent = i * 1_000_000;
            let arrive = sent + 100_000;
            let server_tick = ((sent + 50_000) as f64 / TICK_US) as u32;
            c.on_time_sync(
                &TimeSync {
                    server_tick,
                    server_time_us: 0,
                    echo_client_time_us: sent as u32,
                },
                arrive,
            );
        }
        let now = 20_000_000;
        let server = now as f64 / TICK_US;
        let target = c.target_tick(now).unwrap();
        let lead = target - server;
        // RTT/2 = 3 ticks, plus 1, plus a little jitter margin.
        assert!((3.5..5.5).contains(&lead), "lead {lead}");
        assert!(c.rate(target - 1.0, now).unwrap() > 1.0);
        assert!(c.rate(target + 1.0, now).unwrap() < 1.0);
        assert_eq!(c.rate(target - 100.0, now), None);
    }
}
