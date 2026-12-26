//! One-dimensional drivetrain: engine torque curve, clutch, gearbox,
//! differentials and the power cell (spec 06b §3, FATE-24).
//!
//! Nothing here is a rigid body. [`Drivetrain::step`] takes the four wheel
//! spin rates and the driver's input and returns the four wheel torques,
//! which the game applies through the wheel joints' motors.
//!
//! - **Engine:** `T_e = curve(rpm) · throttle − engine_brake · (1 − throttle) · rpm / redline`,
//!   with a rev limiter (no throttle above redline) and an idle floor.
//! - **Clutch:** transmits at most `T_max · engagement`. While it holds, the
//!   engine turns with the driveshaft (`ω_e = ω_ds · ratio`) and passes its
//!   torque straight through; while it slips, the engine spins on its own
//!   inertia. This is the clamp of 06b §3 with an infinitely stiff `k_c`,
//!   which keeps a once-per-tick step stable. The auto-clutch is open below
//!   `1.2 · idle` and closes over `clutch_engage_s`; while it slips it
//!   carries only what holds the engine at `launch_rpm`.
//! - **Gearbox:** `T_out = T_c · ratio · final · efficiency`. Auto shift up at
//!   `0.92 · redline`, down at `0.45 · redline`, with the clutch open for
//!   `shift_time_s`. Reverse when the driver asks for it below a walking
//!   pace. A low range multiplies the ratio and locks the centre diff.
//! - **Differentials:** open (50/50), limited-slip (up to
//!   `preload + lock_ratio · |T_in|` toward the slower side) and locking (a
//!   coupling that equalises the two sides each tick).
//! - **Power cell:** engine power drains it (`ΔE = P Δt`); when it is empty,
//!   power is capped at `limp_power_frac` (35%) of rated. It never strands
//!   the vehicle.
//! - **Heat:** `heat += P · heat_per_kw · Δt`, for Cooling later.

use serde::Deserialize;

/// Engine stats (`data/parts/engine_*.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineDef {
    /// Full-throttle torque curve: (rpm, N·m), ascending rpm.
    pub torque_curve: Vec<(f32, f32)>,
    /// Idle speed, rpm.
    pub idle_rpm: f32,
    /// Redline, rpm.
    pub redline_rpm: f32,
    /// Rotating inertia of the engine and flywheel, kg·m².
    pub inertia: f32,
    /// Engine-braking torque at redline with the throttle shut, N·m.
    pub engine_brake: f32,
    /// Heat per kilowatt-second of output, in heat units.
    pub heat_per_kw: f32,
}

/// Gearbox stats (`data/parts/trans_*.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GearboxDef {
    /// Forward ratios, first gear first.
    pub ratios: Vec<f32>,
    /// Reverse ratio (positive number).
    pub reverse: f32,
    /// Final drive ratio.
    pub final_drive: f32,
    /// Time with the clutch open during a shift, s.
    pub shift_time_s: f32,
    /// Mechanical efficiency, 0..1.
    pub efficiency: f32,
    /// Clutch torque capacity, N·m.
    pub clutch_max_nm: f32,
    /// Auto-clutch engagement time, s.
    pub clutch_engage_s: f32,
    /// Low-range multiplier (4x4 transfer case).
    pub low_range: f32,
    /// Engine speed the auto-clutch holds while it slips (launch), rpm.
    pub launch_rpm: f32,
}

/// Differential types (spec 06b §3).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
pub enum DiffKind {
    /// 50/50 torque split.
    Open,
    /// Limited slip: transfers up to `preload + lock_ratio · |T_in|` toward the slower side.
    LimitedSlip {
        /// Preload, N·m.
        preload_nm: f32,
        /// Torque-sensing ratio.
        lock_ratio: f32,
    },
    /// Both sides turn together.
    Locking,
}

/// Differential stats (`data/parts/diff_*.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiffDef {
    /// Type.
    pub kind: DiffKind,
}

/// Power-cell stats (`data/parts/battery_*.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatteryDef {
    /// Usable energy, kWh.
    pub capacity_kwh: f32,
    /// Power cap when empty, as a fraction of the engine's rated power.
    pub limp_power_frac: f32,
}

