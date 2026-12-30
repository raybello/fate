//! Remote vehicle interpolation with local part wobble (FATE-58, spec 07b
//! §5). Display only: nothing here feeds back into simulated state.
//!
//! - [`InterpClock`] turns snapshot arrivals into the drawn time: the
//!   server's time less a delay of 2.5 snapshot intervals (about 83 ms at
//!   30 Hz), adapting between 2 and 4 to the p95 arrival jitter of the last
//!   2 s plus one interval.
//! - [`InterpBuffer`] holds one entity's recent states and evaluates them at
//!   the drawn time: Hermite curves for position (using the snapshot
//!   velocities), slerp for rotation. Past the newest it extrapolates for up
//!   to 150 ms, then holds. Pose-only records (tier 3) interpolate linearly.
//! - [`Wobble`] and [`LoosePart`] make a remote vehicle look alive: the body
//!   leans on a spring-damper driven by its acceleration, and loose parts
//!   swing as pendulums. Wheels take the snapshot's spin, steer and
//!   compression.
//! - [`Debris`] is the cosmetic body of a part that came off.
//! - [`RemoteVehicles`] ties it together for one connection.

use std::collections::{BTreeMap, VecDeque};

use fate_core::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::config::{MAX_WHEELS, NetConfig};
use crate::entity::{EntityKind, NetEntity, NetId, WheelState};
use crate::predict::TICK_US;

/// `data/interp.ron`, built in.
pub const INTERP_FILE: (&str, &str) = ("data/interp.ron", include_str!("../../../data/interp.ron"));

/// The suspension wobble's spring.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WobbleConfig {
    /// Natural frequency, Hz.
    pub frequency_hz: f32,
    /// Damping ratio (1 is critical).
    pub damping_ratio: f32,
    /// Lean per m/s² of acceleration, rad.
    pub lean_per_ms2: f32,
    /// Largest lean, rad.
    pub max_lean_rad: f32,
}

/// Loose-part pendulums.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LooseConfig {
    /// Gravity, m/s².
    pub gravity: f32,
    /// Velocity lost per second, as a share.
    pub damping: f32,
    /// Largest swing, rad.
    pub max_swing_rad: f32,
}

/// Everything in `data/interp.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InterpConfig {
    /// Samples kept per entity.
    pub buffer_len: usize,
    /// Starting delay, snapshot intervals.
    pub target_delay_intervals: f64,
    /// Smallest delay.
    pub min_delay_intervals: f64,
    /// Largest delay.
    pub max_delay_intervals: f64,
    /// Window of the jitter measurement, s.
    pub jitter_window_s: f64,
    /// Fastest change of the delay, intervals per second.
    pub delay_slew_per_s: f64,
    /// Longest extrapolation, ms.
    pub extrapolate_ms: f64,
    /// Suspension wobble.
    pub wobble: WobbleConfig,
    /// Loose parts.
    pub loose: LooseConfig,
    /// How long debris lives, s.
    pub debris_lifetime_s: f32,
}

impl InterpConfig {
    /// Parses a config.
    pub fn from_ron(text: &str) -> Result<Self, String> {
        let c: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if !(c.min_delay_intervals <= c.target_delay_intervals
            && c.target_delay_intervals <= c.max_delay_intervals)
            || c.buffer_len < 4
        {
            return Err("min ≤ target ≤ max delay, and buffer_len ≥ 4".into());
        }
        Ok(c)
    }

    /// The built-in `data/interp.ron`.
    pub fn builtin() -> Self {
        Self::from_ron(INTERP_FILE.1).expect("data/interp.ron is valid")
    }
}

/// One received state, in display units.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Sample {
    /// Server tick.
    pub tick: u32,
    /// Absolute position, m.
    pub pos: [f64; 3],
    /// Orientation.
    pub rot: Quat,
    /// Linear velocity, m/s (if the record carried one).
    pub vel: Vec3,
    /// Angular velocity, rad/s.
    pub ang: Vec3,
    /// The record's detail level carried velocities.
    pub has_velocity: bool,
    /// Wheels in use.
    pub wheel_count: u8,
    /// Wheels.
    pub wheels: [WheelState; MAX_WHEELS],
    /// Detached-parts mask.
    pub detached: u32,
}

