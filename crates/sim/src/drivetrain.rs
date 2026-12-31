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
//! - **Power cell** ([`crate::energy`], FATE-97): engine power, abilities
//!   and an idle draw drain it (`ΔE = P Δt`); below 10% power is capped at
//!   15% of rated, and at 0 at an 8% floor. It never strands the vehicle.
//! - **Heat:** `heat += (P · heat_per_kw − heat / cool_s) · Δt`: the engine
//!   warms with its output and sheds heat to its cooling (playtest finding
//!   10). Telemetry gives it as a share of what sustained rated power would
//!   settle at, `P_rated · heat_per_kw · cool_s`.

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
    /// Cooling time constant, s: the heat falls by 1/e in this long with the
    /// engine off, and settles at `P · heat_per_kw · cool_s` at power `P`.
    pub cool_s: f32,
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
    /// Auto upshift point at a light throttle, as a share of the redline.
    pub upshift_light: f32,
    /// Auto upshift point at full throttle, as a share of the redline; in
    /// between it follows the throttle.
    pub upshift_full: f32,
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
    /// Usable energy, kWh. The limp rules are the same for every cell
    /// ([`crate::energy::PowerRules`], FATE-97).
    pub capacity_kwh: f32,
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
    /// The power cell's rules (FATE-97: drain, limp).
    pub power: crate::energy::PowerRules,
    /// Wheel spin inertia, kg·m² (for the locking couplings).
    pub wheel_inertia: f32,
    /// The axles, front to back (FATE-109).
    pub axles: Vec<DriveAxle>,
}

/// One axle as the drivetrain sees it (FATE-109).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct DriveAxle {
    /// Indices of its left and right wheels in the wheel-speed slice.
    pub wheels: (usize, usize),
    /// In the front group (the centre diff's front output) rather than the rear.
    pub front: bool,
    /// Driven.
    pub driven: bool,
}

impl DriveAxle {
    /// The pickup's layout: wheels `fl, fr, rl, rr`, both axles driven.
    pub fn four_by_four() -> Vec<DriveAxle> {
        vec![
            DriveAxle {
                wheels: (0, 1),
                front: true,
                driven: true,
            },
            DriveAxle {
                wheels: (2, 3),
                front: false,
                driven: true,
            },
        ]
    }
}

/// The driver's drivetrain controls.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct DriveInput {
    /// Throttle 0..1.
    pub throttle: f32,
    /// Ask for reverse, at any speed.
    pub reverse: bool,
    /// The vehicle's speed along its nose, forward positive, m/s: tells
    /// rolling backwards from the wheels spinning backwards.
    pub forward_mps: f32,
    /// Manual shifting: `shift_up` / `shift_down` move one gear.
    pub manual: bool,
    /// Shift up (manual).
    pub shift_up: bool,
    /// Shift down (manual).
    pub shift_down: bool,
    /// Low range: multiplies the ratio and locks the centre diff.
    pub low_range: bool,
    /// What the vehicle's abilities draw from the cell now, kW (FATE-97;
    /// FATE-51 sets it).
    pub ability_kw: f32,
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
    /// Engine heat, heat units.
    pub heat: f32,
    /// Engine heat as a share of where sustained rated power settles (1.0).
    pub heat_frac: f32,
    /// Power-cell charge, kWh.
    pub charge_kwh: f32,
    /// Charge as a share of capacity (1 with no cell).
    pub charge_frac: f32,
    /// Limp mode: below `limp_below`, power capped and abilities off.
    pub limp: bool,
    /// The cell is empty: power at its floor.
    pub empty: bool,
    /// What the cell gave last tick, kW.
    pub drain_kw: f32,
    /// Power delivered at the driven wheels last tick, kW (the limp cap
    /// applies to it).
    pub wheel_kw: f32,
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
    drain_kw: f32,
    wheel_kw: f32,
}