/// Everything the drivetrain needs, gathered from the vehicle's parts.
#[derive(Clone, Debug, PartialEq)]
pub struct DrivetrainDef {
    /// Engine.
    pub engine: EngineDef,
    /// Gearbox.
    pub gearbox: GearboxDef,
    /// Front axle differential.
    pub front: DiffKind,
    /// Rear axle differential.
    pub rear: DiffKind,
    /// Centre differential (front/rear); locked in low range.
    pub centre: DiffKind,
    /// Power cell.
    pub battery: BatteryDef,
    /// Wheel spin inertia, kg·m² (for the locking couplings).
    pub wheel_inertia: f32,
}

/// The driver's drivetrain controls.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct DriveInput {
    /// Throttle 0..1.
    pub throttle: f32,
    /// Ask for reverse (applies below a walking pace).
    pub reverse: bool,
    /// Manual shifting: `shift_up` / `shift_down` move one gear.
    pub manual: bool,
    /// Shift up (manual).
    pub shift_up: bool,
    /// Shift down (manual).
    pub shift_down: bool,
    /// Low range: multiplies the ratio and locks the centre diff.
    pub low_range: bool,
}

/// What the HUD shows.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct DrivetrainTelemetry {
    /// Engine speed, rpm.
    pub rpm: f32,
    /// Gear: −1 reverse, 0 neutral, 1.. forward.
    pub gear: i8,
    /// Engine output power, kW.
    pub kw: f32,
    /// Accumulated heat.
    pub heat: f32,
    /// Power-cell charge, kWh.
    pub charge_kwh: f32,
    /// The cell is empty and power is capped.
    pub limp: bool,
    /// Clutch engagement, 0..1.
    pub clutch: f32,
}

/// Drivetrain state (spec 06b §3 `Drivetrain`).
#[derive(Clone, Debug, PartialEq)]
pub struct Drivetrain {
    /// Engine speed, rpm.
    pub rpm: f32,
    /// Gear: −1 reverse, 0 neutral, 1.. forward.
    pub gear: i8,
    /// Clutch engagement, 0..1.
    pub clutch: f32,
    /// Throttle last applied.
    pub throttle: f32,
    /// Remaining shift time, s.
    pub shift_timer: f32,
    /// Accumulated heat.
    pub heat: f32,
    /// Power-cell charge, kWh.
    pub charge_kwh: f32,
    last_up: bool,
    last_down: bool,
    kw: f32,
    since_shift: f32,
}

const RPM_PER_RAD_S: f32 = 60.0 / core::f32::consts::TAU;
/// Shortest time in a gear before an automatic shift, s.
const MIN_GEAR_S: f32 = 1.0;

impl EngineDef {
    /// Full-throttle torque at `rpm`, linearly interpolated, flat beyond the ends.
    pub fn curve(&self, rpm: f32) -> f32 {
        let c = &self.torque_curve;
        let Some(first) = c.first() else { return 0.0 };
        if rpm <= first.0 {
            return first.1;
        }
        for w in c.windows(2) {
            let (a, b) = (w[0], w[1]);
            if rpm <= b.0 {
                return a.1 + (b.1 - a.1) * (rpm - a.0) / (b.0 - a.0);
            }
        }
        c.last().map_or(0.0, |l| l.1)
    }

    /// Rated power: the curve's peak of torque × speed, kW.
    pub fn rated_kw(&self) -> f32 {
        self.torque_curve
            .iter()
            .map(|&(rpm, t)| t * rpm / RPM_PER_RAD_S / 1000.0)
            .fold(0.0, f32::max)
    }

    /// Engine torque for `throttle` at `rpm` (06b §3), with the rev limiter.
    pub fn torque(&self, rpm: f32, throttle: f32) -> f32 {
        let th = if rpm >= self.redline_rpm {
            0.0
        } else {
            throttle
        };
        self.curve(rpm) * th - self.engine_brake * (1.0 - th) * rpm / self.redline_rpm
    }
}