impl Sample {
    /// From a decoded record at `tick`.
    pub fn from_entity(tick: u32, e: &NetEntity, cfg: &NetConfig) -> Self {
        let s = e.dequantise(cfg);
        let p = |a: usize| {
            s.pos.chunk[a] as f64 * f64::from(fate_core::CHUNK_SIZE) + f64::from(s.pos.local[a])
        };
        Self {
            tick,
            pos: [p(0), p(1), p(2)],
            rot: s.rot,
            vel: s.lin_vel,
            ang: s.ang_vel,
            has_velocity: cfg.detail[usize::from(e.detail)].velocity,
            wheel_count: s.wheel_count,
            wheels: s.wheels,
            detached: s.detached,
        }
    }
}

/// How an evaluated pose was made.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Between two snapshots.
    Interpolated,
    /// Past the newest, along its velocity.
    Extrapolated,
    /// Past the extrapolation limit, or before the oldest: held still.
    Held,
}

/// An entity's pose at the drawn time.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Evaluated {
    /// Position, m.
    pub pos: [f64; 3],
    /// Orientation.
    pub rot: Quat,
    /// Velocity, m/s.
    pub vel: Vec3,
    /// Angular velocity, rad/s.
    pub ang: Vec3,
    /// Wheels in use.
    pub wheel_count: u8,
    /// Wheels.
    pub wheels: [WheelState; MAX_WHEELS],
    /// How it was made.
    pub mode: Mode,
}

fn wrap_pi(a: f32) -> f32 {
    let t = core::f32::consts::TAU;
    (a + core::f32::consts::PI).rem_euclid(t) - core::f32::consts::PI
}

fn integrate_rot(rot: Quat, ang: Vec3, dt: f32) -> Quat {
    let a = ang * dt;
    let angle = a.length();
    if angle < 1e-9 {
        rot
    } else {
        (Quat::from_axis_angle(a / angle, angle) * rot).normalize()
    }
}

/// One entity's recent states, oldest first.
#[derive(Clone, Debug, Default)]
pub struct InterpBuffer {
    samples: VecDeque<Sample>,
}

impl InterpBuffer {
    /// Adds a state, in tick order (late arrivals slot in; duplicates go).
    pub fn push(&mut self, s: Sample, cap: usize) {
        match self.samples.binary_search_by_key(&s.tick, |x| x.tick) {
            Ok(_) => return,
            Err(i) => self.samples.insert(i, s),
        }
        while self.samples.len() > cap {
            self.samples.pop_front();
        }
    }

    /// The newest state.
    pub fn newest(&self) -> Option<&Sample> {
        self.samples.back()
    }