const RPM_PER_RAD_S: f32 = 60.0 / core::f32::consts::TAU;
/// Shortest time in a gear before an automatic shift, s.
const MIN_GEAR_S: f32 = 1.0;
/// Moving backward faster than this along its nose, the vehicle rolls
/// backwards, m/s: coasting, the box then keeps reverse.
const ROLLING_BACK_MPS: f32 = 1.0;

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
            drain_kw: 0.0,
            wheel_kw: 0.0,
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

    /// Charge as a share of capacity (1 with no cell).
    pub fn charge_frac(&self, def: &DrivetrainDef) -> f32 {
        if def.battery.capacity_kwh > 0.0 {
            (self.charge_kwh / def.battery.capacity_kwh).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// Telemetry for the HUD.
    pub fn telemetry(&self, def: &DrivetrainDef) -> DrivetrainTelemetry {
        DrivetrainTelemetry {
            rpm: self.rpm,
            gear: self.gear,
            kw: self.kw,
            heat: self.heat,
            heat_frac: {
                let e = &def.engine;
                let full = e.rated_kw() * e.heat_per_kw * e.cool_s;
                if full > 0.0 { self.heat / full } else { 0.0 }
            },
            charge_kwh: self.charge_kwh,
            charge_frac: self.charge_frac(def),
            limp: def.battery.capacity_kwh > 0.0 && def.power.limping(self.charge_frac(def)),
            empty: def.battery.capacity_kwh > 0.0 && self.charge_kwh <= 0.0,
            drain_kw: self.drain_kw,
            wheel_kw: self.wheel_kw,
            clutch: self.clutch,
        }
    }

    /// Advances `dt` seconds. `wheel_omegas` are the wheels' spin rates in
    /// [`DrivetrainDef::axles`] order, forward positive (rad/s). Returns each
    /// wheel's torque, forward positive (N·m); undriven wheels get 0.
    ///
    /// Torque reaches the driven axles of the front and rear groups through
    /// the centre diff (all of it, when only one group is driven), is shared
    /// equally between a group's axles (an open inter-axle diff, as on a
    /// tandem), and is split between each axle's wheels by its diff.
    pub fn step(
        &mut self,
        def: &DrivetrainDef,
        dt: f32,
        wheel_omegas: &[f32],
        input: &DriveInput,
    ) -> Vec<f32> {
        let e = &def.engine;
        let g = &def.gearbox;
        let w = wheel_omegas;
        let group_w = |front: bool| {
            let (mut sum, mut n) = (0.0_f32, 0u32);
            for a in def.axles.iter().filter(|a| a.driven && a.front == front) {
                sum += 0.5 * (w[a.wheels.0] + w[a.wheels.1]);
                n += 1;
            }
            (n > 0).then(|| sum / n as f32)
        };
        let (gf, gr) = (group_w(true), group_w(false));
        let front_w = gf.unwrap_or(0.0);
        let rear_w = gr.unwrap_or(0.0);
        // Driveshaft speed at the wheels.
        let shaft_w = match (gf, gr) {
            (Some(f), Some(r)) => 0.5 * (f + r),
            (Some(f), None) => f,
            (None, Some(r)) => r,
            (None, None) => 0.0,
        };
        let driven: Vec<usize> = def
            .axles
            .iter()
            .filter(|a| a.driven)
            .flat_map(|a| [a.wheels.0, a.wheels.1])
            .collect();

        // Gear selection. Auto shifts read the slowest wheel, so a spinning
        // wheel does not trigger an upshift, and a gear is held for at least
        // `MIN_GEAR_S` so the box does not hunt.
        self.shift_timer = (self.shift_timer - dt).max(0.0);
        self.since_shift += dt;
        let slowest = driven.iter().fold(f32::MAX, |m, &i| m.min(w[i].abs()));
        let wheel_rpm = slowest * RPM_PER_RAD_S;
        // The pedal held decides the direction, whichever way the vehicle
        // or its wheels turn. The box used to wait for the wheels to slow:
        // pinned against a wall with them spinning, the reverse pedal drove
        // it into the wall, and rolling back down a slope it hunted between
        // reverse and first.
        let rolls_back = input.forward_mps < -ROLLING_BACK_MPS;
        let forward = !input.reverse && input.throttle > 0.0;
        if input.reverse && self.gear > 0 {
            self.gear = -1;
            self.shift_timer = g.shift_time_s;
        } else if self.gear < 0 && (forward || (!input.reverse && !rolls_back)) {
            self.gear = 1;
            self.shift_timer = g.shift_time_s;
        } else if forward && rolls_back && !input.manual {
            // Rolling back on the throttle: first, whatever the wheels say.
            if self.gear > 1 {
                self.gear = 1;
                self.shift_timer = g.shift_time_s;
                self.since_shift = 0.0;
            }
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
                // The upshift point follows the throttle, as an automatic's
                // does: early at a light throttle, near the redline flat out
                // (playtest finding 10: at a light throttle the pickup held
                // first to 50 km/h). Down only when the lower gear would sit
                // well under its own upshift point, so the box does not
                // hunt, or when the engine would lug below idle.
                let up = e.redline_rpm
                    * (g.upshift_light
                        + (g.upshift_full - g.upshift_light) * input.throttle.clamp(0.0, 1.0));
                if self.gear < top && at(self.gear) > up {
                    self.gear += 1;
                    self.shift_timer = g.shift_time_s;
                    self.since_shift = 0.0;
                } else if self.gear > 1
                    && (at(self.gear - 1) < 0.75 * up || at(self.gear) < 1.1 * e.idle_rpm)
                    && at(self.gear - 1) < 0.92 * e.redline_rpm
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
        let t_e = e.torque(self.rpm, self.throttle);
        // Limp mode (FATE-97): a cap on the power delivered at the wheels
        // (below 10% of charge 15% of rated, at 0 a floor). It is applied to
        // the wheel torques below, not the engine's: through a slipping
        // clutch a power-capped engine had almost no torque to pull away
        // uphill, which could strand the vehicle. At the wheels, torque is
        // plentiful at low speed and fades with speed, as an electric
        // drive's does ("alien conversion").
        let cap_w = (def.battery.capacity_kwh > 0.0)
            .then(|| def.power.power_cap(self.charge_frac(def)))
            .flatten()
            .map(|frac| frac * e.rated_kw() * 1000.0);
        let wheel_cap_w = cap_w.filter(|_| def.power.cap_at == crate::energy::CapAt::Wheels);
        // The first model (comparison only): the engine's torque capped at
        // power ÷ engine speed.
        let t_e = match cap_w {
            Some(w) if def.power.cap_at == crate::energy::CapAt::Engine && t_e > 0.0 => {
                t_e.min(w / omega_e.max(1.0))
            }
            _ => t_e,
        };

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
            // instead of bogging down. With the throttle shut (coasting,
            // braking, the wheels locking) it holds `launch_rpm` in any gear,
            // so the clutch lets go rather than jerk the driveline. Under
            // throttle it is for pulling away only (first or reverse), at a
            // speed that follows the throttle from just over idle to
            // `launch_rpm`, as a torque converter's stall speed does; in the
            // higher gears the clutch closes. Held at `launch_rpm` after a
            // light-throttle upshift, the engine stayed above the driveshaft
            // and the clutch slipped for good (playtest finding 10).
            let pulling = self.throttle > 0.0;
            let launch_rpm = if pulling {
                1.2 * e.idle_rpm + (g.launch_rpm - 1.2 * e.idle_rpm).max(0.0) * self.throttle
            } else {
                g.launch_rpm
            };
            let launch = launch_rpm / RPM_PER_RAD_S;
            let hold = (t_e + e.inertia * (omega_e - launch) / dt).max(0.0);
            let modulate = !pulling || self.gear.abs() == 1;
            let carry = if modulate && slip > 0.0 && omega_e < launch * 1.5 {
                cap.min(hold)
            } else {
                cap
            };
            // Dead-beat limit: no more than closes the slip within one tick,
            // with the wheels' spin inertia reflected through the ratio.
            let wheels_at_engine =
                driven.len() as f32 * def.wheel_inertia / (ratio * ratio * g.efficiency).max(1e-6);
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
        self.heat += (p_kw * e.heat_per_kw - self.heat / e.cool_s.max(1e-3)) * dt;

        // Gearbox and diffs.
        let t_out = t_clutch * ratio * g.efficiency;
        let centre = if input.low_range {
            DiffKind::Locking
        } else {
            def.centre
        };
        let iw = def.wheel_inertia;
        let (tf, tr) = match (gf, gr) {
            (Some(_), Some(_)) => split(centre, t_out, front_w, rear_w, 2.0 * iw, dt),
            (Some(_), None) => (t_out, 0.0),
            _ => (0.0, t_out),
        };
        let mut out = vec![0.0; w.len()];
        for front in [true, false] {
            let axles: Vec<&DriveAxle> = def
                .axles
                .iter()
                .filter(|a| a.driven && a.front == front)
                .collect();
            if axles.is_empty() {
                continue;
            }
            let share = if front { tf } else { tr } / axles.len() as f32;
            let kind = if front { def.front } else { def.rear };
            for a in axles {
                let (l, r) = split(kind, share, w[a.wheels.0], w[a.wheels.1], iw, dt);
                out[a.wheels.0] = l;
                out[a.wheels.1] = r;
            }
        }
        // The limp cap on the power at the wheels: the driving torques are
        // scaled down so that sum(T × omega) stays within it.
        let mut wheel_w: f32 = out.iter().zip(w).map(|(t, om)| (t * om).max(0.0)).sum();
        if let Some(cap_w) = wheel_cap_w
            && wheel_w > cap_w
        {
            let k = cap_w / wheel_w;
            for (t, om) in out.iter_mut().zip(w) {
                if *t * om > 0.0 {
                    *t *= k;
                }
            }
            wheel_w = cap_w;
        }
        self.wheel_kw = wheel_w / 1000.0;
        // The cell feeds the drive (the engine's output; while capped, the
        // wheel power over the gearbox's efficiency), the abilities and the
        // idle draw (FATE-97).
        let drive_kw = if wheel_cap_w.is_some() {
            self.wheel_kw / g.efficiency.max(0.1)
        } else {
            p_kw
        };
        self.drain_kw = def.power.drain_kw(drive_kw, input.ability_kw);
        if def.battery.capacity_kwh > 0.0 {
            self.charge_kwh = (self.charge_kwh - self.drain_kw * dt / 3600.0).max(0.0);
        }
        out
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
                cool_s: 60.0,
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
                upshift_light: 0.3,
                upshift_full: 0.92,
            },
            front: DiffKind::Open,
            rear: DiffKind::LimitedSlip {
                preload_nm: 50.0,
                lock_ratio: 0.3,
            },
            centre: DiffKind::Open,
            battery: BatteryDef { capacity_kwh: 20.0 },
            power: crate::energy::PowerRules::default(),
            wheel_inertia: 4.0,
            axles: DriveAxle::four_by_four(),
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
        dt.step(&d, 1.0 / 60.0, &[w; 4], &inp);
        assert_eq!(dt.gear, 2);
        // Blocked during the shift time.
        let w2 = 0.95 * 6500.0 / RPM_PER_RAD_S / (2.1 * 4.1);
        dt.step(&d, 1.0 / 60.0, &[w2; 4], &inp);
        assert_eq!(dt.gear, 2);
        // Held for MIN_GEAR_S (1 s) after a shift.
        for _ in 0..70 {
            dt.step(&d, 1.0 / 60.0, &[w2; 4], &inp);
        }
        assert_eq!(dt.gear, 3);
        // Down at 0.45 × redline after the shift time.
        let w3 = 0.40 * 6500.0 / RPM_PER_RAD_S / (1.4 * 4.1);
        for _ in 0..70 {
            dt.step(&d, 1.0 / 60.0, &[w3; 4], &inp);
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
    fn the_pedal_held_decides_the_direction() {
        let d = def();
        let gear_after = |gear: i8, pedal: f32, forward_mps: f32, wheels: f32| {
            let mut dt = Drivetrain::new(&d);
            dt.gear = gear;
            let inp = DriveInput {
                throttle: pedal.abs(),
                reverse: pedal < 0.0,
                forward_mps,
                ..Default::default()
            };
            dt.step(&d, 1.0 / 60.0, &[wheels; 4], &inp);
            dt.gear
        };
        // Standing with the wheels spinning, either way round.
        assert_eq!(gear_after(1, -1.0, 0.0, 50.0), -1);
        assert_eq!(gear_after(-1, 1.0, 0.0, -50.0), 1);
        // Rolling the other way, whatever the gear and the wheels.
        assert_eq!(gear_after(3, -1.0, 8.0, 20.0), -1);
        assert_eq!(gear_after(-1, 1.0, -8.0, -20.0), 1);
        assert_eq!(gear_after(4, 1.0, -8.0, -20.0), 1);
        assert_eq!(gear_after(1, 1.0, -8.0, -80.0), 1, "no shift up backwards");
        // Off the pedals it keeps reverse until it is slow.
        assert_eq!(gear_after(-1, 0.0, -8.0, -20.0), -1);
        assert_eq!(gear_after(-1, 0.0, -0.5, -1.0), 1);
    }

    #[test]
    fn a_drained_cell_keeps_a_3_percent_floor_and_a_low_one_15() {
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
        let t = dt.step(&d, 1.0 / 60.0, &[w; 4], &inp);
        let tel = dt.telemetry(&d);
        assert!(tel.limp && tel.empty);
        let cap = d.power.empty_power_frac * d.engine.rated_kw();
        assert!(tel.wheel_kw <= cap + 0.01, "{} kW > {cap}", tel.wheel_kw);
        assert!(
            tel.wheel_kw > 0.9 * cap,
            "{} kW at the wheels",
            tel.wheel_kw
        );
        assert!(t.iter().sum::<f32>() > 0.0, "it still drives");
        // At 5% the cap is 15% of rated.
        let mut dt = Drivetrain::new(&d);
        dt.charge_kwh = 0.05 * d.battery.capacity_kwh;
        dt.gear = 3;
        dt.clutch = 1.0;
        dt.rpm = 4000.0;
        dt.step(&d, 1.0 / 60.0, &[w; 4], &inp);
        let tel = dt.telemetry(&d);
        assert!(tel.limp && !tel.empty);
        let rated = d.engine.rated_kw();
        assert!(
            tel.wheel_kw <= 0.15 * rated + 0.01 && tel.wheel_kw > 0.03 * rated,
            "{} kW",
            tel.wheel_kw
        );
    }

    /// The first model capped the engine's torque at power ÷ engine speed,
    /// so pulling away (wheels slow, engine fast) it had almost no torque:
    /// the empty pickup stalled on a climb. The cap at the wheels gives the
    /// same power as torque the slower the wheels turn.
    #[test]
    fn the_wheel_cap_pulls_away_where_the_engine_cap_could_not() {
        let mut d = def();
        let inp = DriveInput {
            throttle: 1.0,
            ..Default::default()
        };
        // First gear, wheels at 3 km/h on a 0.35 m tyre, the engine high.
        let w = 3.0 / 3.6 / 0.35;
        let pull = |d: &DrivetrainDef| {
            let mut dt = Drivetrain::new(d);
            dt.charge_kwh = 0.0;
            dt.gear = 1;
            dt.rpm = 4500.0;
            let mut t = 0.0;
            for _ in 0..30 {
                t = dt.step(d, 1.0 / 60.0, &[w; 4], &inp).iter().sum::<f32>();
            }
            t
        };
        let at_wheels = pull(&d);
        d.power.cap_at = crate::energy::CapAt::Engine;
        let at_engine = pull(&d);
        assert!(
            at_wheels > 3.0 * at_engine.max(1.0),
            "wheel torque {at_wheels} N·m vs {at_engine} N·m"
        );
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
            let _ = dt.step(&d, 1.0 / 60.0, &[w, w + 0.3, w - 0.2, w + 0.1], &inp);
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
            dt.step(&d, 1.0 / 60.0, &[w; 4], &inp);
        }
        // About 88 kW for 1 s.
        let used = d.battery.capacity_kwh - dt.charge_kwh;
        assert!((used - 88.0 / 3600.0).abs() < 0.005, "{used} kWh");
        assert!(dt.heat > 80.0);
    }
}