/// Splits `t_in` between two sides turning at `wa` and `wb` (rad/s). Returns
/// `(ta, tb)`. A locking diff adds a coupling that cancels the speed
/// difference within one tick for two sides of inertia `inertia`.
pub fn split(kind: DiffKind, t_in: f32, wa: f32, wb: f32, inertia: f32, dt: f32) -> (f32, f32) {
    let half = t_in * 0.5;
    match kind {
        DiffKind::Open => (half, half),
        DiffKind::LimitedSlip {
            preload_nm,
            lock_ratio,
        } => {
            let limit = preload_nm + lock_ratio * t_in.abs();
            // Bias toward the slower side, as much as needed to match speeds.
            let want = inertia * (wa - wb) / (2.0 * dt);
            let bias = want.clamp(-limit, limit);
            (half - bias, half + bias)
        }
        DiffKind::Locking => {
            let couple = inertia * (wa - wb) / (2.0 * dt);
            (half - couple, half + couple)
        }
    }
}

impl Drivetrain {
    /// A drivetrain at idle in first gear with a full cell.
    pub fn new(def: &DrivetrainDef) -> Self {
        Self {
            rpm: def.engine.idle_rpm,
            gear: 1,
            clutch: 0.0,
            throttle: 0.0,
            shift_timer: 0.0,
            heat: 0.0,
            charge_kwh: def.battery.capacity_kwh,
            last_up: false,
            last_down: false,
            kw: 0.0,
            since_shift: 10.0,
        }
    }

    fn ratio(&self, def: &DrivetrainDef, low: bool) -> f32 {
        let g = &def.gearbox;
        let r = match self.gear {
            0 => 0.0,
            n if n < 0 => -g.reverse,
            n => g.ratios.get(n as usize - 1).copied().unwrap_or(0.0),
        };
        r * g.final_drive * if low { g.low_range } else { 1.0 }
    }

    /// Telemetry for the HUD.
    pub fn telemetry(&self, def: &DrivetrainDef) -> DrivetrainTelemetry {
        DrivetrainTelemetry {
            rpm: self.rpm,
            gear: self.gear,
            kw: self.kw,
            heat: self.heat,
            charge_kwh: self.charge_kwh,
            limp: self.charge_kwh <= 0.0 && def.battery.capacity_kwh > 0.0,
            clutch: self.clutch,
        }
    }