    /// Samples held.
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// No samples.
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// The pose at fractional server tick `t`.
    pub fn evaluate(&self, t: f64, cfg: &InterpConfig) -> Option<Evaluated> {
        let first = self.samples.front()?;
        let last = self.samples.back()?;
        if t <= f64::from(first.tick) {
            return Some(held(first, first.pos, first.rot));
        }
        if t >= f64::from(last.tick) {
            let dt = ((t - f64::from(last.tick)) * TICK_US / 1e6).min(cfg.extrapolate_ms / 1000.0);
            // Pose-only records (tier 3) carry no velocity: estimate it from
            // the last two.
            let vel = if last.has_velocity {
                last.vel
            } else if self.samples.len() >= 2 {
                let prev = &self.samples[self.samples.len() - 2];
                let h = f64::from(last.tick - prev.tick) * TICK_US / 1e6;
                Vec3::new(
                    ((last.pos[0] - prev.pos[0]) / h) as f32,
                    ((last.pos[1] - prev.pos[1]) / h) as f32,
                    ((last.pos[2] - prev.pos[2]) / h) as f32,
                )
            } else {
                return Some(held(last, last.pos, last.rot));
            };
            // With velocities in the last two, their change gives the
            // acceleration, so a turning vehicle keeps turning.
            let acc = match self.samples.len() {
                n if n >= 2 && last.has_velocity && self.samples[n - 2].has_velocity => {
                    let prev = &self.samples[n - 2];
                    let h = f64::from(last.tick - prev.tick) * TICK_US / 1e6;
                    (last.vel - prev.vel) / h as f32
                }
                _ => Vec3::ZERO,
            };
            let half_dt2 = 0.5 * dt * dt;
            let pos = [
                last.pos[0] + f64::from(vel.x) * dt + f64::from(acc.x) * half_dt2,
                last.pos[1] + f64::from(vel.y) * dt + f64::from(acc.y) * half_dt2,
                last.pos[2] + f64::from(vel.z) * dt + f64::from(acc.z) * half_dt2,
            ];
            let vel = vel + acc * dt as f32;
            let rot = integrate_rot(last.rot, last.ang, dt as f32);
            let mode = if (t - f64::from(last.tick)) * TICK_US / 1000.0 > cfg.extrapolate_ms {
                Mode::Held
            } else {
                Mode::Extrapolated
            };
            return Some(Evaluated {
                pos,
                rot,
                vel: if mode == Mode::Held { Vec3::ZERO } else { vel },
                ang: if mode == Mode::Held {
                    Vec3::ZERO
                } else {
                    last.ang
                },
                wheel_count: last.wheel_count,
                wheels: last.wheels,
                mode,
            });
        }
        let i = self.samples.partition_point(|s| f64::from(s.tick) <= t);
        let (a, b) = (&self.samples[i - 1], &self.samples[i]);
        let span = f64::from(b.tick - a.tick);
        let u = (t - f64::from(a.tick)) / span;
        let h = span * TICK_US / 1e6; // seconds
        let (pos, vel) = if a.has_velocity && b.has_velocity {
            // Cubic Hermite with the snapshot velocities as tangents.
            let (u2, u3) = (u * u, u * u * u);
            let (h00, h10, h01, h11) = (
                2.0 * u3 - 3.0 * u2 + 1.0,
                u3 - 2.0 * u2 + u,
                -2.0 * u3 + 3.0 * u2,
                u3 - u2,
            );
            let (d00, d10, d01, d11) = (
                6.0 * u2 - 6.0 * u,
                3.0 * u2 - 4.0 * u + 1.0,
                -6.0 * u2 + 6.0 * u,
                3.0 * u2 - 2.0 * u,
            );
            let mut p = [0.0; 3];
            let mut v = [0.0f32; 3];
            for k in 0..3 {
                let (v0, v1) = (f64::from(a.vel[k]), f64::from(b.vel[k]));
                p[k] = h00 * a.pos[k] + h10 * h * v0 + h01 * b.pos[k] + h11 * h * v1;
                v[k] = ((d00 * a.pos[k] + d10 * h * v0 + d01 * b.pos[k] + d11 * h * v1) / h) as f32;
            }
            (p, Vec3::from_array(v))
        } else {
            let mut p = [0.0; 3];
            let mut v = [0.0f32; 3];
            for k in 0..3 {
                p[k] = a.pos[k] + (b.pos[k] - a.pos[k]) * u;
                v[k] = ((b.pos[k] - a.pos[k]) / h) as f32;
            }
            (p, Vec3::from_array(v))
        };
        let rot = a.rot.slerp(b.rot, u as f32);
        let uf = u as f32;
        let mut wheels = b.wheels;
        let n = usize::from(a.wheel_count.min(b.wheel_count));
        for (w, (wa, wb)) in wheels
            .iter_mut()
            .zip(a.wheels.iter().zip(&b.wheels))
            .take(n)
        {
            *w = WheelState {
                spin: wa.spin + wrap_pi(wb.spin - wa.spin) * uf,
                steer: wa.steer + (wb.steer - wa.steer) * uf,
                compression_m: wa.compression_m + (wb.compression_m - wa.compression_m) * uf,
            };
        }
        Some(Evaluated {
            pos,
            rot,
            vel,
            ang: a.ang.lerp(b.ang, uf),
            wheel_count: b.wheel_count,
            wheels,
            mode: Mode::Interpolated,
        })
    }
}

fn held(s: &Sample, pos: [f64; 3], rot: Quat) -> Evaluated {
    Evaluated {
        pos,
        rot,
        vel: Vec3::ZERO,
        ang: Vec3::ZERO,
        wheel_count: s.wheel_count,
        wheels: s.wheels,
        mode: Mode::Held,
    }
}

/// The drawn time, from snapshot arrivals.
#[derive(Clone, Debug)]
pub struct InterpClock {
    cfg: InterpConfig,
    interval_ticks: f64,
    arrivals: VecDeque<(u64, u32)>,
    base_us: Option<f64>,
    delay: f64,
    target: f64,
    last_now: Option<u64>,
}

impl InterpClock {
    /// A clock for snapshots every `interval_ticks`.
    pub fn new(cfg: &InterpConfig, interval_ticks: u32) -> Self {
        Self {
            cfg: cfg.clone(),
            interval_ticks: f64::from(interval_ticks),
            arrivals: VecDeque::new(),
            base_us: None,
            delay: cfg.target_delay_intervals,
            target: cfg.target_delay_intervals,
            last_now: None,
        }
    }

    /// A snapshot for `tick` completed at local `arrival_us`.
    pub fn on_snapshot(&mut self, tick: u32, arrival_us: u64) {
        self.arrivals.push_back((arrival_us, tick));
        let window = (self.cfg.jitter_window_s * 1e6) as u64;
        while self
            .arrivals
            .front()
            .is_some_and(|(a, _)| arrival_us.saturating_sub(*a) > window)
        {
            self.arrivals.pop_front();
        }
        // How late each snapshot was against the earliest one in the window.
        let late: Vec<f64> = self
            .arrivals
            .iter()
            .map(|(a, t)| *a as f64 - f64::from(*t) * TICK_US)
            .collect();
        let base = late.iter().cloned().fold(f64::INFINITY, f64::min);
        self.base_us = Some(base);
        if late.len() >= 10 {
            let mut l: Vec<f64> = late.iter().map(|x| x - base).collect();
            l.sort_by(f64::total_cmp);
            let p95 = l[((l.len() - 1) as f64 * 0.95).round() as usize];
            let interval_us = self.interval_ticks * TICK_US;
            self.target = (p95 / interval_us + 1.0)
                .clamp(self.cfg.min_delay_intervals, self.cfg.max_delay_intervals);
        }
    }

    /// Moves the delay towards its target; call once a frame.
    pub fn advance(&mut self, now_us: u64) {
        let dt = self
            .last_now
            .map_or(0.0, |l| now_us.saturating_sub(l) as f64 / 1e6);
        self.last_now = Some(now_us);
        let step = self.cfg.delay_slew_per_s * dt;
        self.delay += (self.target - self.delay).clamp(-step, step);
    }

    /// The current delay, snapshot intervals.
    pub fn delay_intervals(&self) -> f64 {
        self.delay
    }

    /// The server tick to draw at `now_us`, fractional.
    pub fn render_tick(&self, now_us: u64) -> Option<f64> {
        let base = self.base_us?;
        Some((now_us as f64 - base) / TICK_US - self.delay * self.interval_ticks)
    }
}

/// The body's lean on its suspension, a spring-damper per axis.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Wobble {
    /// Lean about the vehicle's X axis, rad.
    pub pitch: f32,
    pitch_v: f32,
    /// Lean about the vehicle's Z axis, rad.
    pub roll: f32,
    roll_v: f32,
}

impl Wobble {
    /// Advances by `dt` with the chassis acceleration in vehicle axes. The
    /// end the vehicle accelerates towards rises: the nose dives under
    /// braking, the body leans out of a turn.
    pub fn step(&mut self, dt: f32, accel_local: Vec3, cfg: &WobbleConfig) {
        let w = core::f32::consts::TAU * cfg.frequency_hz;
        let lim = cfg.max_lean_rad;
        let target_pitch = (-accel_local.z * cfg.lean_per_ms2).clamp(-lim, lim);
        let target_roll = (accel_local.x * cfg.lean_per_ms2).clamp(-lim, lim);
        // Semi-implicit Euler, in substeps of at most 4 ms.
        let n = (dt / 0.004).ceil().max(1.0) as u32;
        let h = dt / n as f32;
        for _ in 0..n {
            for (x, v, t) in [
                (&mut self.pitch, &mut self.pitch_v, target_pitch),
                (&mut self.roll, &mut self.roll_v, target_roll),
            ] {
                *v += (w * w * (t - *x) - 2.0 * cfg.damping_ratio * w * *v) * h;
                *x = (*x + *v * h).clamp(-lim, lim);
            }
        }
    }