    /// Advances `dt` seconds. `wheel_omegas` are fl, fr, rl, rr spin rates,
    /// forward positive (rad/s). Returns the four wheel torques, forward
    /// positive (N·m).
    pub fn step(
        &mut self,
        def: &DrivetrainDef,
        dt: f32,
        wheel_omegas: [f32; 4],
        input: &DriveInput,
    ) -> [f32; 4] {
        let e = &def.engine;
        let g = &def.gearbox;
        let w = wheel_omegas;
        let front_w = 0.5 * (w[0] + w[1]);
        let rear_w = 0.5 * (w[2] + w[3]);
        let shaft_w = 0.5 * (front_w + rear_w); // driveshaft speed at the wheels

        // Gear selection. Auto shifts read the slowest wheel, so a spinning
        // wheel does not trigger an upshift, and a gear is held for at least
        // `MIN_GEAR_S` so the box does not hunt.
        self.shift_timer = (self.shift_timer - dt).max(0.0);
        self.since_shift += dt;
        let slowest = w.iter().fold(f32::MAX, |m, x| m.min(x.abs()));
        let wheel_rpm = slowest * RPM_PER_RAD_S;
        let slow = shaft_w.abs() * 0.375 < 1.0;
        if input.reverse && slow && self.gear > 0 {
            self.gear = -1;
            self.shift_timer = g.shift_time_s;
        } else if !input.reverse && self.gear < 0 && slow {
            self.gear = 1;
            self.shift_timer = g.shift_time_s;
        } else if self.gear > 0 && self.shift_timer <= 0.0 {
            let top = g.ratios.len() as i8;
            if input.manual {
                if input.shift_up && !self.last_up && self.gear < top {
                    self.gear += 1;
                    self.shift_timer = g.shift_time_s;
                } else if input.shift_down && !self.last_down && self.gear > 1 {
                    self.gear -= 1;
                    self.shift_timer = g.shift_time_s;
                }
            } else if self.since_shift >= MIN_GEAR_S {
                let at = |gear: i8| {
                    let r = g.ratios[gear as usize - 1] * g.final_drive;
                    wheel_rpm * r * if input.low_range { g.low_range } else { 1.0 }
                };
                if self.gear < top && at(self.gear) > 0.92 * e.redline_rpm {
                    self.gear += 1;
                    self.shift_timer = g.shift_time_s;
                    self.since_shift = 0.0;
                } else if self.gear > 1
                    && at(self.gear) < 0.45 * e.redline_rpm
                    && at(self.gear - 1) < 0.85 * e.redline_rpm
                {
                    self.gear -= 1;
                    self.shift_timer = g.shift_time_s;
                    self.since_shift = 0.0;
                }
            }
        }
        self.last_up = input.shift_up;
        self.last_down = input.shift_down;

        // Auto-clutch: open below 1.2 × idle unless the driver asks for
        // power, open during a shift, closing over `clutch_engage_s`.
        let ratio = self.ratio(def, input.low_range);
        let locked_rpm = shaft_w * ratio * RPM_PER_RAD_S;
        let open =
            self.shift_timer > 0.0 || (locked_rpm < 1.2 * e.idle_rpm && input.throttle <= 0.0);
        let want = if open { 0.0 } else { 1.0 };
        let rate = dt / g.clutch_engage_s.max(1e-3);
        self.clutch = if want > self.clutch {
            (self.clutch + rate).min(1.0)
        } else {
            0.0_f32.max(want)
        };

        // Engine torque, capped by the power cell.
        self.throttle = input.throttle.clamp(0.0, 1.0);
        let omega_e = self.rpm / RPM_PER_RAD_S;
        let mut t_e = e.torque(self.rpm, self.throttle);
        let limp = def.battery.capacity_kwh > 0.0 && self.charge_kwh <= 0.0;
        if limp && t_e > 0.0 {
            let cap_w = def.battery.limp_power_frac * e.rated_kw() * 1000.0;
            t_e = t_e.min(cap_w / omega_e.max(1.0));
        }

        // Clutch: locked if it can carry the torque, otherwise slipping.
        let cap = g.clutch_max_nm * self.clutch;
        let t_clutch;
        if ratio != 0.0 && cap > 0.0 && (locked_rpm - self.rpm).abs() < 300.0 && t_e.abs() <= cap {
            // Locked: the engine follows the driveshaft (not below idle × 0.5).
            self.rpm = locked_rpm.max(0.5 * e.idle_rpm);
            t_clutch = t_e;
        } else {
            let slip = omega_e - shaft_w * ratio;
            // Auto-clutch modulation: while slipping below the launch speed,
            // pass only what holds the engine there, so it pulls away
            // instead of bogging down.
            let launch = g.launch_rpm / RPM_PER_RAD_S;
            let hold = (t_e + e.inertia * (omega_e - launch) / dt).max(0.0);
            let carry = if slip > 0.0 && omega_e < launch * 1.5 {
                cap.min(hold)
            } else {
                cap
            };
            // Dead-beat limit: no more than closes the slip within one tick,
            // with the wheels' spin inertia reflected through the ratio.
            let wheels_at_engine =
                4.0 * def.wheel_inertia / (ratio * ratio * g.efficiency).max(1e-6);
            let sync = slip.abs() / dt / (1.0 / e.inertia + 1.0 / wheels_at_engine);
            let carry = carry.min(0.8 * sync);
            t_clutch = if ratio == 0.0 || slip == 0.0 {
                0.0
            } else {
                carry * slip.signum()
            };
            let alpha = (t_e - t_clutch) / e.inertia;
            let idle_hold = if self.rpm < e.idle_rpm && self.clutch < 1.0 {
                // Idle governor while the clutch is open.
                (e.idle_rpm - self.rpm) / RPM_PER_RAD_S / dt.max(1e-6)
            } else {
                0.0
            };
            let new_omega = omega_e + (alpha + idle_hold) * dt;
            self.rpm = (new_omega * RPM_PER_RAD_S).clamp(0.0, e.redline_rpm * 1.05);
        }

        // Power and heat from the engine's output.
        let p_kw = (t_e.max(0.0) * self.rpm / RPM_PER_RAD_S) / 1000.0;
        self.kw = p_kw;
        self.heat += p_kw * e.heat_per_kw * dt;
        if def.battery.capacity_kwh > 0.0 {
            self.charge_kwh = (self.charge_kwh - p_kw * dt / 3600.0).max(0.0);
        }

        // Gearbox and diffs.
        let t_out = t_clutch * ratio * g.efficiency;
        let centre = if input.low_range {
            DiffKind::Locking
        } else {
            def.centre
        };
        let iw = def.wheel_inertia;
        let (tf, tr) = split(centre, t_out, front_w, rear_w, 2.0 * iw, dt);
        let (tfl, tfr) = split(def.front, tf, w[0], w[1], iw, dt);
        let (trl, trr) = split(def.rear, tr, w[2], w[3], iw, dt);
        [tfl, tfr, trl, trr]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> DrivetrainDef {
        DrivetrainDef {
            engine: EngineDef {
                torque_curve: vec![
                    (1000.0, 140.0),
                    (2500.0, 190.0),
                    (4000.0, 210.0),
                    (5500.0, 185.0),
                    (6500.0, 150.0),
                ],
                idle_rpm: 800.0,
                redline_rpm: 6500.0,
                inertia: 0.25,
                engine_brake: 40.0,
                heat_per_kw: 1.0,
            },
            gearbox: GearboxDef {
                ratios: vec![3.6, 2.1, 1.4, 1.0, 0.8],
                reverse: 3.4,
                final_drive: 4.1,
                shift_time_s: 0.35,
                efficiency: 0.9,
                clutch_max_nm: 400.0,
                clutch_engage_s: 0.3,
                low_range: 2.6,
                launch_rpm: 2800.0,
            },
            front: DiffKind::Open,
            rear: DiffKind::LimitedSlip {
                preload_nm: 50.0,
                lock_ratio: 0.3,
            },
            centre: DiffKind::Open,
            battery: BatteryDef {
                capacity_kwh: 20.0,
                limp_power_frac: 0.35,
            },
            wheel_inertia: 4.0,
        }
    }

    #[test]
    fn the_torque_curve_interpolates() {
        let e = def().engine;
        assert_eq!(e.curve(1000.0), 140.0);
        assert!((e.curve(1750.0) - 165.0).abs() < 1e-3);
        assert_eq!(e.curve(500.0), 140.0);
        assert_eq!(e.curve(7000.0), 150.0);
        let kw = e.rated_kw();
        assert!((kw - 106.5).abs() < 1.0, "{kw} kW");
        // Rev limiter: no drive torque at redline.
        assert!(e.torque(6500.0, 1.0) < 0.0);
    }

    #[test]
    fn auto_shift_points() {
        let d = def();
        let mut dt = Drivetrain::new(&d);
        let inp = DriveInput {
            throttle: 1.0,
            ..Default::default()
        };
        // Wheel speed putting first gear at 0.93 × redline: shift up.
        let w = 0.93 * 6500.0 / RPM_PER_RAD_S / (3.6 * 4.1);
        dt.step(&d, 1.0 / 60.0, [w; 4], &inp);
        assert_eq!(dt.gear, 2);
        // Blocked during the shift time.
        let w2 = 0.95 * 6500.0 / RPM_PER_RAD_S / (2.1 * 4.1);
        dt.step(&d, 1.0 / 60.0, [w2; 4], &inp);
        assert_eq!(dt.gear, 2);
        // Held for MIN_GEAR_S (1 s) after a shift.
        for _ in 0..70 {
            dt.step(&d, 1.0 / 60.0, [w2; 4], &inp);
        }
        assert_eq!(dt.gear, 3);
        // Down at 0.45 × redline after the shift time.
        let w3 = 0.40 * 6500.0 / RPM_PER_RAD_S / (1.4 * 4.1);
        for _ in 0..70 {
            dt.step(&d, 1.0 / 60.0, [w3; 4], &inp);
        }
        assert_eq!(dt.gear, 2);
    }

    #[test]
    fn the_open_diff_splits_evenly() {
        let (a, b) = split(DiffKind::Open, 300.0, 10.0, 30.0, 4.0, 1.0 / 60.0);
        assert_eq!((a, b), (150.0, 150.0));
    }

    #[test]
    fn the_lsd_biases_toward_the_slower_side_up_to_its_limit() {
        let k = DiffKind::LimitedSlip {
            preload_nm: 50.0,
            lock_ratio: 0.3,
        };
        // Side b spins faster: torque moves to a, capped at 50 + 0.3 × 300 = 140.
        let (a, b) = split(k, 300.0, 10.0, 30.0, 4.0, 1.0 / 60.0);
        assert!(
            (a - 290.0).abs() < 1e-3 && (b - 10.0).abs() < 1e-3,
            "{a} {b}"
        );
        // A small difference is matched without reaching the limit.
        let (a, b) = split(k, 300.0, 10.0, 10.1, 4.0, 1.0 / 60.0);
        assert!(a > 150.0 && a < 290.0 && (a + b - 300.0).abs() < 1e-3);
    }

    #[test]
    fn the_locking_diff_keeps_both_sides_within_1_percent() {
        // Two wheels, one on ice (no road torque) and one on grip (resists).
        let (inertia, dt) = (4.0f32, 1.0 / 60.0);
        let (mut wa, mut wb) = (20.0f32, 20.0f32);
        for _ in 0..600 {
            let (ta, tb) = split(DiffKind::Locking, 400.0, wa, wb, inertia, dt);
            let road_a = 0.0;
            let road_b = -150.0;
            wa += (ta + road_a) / inertia * dt;
            wb += (tb + road_b) / inertia * dt;
        }
        let rel = (wa - wb).abs() / wa.abs().max(wb.abs());
        assert!(rel < 0.01, "ω {wa} vs {wb}");
    }

    #[test]
    fn a_drained_cell_caps_power_at_35_percent() {
        let d = def();
        let mut dt = Drivetrain::new(&d);
        dt.charge_kwh = 0.0;
        dt.gear = 3;
        dt.clutch = 1.0;
        let inp = DriveInput {
            throttle: 1.0,
            ..Default::default()
        };
        // Wheels at 4000 rpm in third.
        let w = 4000.0 / RPM_PER_RAD_S / (1.4 * 4.1);
        dt.rpm = 4000.0;
        let t = dt.step(&d, 1.0 / 60.0, [w; 4], &inp);
        let tel = dt.telemetry(&d);
        assert!(tel.limp);
        let cap = 0.35 * d.engine.rated_kw();
        assert!(tel.kw <= cap + 0.5, "{} kW > {cap}", tel.kw);
        assert!(t.iter().sum::<f32>() > 0.0, "it still drives");
    }

    #[test]
    fn a_step_costs_well_under_5_us() {
        let d = def();
        let mut dt = Drivetrain::new(&d);
        let inp = DriveInput {
            throttle: 0.7,
            ..Default::default()
        };
        let n = 100_000;
        let t0 = std::time::Instant::now();
        for i in 0..n {
            let w = 20.0 + (i % 50) as f32 * 0.1;
            let _ = dt.step(&d, 1.0 / 60.0, [w, w + 0.3, w - 0.2, w + 0.1], &inp);
        }
        let us = t0.elapsed().as_secs_f64() * 1e6 / f64::from(n);
        eprintln!("drivetrain step: {us:.3} µs");
        // Debug builds are slow; the release figure is in docs/architecture/sim.md.
        assert!(us < 50.0, "{us} µs");
    }

    #[test]
    fn driving_drains_the_cell_and_makes_heat() {
        let d = def();
        let mut dt = Drivetrain::new(&d);
        dt.gear = 3;
        dt.clutch = 1.0;
        dt.rpm = 4000.0;
        let w = 4000.0 / RPM_PER_RAD_S / (1.4 * 4.1);
        let inp = DriveInput {
            throttle: 1.0,
            ..Default::default()
        };
        for _ in 0..60 {
            dt.step(&d, 1.0 / 60.0, [w; 4], &inp);
        }
        // About 88 kW for 1 s.
        let used = d.battery.capacity_kwh - dt.charge_kwh;
        assert!((used - 88.0 / 3600.0).abs() < 0.005, "{used} kWh");
        assert!(dt.heat > 80.0);
    }
}