    /// The lean as a rotation, applied before the chassis rotation.
    pub fn tilt(&self) -> Quat {
        Quat::from_rotation_x(self.pitch) * Quat::from_rotation_z(self.roll)
    }

    /// How far a point of the body at `(x, z)` in vehicle axes moves up, m.
    pub fn corner_offset(&self, x: f32, z: f32) -> f32 {
        -z * self.pitch.sin() + x * self.roll.sin()
    }
}

/// A part hanging loose (a panel on a damaged hinge, an antenna): a
/// pendulum in two planes, by verlet integration.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LoosePart {
    /// Which part, in assembly order.
    pub part: u16,
    /// Pivot to centre of mass, m.
    pub length_m: f32,
    /// Swing about the vehicle's X and Z axes, rad.
    pub angle: [f32; 2],
    prev: [f32; 2],
}

impl LoosePart {
    /// A part at rest.
    pub fn new(part: u16, length_m: f32) -> Self {
        Self {
            part,
            length_m: length_m.max(0.05),
            angle: [0.0; 2],
            prev: [0.0; 2],
        }
    }

    /// Advances by `dt` with the chassis acceleration in vehicle axes.
    pub fn step(&mut self, dt: f32, accel_local: Vec3, cfg: &LooseConfig) {
        let keep = (1.0 - cfg.damping * dt).clamp(0.0, 1.0);
        let push = [accel_local.z, -accel_local.x];
        for k in 0..2 {
            let a = self.angle[k];
            let acc = (-cfg.gravity * a.sin() - push[k] * a.cos()) / self.length_m;
            let next = a + (a - self.prev[k]) * keep + acc * dt * dt;
            self.prev[k] = a;
            self.angle[k] = next.clamp(-cfg.max_swing_rad, cfg.max_swing_rad);
        }
    }
}

/// A part that came off, drawn but never simulated for real: the server
/// owns where its salvage lies.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Debris {
    /// The vehicle it came from.
    pub vehicle: NetId,
    /// Which part.
    pub part: u16,
    /// Position, m.
    pub pos: [f64; 3],
    /// Velocity, m/s.
    pub vel: Vec3,
    /// Orientation.
    pub rot: Quat,
    /// Spin, rad/s.
    pub ang: Vec3,
    /// Age, s.
    pub age: f32,
}

impl Debris {
    /// Advances by `dt` under gravity, bouncing on `ground(x, z)` (the
    /// height there, if known).
    pub fn step(&mut self, dt: f32, gravity: f32, ground: impl Fn(f64, f64) -> Option<f64>) {
        self.age += dt;
        self.vel.y -= gravity * dt;
        for k in 0..3 {
            self.pos[k] += f64::from(self.vel[k] * dt);
        }
        self.rot = integrate_rot(self.rot, self.ang, dt);
        if let Some(g) = ground(self.pos[0], self.pos[2])
            && self.pos[1] < g
        {
            self.pos[1] = g;
            if self.vel.y < 0.0 {
                self.vel.y *= -0.3;
            }
            self.vel.x *= 0.8;
            self.vel.z *= 0.8;
            self.ang *= 0.8;
        }
    }
}

/// A remote vehicle as drawn.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct RemotePose {
    /// Position, m.
    pub pos: [f64; 3],
    /// Orientation, with the body's lean.
    pub rot: Quat,
    /// The chassis orientation without the lean (for the wheels).
    pub chassis_rot: Quat,
    /// The lean on the suspension.
    pub wobble: Wobble,
    /// Wheels in use.
    pub wheel_count: u8,
    /// Wheels: snapshot spin, steer and compression.
    pub wheels: [WheelState; MAX_WHEELS],
    /// Detached-parts mask.
    pub detached: u32,
    /// How the pose was made.
    pub mode: Mode,
}

/// One remote vehicle: its buffer and its local wobble.
#[derive(Clone, Debug, Default)]
pub struct RemoteVehicleView {
    /// Received states.
    pub buffer: InterpBuffer,
    /// Body lean.
    pub wobble: Wobble,
    /// Loose parts.
    pub loose: Vec<LoosePart>,
    last_vel: Option<Vec3>,
    accel: Vec3,
    detached: u32,
}

impl RemoteVehicleView {
    /// Advances the local wobble by `dt` and returns the pose at `t`.
    pub fn update(&mut self, t: f64, dt: f32, cfg: &InterpConfig) -> Option<RemotePose> {
        let e = self.buffer.evaluate(t, cfg)?;
        if dt > 0.0 {
            if let Some(v0) = self.last_vel {
                // A light low-pass keeps one noisy frame from kicking it.
                let a = (e.vel - v0) / dt;
                self.accel += (a - self.accel) * (dt / 0.05).min(1.0);
            }
            self.last_vel = Some(e.vel);
            let local = e.rot.inverse() * self.accel;
            self.wobble.step(dt, local, &cfg.wobble);
            for l in &mut self.loose {
                l.step(dt, local, &cfg.loose);
            }
        }
        Some(RemotePose {
            pos: e.pos,
            rot: (e.rot * self.wobble.tilt()).normalize(),
            chassis_rot: e.rot,
            wobble: self.wobble,
            wheel_count: e.wheel_count,
            wheels: e.wheels,
            detached: self.detached,
            mode: e.mode,
        })
    }
}

/// Every remote vehicle on one connection.
#[derive(Clone, Debug)]
pub struct RemoteVehicles {
    cfg: InterpConfig,
    /// The drawn time.
    pub clock: InterpClock,
    views: BTreeMap<NetId, RemoteVehicleView>,
    /// Cosmetic debris.
    pub debris: Vec<Debris>,
    drawn_tick: f64,
    /// Samples that arrived after the drawn time had passed their tick, and
    /// were dropped: slotting them in would bend a path already drawn.
    pub too_late: u32,
}

impl RemoteVehicles {
    /// None yet; snapshots every `interval_ticks`.
    pub fn new(cfg: &InterpConfig, interval_ticks: u32) -> Self {
        Self {
            cfg: cfg.clone(),
            clock: InterpClock::new(cfg, interval_ticks),
            views: BTreeMap::new(),
            debris: Vec::new(),
            drawn_tick: f64::NEG_INFINITY,
            too_late: 0,
        }
    }

    /// The records a snapshot part for `tick` carried
    /// ([`crate::session::ClientConn::fresh`]): every vehicle but `own`
    /// takes a sample. Records the part did not carry are no newer than the
    /// last sample, so only these count.
    pub fn on_records(
        &mut self,
        tick: u32,
        records: &[NetEntity],
        own: Option<NetId>,
        cfg: &NetConfig,
    ) {
        // The segment being drawn starts at the newest sample at or before
        // the drawn time; a sample older than that would change it.
        if f64::from(tick) <= self.drawn_tick {
            self.too_late += 1;
            return;
        }
        for e in records
            .iter()
            .filter(|e| e.kind == EntityKind::Vehicle && Some(e.id) != own)
        {
            let v = self.views.entry(e.id).or_default();
            let s = Sample::from_entity(tick, e, cfg);
            v.detached = s.detached;
            v.buffer.push(s, self.cfg.buffer_len);
        }
    }

    /// A snapshot for `tick` completed at `arrival_us`, with the whole
    /// `view`: times the clock and drops the vehicles that left it.
    pub fn on_view(&mut self, tick: u32, view: &[NetEntity], arrival_us: u64) {
        self.clock.on_snapshot(tick, arrival_us);
        self.views
            .retain(|id, _| view.binary_search_by_key(id, |e| e.id).is_ok());
    }

    /// A part came off `vehicle` (the reliable PartDetached event): draws it
    /// as debris leaving at the vehicle's velocity plus `kick`.
    pub fn on_part_detached(
        &mut self,
        vehicle: NetId,
        part: u16,
        offset_local: Vec3,
        kick: Vec3,
        now_us: u64,
    ) {
        let Some(v) = self.views.get_mut(&vehicle) else {
            return;
        };
        let Some(t) = self.clock.render_tick(now_us) else {
            return;
        };
        let Some(e) = v.buffer.evaluate(t, &self.cfg) else {
            return;
        };
        let o = e.rot * offset_local;
        self.debris.push(Debris {
            vehicle,
            part,
            pos: [
                e.pos[0] + f64::from(o.x),
                e.pos[1] + f64::from(o.y),
                e.pos[2] + f64::from(o.z),
            ],
            vel: e.vel + kick,
            rot: e.rot,
            ang: Vec3::new(kick.z, 0.5, -kick.x),
            age: 0.0,
        });
        v.loose.retain(|l| l.part != part);
    }

    /// A part of `vehicle` hangs loose from now on.
    pub fn set_loose(&mut self, vehicle: NetId, part: u16, length_m: f32) {
        if let Some(v) = self.views.get_mut(&vehicle)
            && !v.loose.iter().any(|l| l.part == part)
        {
            v.loose.push(LoosePart::new(part, length_m));
        }
    }

    /// Advances the drawn time to `now_us` (a frame of `dt` seconds) and
    /// calls `out` with every remote vehicle's pose.
    pub fn update(
        &mut self,
        now_us: u64,
        dt: f32,
        ground: impl Fn(f64, f64) -> Option<f64>,
        mut out: impl FnMut(NetId, &RemotePose),
    ) {
        self.clock.advance(now_us);
        let Some(t) = self.clock.render_tick(now_us) else {
            return;
        };
        self.drawn_tick = self.drawn_tick.max(t);
        for (id, v) in &mut self.views {
            if let Some(p) = v.update(t, dt, &self.cfg) {
                out(*id, &p);
            }
        }
        let life = self.cfg.debris_lifetime_s;
        let g = self.cfg.loose.gravity;
        for d in &mut self.debris {
            d.step(dt, g, &ground);
        }
        self.debris.retain(|d| d.age < life);
    }

    /// The view of one vehicle.
    pub fn get(&self, id: NetId) -> Option<&RemoteVehicleView> {
        self.views.get(&id)
    }

    /// Drops vehicle `id` (it turned out to be the client's own).
    pub fn forget(&mut self, id: NetId) {
        self.views.remove(&id);
    }

    /// Vehicle `id`'s pose at server tick `t` from its snapshots: between
    /// two, or past the newest along its velocity (to the extrapolation
    /// limit). Not the drawn time: prediction poses nearby vehicles at the
    /// tick it steps.
    pub fn pose_at(&self, id: NetId, t: f64) -> Option<Evaluated> {
        self.views.get(&id)?.buffer.evaluate(t, &self.cfg)
    }

    /// Vehicles held.
    pub fn len(&self) -> usize {
        self.views.len()
    }

    /// None held.
    pub fn is_empty(&self) -> bool {
        self.views.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(tick: u32, x: f64, vx: f32) -> Sample {
        Sample {
            tick,
            pos: [x, 0.0, 0.0],
            rot: Quat::IDENTITY,
            vel: Vec3::new(vx, 0.0, 0.0),
            ang: Vec3::ZERO,
            has_velocity: true,
            wheel_count: 0,
            wheels: [WheelState::default(); MAX_WHEELS],
            detached: 0,
        }
    }

    #[test]
    fn hermite_is_exact_for_constant_acceleration() {
        let cfg = InterpConfig::builtin();
        let mut b = InterpBuffer::default();
        // x = t² at a = 2 m/s²; samples every 2 ticks.
        for k in 0..6u32 {
            let t = f64::from(k * 2) / 60.0;
            b.push(sample(k * 2, t * t, (2.0 * t) as f32), 32);
        }
        for i in 0..100 {
            let tick = 1.0 + f64::from(i) * 0.08;
            let t = tick / 60.0;
            let e = b.evaluate(tick, &cfg).unwrap();
            assert_eq!(e.mode, Mode::Interpolated);
            assert!((e.pos[0] - t * t).abs() < 1e-6, "{tick}");
        }
    }

    #[test]
    fn past_the_newest_it_extrapolates_150_ms_then_holds() {
        let cfg = InterpConfig::builtin();
        let mut b = InterpBuffer::default();
        b.push(sample(0, 0.0, 10.0), 32);
        b.push(sample(2, 10.0 * 2.0 / 60.0, 10.0), 32);
        let e = b.evaluate(2.0 + 6.0, &cfg).unwrap();
        assert_eq!(e.mode, Mode::Extrapolated);
        assert!((e.pos[0] - (2.0 / 60.0 * 10.0 + 1.0)).abs() < 1e-4);
        let far = b.evaluate(2.0 + 60.0, &cfg).unwrap();
        assert_eq!(far.mode, Mode::Held);
        assert!(
            (far.pos[0] - (2.0 / 60.0 * 10.0 + 1.5)).abs() < 1e-4,
            "{}",
            far.pos[0]
        );
    }

    #[test]
    fn the_delay_grows_with_jitter_and_stays_in_its_range() {
        let cfg = InterpConfig::builtin();
        let mut c = InterpClock::new(&cfg, 2);
        let mut now = 0u64;
        for k in 0..240u32 {
            let tick = k * 2;
            // Every 5th snapshot 60 ms late.
            let late = if k % 5 == 0 { 60_000 } else { 0 };
            c.on_snapshot(tick, (f64::from(tick) * TICK_US) as u64 + 50_000 + late);
            now = (f64::from(tick) * TICK_US) as u64 + 50_000;
            c.advance(now);
        }
        // p95 is the 60 ms lateness, about 1.8 intervals, plus one: 2.8.
        assert!(
            (c.delay_intervals() - 2.8).abs() < 0.1,
            "{}",
            c.delay_intervals()
        );
        let t = c.render_tick(now).unwrap();
        let newest = 239.0 * 2.0;
        assert!((newest - t - 2.8 * 2.0).abs() < 0.3, "{t}");
    }

    #[test]
    fn braking_dips_the_nose_and_it_settles() {
        let cfg = InterpConfig::builtin();
        let mut w = Wobble::default();
        // Braking hard towards −Z while driving +Z: the accel points −Z.
        for _ in 0..30 {
            w.step(1.0 / 60.0, Vec3::new(0.0, 0.0, -8.0), &cfg.wobble);
        }
        assert!(w.pitch > 0.0, "the +Z end goes down: {}", w.pitch);
        assert!(w.corner_offset(0.0, 1.5) < 0.0);
        for _ in 0..600 {
            w.step(1.0 / 60.0, Vec3::ZERO, &cfg.wobble);
        }
        assert!(w.pitch.abs() < 1e-3);
    }

    #[test]
    fn a_loose_part_swings_and_damps() {
        let cfg = InterpConfig::builtin();
        let mut l = LoosePart::new(3, 0.4);
        for _ in 0..20 {
            l.step(1.0 / 60.0, Vec3::new(0.0, 0.0, 6.0), &cfg.loose);
        }
        let kicked = l.angle[0].abs();
        assert!(kicked > 0.1, "{kicked}");
        for _ in 0..900 {
            l.step(1.0 / 60.0, Vec3::ZERO, &cfg.loose);
        }
        assert!(l.angle[0].abs() < kicked * 0.1);
    }

    #[test]
    fn debris_falls_and_rests_on_the_ground() {
        let mut d = Debris {
            vehicle: NetId(1),
            part: 2,
            pos: [0.0, 2.0, 0.0],
            vel: Vec3::new(3.0, 2.0, 0.0),
            rot: Quat::IDENTITY,
            ang: Vec3::ONE,
            age: 0.0,
        };
        for _ in 0..600 {
            d.step(1.0 / 60.0, 9.81, |_, _| Some(0.0));
        }
        assert!(d.pos[1].abs() < 0.05 && d.vel.length() < 0.5, "{:?}", d);
    }
}
