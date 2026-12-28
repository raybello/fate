//! Vehicle stats on the 0–100 scale, computed from the parts (FATE-33, spec
//! 06b §12). Each stat keeps its physical value and its score
//! `s = clamp(100 (x − min) / (max − min))`; the ranges and estimator
//! constants live in `data/stats.ron`.
//!
//! [`compute`] is analytic and takes well under 0.1 ms: top speed solves
//! drive force = drag + rolling resistance per gear, and 0–100 km/h
//! integrates the same forces with the gearbox's shift points. A headless
//! test checks both against `test.pickup.accel` within ±8 %.
//!
//! [`install`] keeps a [`StatsOf`] component on every vehicle up to date: it
//! recomputes when a part comes off, is swapped or loses health. Scenes and
//! clients that show stats call it; `vehicle::install` does not, so existing
//! schedules (and their golden replays) are unchanged.

use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::{App, FixedUpdate};
use fate_sim::drivetrain::{DiffKind, EngineDef, GearboxDef};
use fate_sim::vehicle::{
    JointKindDef, PartKind, PartLibrary, PartStats, Surface, VehicleAssembly, VehicleDef,
};
use serde::{Deserialize, Serialize};

use crate::vehicle::{PartHealth, Vehicles};

/// `data/stats.ron`, compiled in.
pub const STATS: (&str, &str) = ("data/stats.ron", include_str!("../../../data/stats.ron"));

/// A `(min, max)` normalisation range.
pub type Range = (f32, f32);

/// The whole of `data/stats.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatsConfig {
    /// Format version (1).
    pub version: u32,
    /// Top speed, km/h.
    pub top_speed_kmh: Range,
    /// 1 / (0–100 km/h time), 1/s.
    pub accel_per_s: Range,
    /// Steering rate, rad/s.
    pub steer_rate_rad_s: Range,
    /// 1 / CoG height, 1/m.
    pub inv_cog_height_per_m: Range,
    /// Roll stiffness, N·m/rad.
    pub roll_stiffness_nm_rad: Range,
    /// Handling weights: steer rate, 1 / CoG height, roll stiffness.
    pub handling_weights: (f32, f32, f32),
    /// Grip: asphalt μ × load sensitivity.
    pub grip_mu: Range,
    /// Traction: off-road μ × diff factor.
    pub traction_mu: Range,
    /// Diff factor for an open diff.
    pub diff_factor_open: f32,
    /// Diff factor for a limited-slip diff.
    pub diff_factor_limited_slip: f32,
    /// Diff factor for a locking diff.
    pub diff_factor_locking: f32,
    /// Durability points.
    pub durability: Range,
    /// Payload, kg.
    pub payload_kg: Range,
    /// km per kWh.
    pub efficiency_km_per_kwh: Range,
    /// Core chip capacity.
    pub resonance: Range,
    /// m/s².
    pub gravity_mps2: f32,
    /// Auto upshift point as a fraction of redline.
    pub shift_rpm_frac: f32,
    /// 0–100 integration step, s.
    pub accel_dt_s: f32,
    /// Speed for the efficiency figure, km/h.
    pub efficiency_speed_kmh: f32,
    /// Suspension travel for the spring capacity, m.
    pub spring_travel_m: f32,
    /// Frame rating per point of frame health, kg.
    pub frame_rating_kg_per_hp: f32,
    /// Cargo density for the bed volume, kg/m³.
    pub cargo_density_kg_m3: f32,
    /// Core chip energy capacity by part id.
    pub chip_capacity: Vec<(String, f32)>,
}

impl StatsConfig {
    /// Parses and validates the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let c: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if c.version != 1 {
            return Err(format!("unsupported version {}", c.version));
        }
        let ranges = [
            c.top_speed_kmh,
            c.accel_per_s,
            c.steer_rate_rad_s,
            c.inv_cog_height_per_m,
            c.roll_stiffness_nm_rad,
            c.grip_mu,
            c.traction_mu,
            c.durability,
            c.payload_kg,
            c.efficiency_km_per_kwh,
            c.resonance,
        ];
        if ranges
            .iter()
            .any(|(lo, hi)| hi.is_nan() || lo.is_nan() || hi <= lo)
        {
            return Err("every range needs min < max".into());
        }
        let (a, b, w) = c.handling_weights;
        if ((a + b + w) - 1.0).abs() > 1e-4 {
            return Err("handling weights must add up to 1".into());
        }
        if c.accel_dt_s.is_nan() || c.accel_dt_s <= 0.0 {
            return Err("accel_dt_s must be positive".into());
        }
        Ok(c)
    }

    /// The compiled-in file.
    pub fn builtin() -> &'static Self {
        static C: OnceLock<StatsConfig> = OnceLock::new();
        C.get_or_init(|| Self::parse(STATS.1).expect("data/stats.ron"))
    }
}

/// `clamp(100 (x − min) / (max − min), 0, 100)`.
pub fn score(x: f32, (lo, hi): Range) -> f32 {
    (100.0 * (x - lo) / (hi - lo)).clamp(0.0, 100.0)
}

/// One stat: its physical value (in the unit of its range) and its score.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stat {
    /// Physical value.
    pub raw: f32,
    /// 0–100.
    pub score: f32,
}

impl Stat {
    fn new(raw: f32, range: Range) -> Self {
        Self {
            raw,
            score: score(raw, range),
        }
    }
}

/// The nine stats (spec 06b §12).
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VehicleStats {
    /// Top speed; raw in km/h.
    pub top_speed: Stat,
    /// Acceleration; raw in 1/s (1 / 0–100 km/h time).
    pub acceleration: Stat,
    /// Handling; raw is the weighted 0–1 blend.
    pub handling: Stat,
    /// Asphalt grip; raw μ.
    pub grip: Stat,
    /// Off-road traction; raw μ.
    pub traction: Stat,
    /// Durability; raw points.
    pub durability: Stat,
    /// Payload; raw kg.
    pub payload: Stat,
    /// Efficiency; raw km/kWh.
    pub efficiency: Stat,
    /// Resonance; raw chip capacity.
    pub resonance: Stat,
    /// The estimators' intermediate values, for the docs and tests.
    pub detail: StatDetail,
}

/// Intermediate physical values behind the stats.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatDetail {
    /// Attached mass, kg.
    pub mass_kg: f32,
    /// 0–100 km/h time, s (`f32::INFINITY` if it never gets there).
    pub zero_to_100_s: f32,
    /// Steering rate, rad/s.
    pub steer_rate_rad_s: f32,
    /// Centre of gravity height above the ground, m.
    pub cog_height_m: f32,
    /// Roll stiffness, N·m/rad.
    pub roll_stiffness_nm_rad: f32,
    /// Spring capacity, frame rating and bed limit, kg.
    pub payload_limits_kg: (f32, f32, f32),
    /// Energy per km at the efficiency speed, kWh.
    pub kwh_per_km: f32,
}

/// Score changes from one loadout to another (positive is better).
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatDelta {
    /// Top speed.
    pub top_speed: f32,
    /// Acceleration.
    pub acceleration: f32,
    /// Handling.
    pub handling: f32,
    /// Grip.
    pub grip: f32,
    /// Traction.
    pub traction: f32,
    /// Durability.
    pub durability: f32,
    /// Payload.
    pub payload: f32,
    /// Efficiency.
    pub efficiency: f32,
    /// Resonance.
    pub resonance: f32,
}

/// The UI's diff preview: `with_part` minus `current`, score by score.
pub fn compare(current: &VehicleStats, with_part: &VehicleStats) -> StatDelta {
    StatDelta {
        top_speed: with_part.top_speed.score - current.top_speed.score,
        acceleration: with_part.acceleration.score - current.acceleration.score,
        handling: with_part.handling.score - current.handling.score,
        grip: with_part.grip.score - current.grip.score,
        traction: with_part.traction.score - current.traction.score,
        durability: with_part.durability.score - current.durability.score,
        payload: with_part.payload.score - current.payload.score,
        efficiency: with_part.efficiency.score - current.efficiency.score,
        resonance: with_part.resonance.score - current.resonance.score,
    }
}

/// Linear interpolation in the engine's torque curve, 0 past its ends.
pub fn engine_torque(e: &EngineDef, rpm: f32) -> f32 {
    let c = &e.torque_curve;
    if c.is_empty() || rpm > e.redline_rpm {
        return 0.0;
    }
    if rpm <= c[0].0 {
        return c[0].1;
    }
    for w in c.windows(2) {
        let ((r0, t0), (r1, t1)) = (w[0], w[1]);
        if rpm <= r1 {
            return t0 + (t1 - t0) * (rpm - r0) / (r1 - r0);
        }
    }
    c.last().map_or(0.0, |p| p.1)
}

const RPM_PER_RAD_S: f32 = 60.0 / core::f32::consts::TAU;

/// What the drive model needs.
struct Drive<'a> {
    engine: &'a EngineDef,
    gearbox: &'a GearboxDef,
    mass: f32,
    radius: f32,
    wheel_inertia: f32,
    cd_a: f32,
    rolling: f32,
    rho: f32,
    traction_limit_n: f32,
    g: f32,
}

impl Drive<'_> {
    fn resist(&self, v: f32) -> f32 {
        0.5 * self.rho * self.cd_a * v * v + self.rolling * self.mass * self.g
    }

    /// Wheel force in `gear` (0-based) at `v`, with the engine inertia felt
    /// at the wheels as extra mass. Below the launch rpm in first gear the
    /// clutch slips at the launch rpm.
    fn force(&self, gear: usize, v: f32) -> (f32, f32) {
        let gb = self.gearbox;
        let ratio = gb.ratios[gear] * gb.final_drive;
        let rpm = v / self.radius * ratio * RPM_PER_RAD_S;
        let (t, coupled) = if gear == 0 && rpm < gb.launch_rpm {
            (
                engine_torque(self.engine, gb.launch_rpm).min(gb.clutch_max_nm),
                false,
            )
        } else {
            (
                engine_torque(self.engine, rpm.max(self.engine.idle_rpm)),
                true,
            )
        };
        let f = (t * ratio * gb.efficiency / self.radius).min(self.traction_limit_n);
        let inertia = if coupled {
            self.engine.inertia * ratio * ratio / (self.radius * self.radius)
        } else {
            0.0
        };
        (
            f,
            self.mass + self.wheel_inertia / (self.radius * self.radius) + inertia,
        )
    }

    /// Highest speed where some gear's force still meets the resistance.
    fn top_speed(&self) -> f32 {
        let gb = self.gearbox;
        let mut best = 0.0f32;
        for gear in 0..gb.ratios.len() {
            let ratio = gb.ratios[gear] * gb.final_drive;
            let v_red = self.engine.redline_rpm / RPM_PER_RAD_S * self.radius / ratio;
            let net = |v: f32| self.force(gear, v).0 - self.resist(v);
            if net(v_red) >= 0.0 {
                best = best.max(v_red);
                continue;
            }
            // Bisect between a speed with surplus force and the redline.
            let (mut lo, mut hi) = (0.0f32, v_red);
            if net(lo.max(0.1)) < 0.0 {
                continue;
            }
            for _ in 0..40 {
                let mid = 0.5 * (lo + hi);
                if net(mid) >= 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            best = best.max(lo);
        }
        best
    }

    /// 0 → `target` m/s at full throttle, shifting at `shift_frac` of redline.
    fn time_to(&self, target: f32, dt: f32, shift_frac: f32) -> f32 {
        let gb = self.gearbox;
        let (mut v, mut t, mut gear, mut shifting) = (0.0f32, 0.0f32, 0usize, 0.0f32);
        while v < target {
            if t > 120.0 {
                return f32::INFINITY;
            }
            let ratio = gb.ratios[gear] * gb.final_drive;
            let rpm = v / self.radius * ratio * RPM_PER_RAD_S;
            if shifting <= 0.0
                && gear + 1 < gb.ratios.len()
                && rpm > shift_frac * self.engine.redline_rpm
            {
                gear += 1;
                shifting = gb.shift_time_s;
            }
            let (f, m_eff) = if shifting > 0.0 {
                shifting -= dt;
                (0.0, self.mass)
            } else {
                self.force(gear, v)
            };
            v = (v + (f - self.resist(v)) / m_eff * dt).max(0.0);
            t += dt;
        }
        t
    }
}

fn diff_factor(k: DiffKind, c: &StatsConfig) -> f32 {
    match k {
        DiffKind::Open => c.diff_factor_open,
        DiffKind::LimitedSlip { .. } => c.diff_factor_limited_slip,
        DiffKind::Locking => c.diff_factor_locking,
    }
}

fn part_stats<'a>(
    a: &VehicleAssembly,
    lib: &'a PartLibrary,
    kind: PartKind,
) -> Option<&'a PartStats> {
    a.parts
        .iter()
        .find(|p| p.kind == kind && p.attached)
        .and_then(|p| lib.part(&p.part_id))
        .map(|d| &d.stats)
}

/// Computes the nine stats of an assembled vehicle (see the module docs).
/// Detached parts do not count; durability uses current health.
pub fn compute(def: &VehicleDef, a: &VehicleAssembly, lib: &PartLibrary) -> VehicleStats {
    let c = StatsConfig::builtin();
    let g = c.gravity_mps2;
    let attached = || a.parts.iter().filter(|p| p.attached);
    let mass: f32 = attached().map(|p| p.mass).sum();
    let mut d = StatDetail {
        mass_kg: mass,
        zero_to_100_s: f32::INFINITY,
        ..Default::default()
    };

    // Tyres.
    let tires: Vec<_> = a
        .wheels
        .iter()
        .filter(|w| a.parts[w.part].attached)
        .filter_map(|w| Some((w, lib.part(&a.parts[w.part].part_id)?.tire()?)))
        .collect();
    static MODEL: OnceLock<Option<fate_sim::tire::TireModelDef>> = OnceLock::new();
    let model = MODEL.get_or_init(|| crate::content::tire_model().ok());
    let ls = model.as_ref().map_or(0.0, |m| m.load_sensitivity);
    let nominal = model.as_ref().map_or(3700.0, |m| m.nominal_load_n);
    let fz = if tires.is_empty() {
        0.0
    } else {
        mass * g / tires.len() as f32
    };
    // Load sensitivity per tyre, against its own nominal load when it has
    // one (as the tyre model does), so a bus on bus tyres is not judged
    // against a car tyre's 3,700 N.
    let load_factor = |t: &fate_sim::vehicle::TireStats| {
        (1.0 - ls * (fz / t.nominal_load_n.unwrap_or(nominal) - 1.0)).max(0.0)
    };
    let mean = |f: &dyn Fn(&fate_sim::vehicle::TireStats) -> f32| {
        if tires.is_empty() {
            0.0
        } else {
            tires.iter().map(|(_, t)| f(t)).sum::<f32>() / tires.len() as f32
        }
    };
    let mu = |t: &fate_sim::vehicle::TireStats, s: Surface| {
        t.surfaces.get(&s).map_or(0.0, |g| g.mu_peak)
    };
    // Asphalt μ at this vehicle's static load.
    let asphalt_grip = mean(&|t| mu(t, Surface::Asphalt) * load_factor(t));
    let offroad_mu = mean(&|t| {
        (mu(t, Surface::Dirt) + mu(t, Surface::Sand) + mu(t, Surface::Mud) + mu(t, Surface::Rock))
            / 4.0
    });
    let radius = if tires.is_empty() {
        0.4
    } else {
        tires.iter().map(|(w, _)| w.radius).sum::<f32>() / tires.len() as f32
    };
    let wheel_inertia: f32 = tires
        .iter()
        .map(|(w, _)| {
            let p = &a.parts[w.part];
            0.4 * p.mass * w.radius * w.radius * p.inertia_scale
        })
        .sum();

    // Diffs: mean factor over the axle diffs, and whether all four drive.
    let diff_of = |id: &str| match lib.part(id).map(|p| &p.stats) {
        Some(PartStats::Diff(d)) => Some(d.kind),
        _ => None,
    };
    let (diff_mean, awd) = match &def.drivetrain {
        Some(s) => {
            let ks: Vec<DiffKind> = [&s.front_diff, &s.rear_diff]
                .iter()
                .filter_map(|id| diff_of(id))
                .collect();
            let f = if ks.is_empty() {
                c.diff_factor_open
            } else {
                ks.iter().map(|k| diff_factor(*k, c)).sum::<f32>() / ks.len() as f32
            };
            (f, diff_of(&s.centre_diff).is_some())
        }
        None => (c.diff_factor_open, false),
    };

    // Speed and acceleration.
    let (cd_a, rolling, rho) = def
        .aero
        .as_ref()
        .map_or((1.0, 0.015, 1.2), |x| (x.cd_a_m2, x.rolling, x.air_density));
    let (top_kmh, accel) = match (
        part_stats(a, lib, PartKind::Engine),
        part_stats(a, lib, PartKind::Transmission),
    ) {
        (Some(PartStats::Engine(e)), Some(PartStats::Gearbox(gb))) if !gb.ratios.is_empty() => {
            let drive = Drive {
                engine: e,
                gearbox: gb,
                mass,
                radius,
                wheel_inertia,
                cd_a,
                rolling,
                rho,
                traction_limit_n: asphalt_grip * mass * g * if awd { 1.0 } else { 0.5 },
                g,
            };
            let t100 = drive.time_to(100.0 / 3.6, c.accel_dt_s, c.shift_rpm_frac);
            d.zero_to_100_s = t100;
            (
                drive.top_speed() * 3.6,
                if t100.is_finite() { 1.0 / t100 } else { 0.0 },
            )
        }
        _ => (0.0, 0.0),
    };

    // Handling.
    d.steer_rate_rad_s = def
        .controller
        .as_ref()
        .map_or(0.0, |x| x.steering.rate_rad_s);
    d.cog_height_m = if mass > 0.0 {
        attached().map(|p| p.mass * p.pose_vs.pos.y).sum::<f32>() / mass
    } else {
        0.0
    };
    // A wheelless prop (FATE-109) has no track.
    let track = |corner_l: usize, corner_r: usize| {
        let x = |i: usize| a.wheels.get(i).map(|w| a.parts[w.part].pose_vs.pos.x);
        match (x(corner_l), x(corner_r)) {
            (Some(l), Some(r)) => (r - l).abs(),
            _ => 0.0,
        }
    };
    let spring_k = |name: &str| {
        def.links.iter().find_map(|l| match l.joint.kind {
            JointKindDef::Spring { stiffness, .. }
                if l.a.ends_with(name) || l.b.ends_with(name) =>
            {
                Some(stiffness)
            }
            _ => None,
        })
    };
    let axle = |l: usize, r: usize, sl: &str, sr: &str| {
        let t = track(l, r);
        let k = 0.5 * (spring_k(sl).unwrap_or(0.0) + spring_k(sr).unwrap_or(0.0));
        k * t * t / 2.0
    };
    let bars: f32 = def.anti_roll.iter().map(|b| b.stiffness_nm_rad).sum();
    d.roll_stiffness_nm_rad =
        axle(0, 1, "spring_fl", "spring_fr") + axle(2, 3, "spring_rl", "spring_rr") + bars;
    let (w1, w2, w3) = c.handling_weights;
    let handling = (w1 * score(d.steer_rate_rad_s, c.steer_rate_rad_s)
        + w2 * score(
            if d.cog_height_m > 0.0 {
                1.0 / d.cog_height_m
            } else {
                0.0
            },
            c.inv_cog_height_per_m,
        )
        + w3 * score(d.roll_stiffness_nm_rad, c.roll_stiffness_nm_rad))
        / 100.0;

    // Durability: frame and armour health, plus mount break impulses / 1000.
    let mut durability = 0.0;
    for p in attached() {
        let armour = p.part_id.contains("armour");
        if p.kind == PartKind::Frame || armour {
            durability += p.health;
        }
        let (Some(parent), Some(anchor)) = (p.parent, p.anchor.as_deref()) else {
            continue;
        };
        let impulse = lib.part(&a.parts[parent].part_id).and_then(|pd| {
            pd.anchors
                .iter()
                .find(|x| x.name == anchor)
                .and_then(|x| x.joint.as_ref())
                .and_then(|j| j.break_impulse)
        });
        durability += impulse.unwrap_or(0.0) / 1000.0;
    }

    // Payload.
    let springs: f32 = def
        .links
        .iter()
        .filter_map(|l| match l.joint.kind {
            JointKindDef::Spring { stiffness, .. } => Some(stiffness),
            _ => None,
        })
        .sum();
    let spring_cap = springs * c.spring_travel_m / g;
    let frame_rating = attached()
        .find(|p| p.kind == PartKind::Frame)
        .map_or(0.0, |p| p.max_health * c.frame_rating_kg_per_hp);
    let bed = def.cargo.as_ref().map_or(0.0, |cg| {
        let h = cg.volume.1;
        8.0 * h.0 * h.1 * h.2 * c.cargo_density_kg_m3
    });
    d.payload_limits_kg = (spring_cap, frame_rating, bed);
    let payload = spring_cap.min(frame_rating).min(bed);

    // Efficiency: wheel power through the gearbox at the efficiency speed.
    let v = c.efficiency_speed_kmh / 3.6;
    let eta = match part_stats(a, lib, PartKind::Transmission) {
        Some(PartStats::Gearbox(gb)) => gb.efficiency,
        _ => 1.0,
    };
    let f = 0.5 * rho * cd_a * v * v + rolling * mass * g;
    d.kwh_per_km = f * 1000.0 / eta / 3.6e6;
    let efficiency = if d.kwh_per_km > 0.0 {
        1.0 / d.kwh_per_km
    } else {
        0.0
    };

    // Resonance: the core chip's capacity.
    let resonance = attached()
        .filter(|p| p.kind == PartKind::CoreChip)
        .filter_map(|p| {
            c.chip_capacity
                .iter()
                .find(|(id, _)| *id == p.part_id)
                .map(|x| x.1)
        })
        .sum();

    VehicleStats {
        top_speed: Stat::new(top_kmh, c.top_speed_kmh),
        acceleration: Stat::new(accel, c.accel_per_s),
        handling: Stat {
            raw: handling,
            score: (100.0 * handling).clamp(0.0, 100.0),
        },
        grip: Stat::new(asphalt_grip, c.grip_mu),
        traction: Stat::new(offroad_mu * diff_mean, c.traction_mu),
        durability: Stat::new(durability, c.durability),
        payload: Stat::new(payload, c.payload_kg),
        efficiency: Stat::new(efficiency, c.efficiency_km_per_kwh),
        resonance: Stat::new(resonance, c.resonance),
        detail: d,
    }
}

/// Stats of `def` without a live vehicle: assembles it in a scratch world.
pub fn preview(def: &VehicleDef, lib: &PartLibrary) -> Result<VehicleStats, String> {
    let mut w = fate_sim::RapierWorld::new();
    let a = fate_sim::vehicle::assemble(&mut w, def, lib, fate_sim::Isometry::IDENTITY)
        .map_err(|e| e.to_string())?;
    Ok(compute(def, &a, lib))
}

/// A vehicle's current stats, and what they were computed from.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct StatsOf {
    /// The stats.
    pub stats: VehicleStats,
    /// Hash of which parts are attached and their health when computed; a
    /// change recomputes. A swap makes a new vehicle entity, which has none.
    key: u64,
}

/// FNV-1a over each part's attached flag and health bits: no allocation, so
/// checking every vehicle every tick stays cheap.
fn key(a: &VehicleAssembly, health: &[Option<f32>]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |x: u64| {
        h ^= x;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for (p, hp) in a.parts.iter().zip(health) {
        mix(u64::from(p.attached));
        mix(u64::from(hp.unwrap_or(p.health).to_bits()));
    }
    h
}

fn refresh(world: &mut World) {
    let Some(vehicles) = world.get_resource::<Vehicles>() else {
        return;
    };
    let lib = crate::garage::library();
    let mut updates = Vec::new();
    for e in &vehicles.0 {
        let health: Vec<Option<f32>> = e
            .parts
            .iter()
            .map(|pe| world.get::<PartHealth>(*pe).map(|h| h.current))
            .collect();
        // (One small Vec per vehicle per tick; the stats only recompute on a change.)
        let k = key(&e.assembly, &health);
        if world.get::<StatsOf>(e.entity).is_some_and(|s| s.key == k) {
            continue;
        }
        let Some(def) = crate::garage::loadout_of(world, e.entity) else {
            continue;
        };
        let mut a = e.assembly.clone();
        for (p, h) in a.parts.iter_mut().zip(&health) {
            if let Some(h) = h {
                p.health = *h;
            }
        }
        updates.push((
            e.entity,
            StatsOf {
                stats: compute(&def, &a, lib),
                key: k,
            },
        ));
    }
    for (e, s) in updates {
        if let Ok(mut em) = world.get_entity_mut(e) {
            em.insert(s);
        }
    }
}

/// Keeps [`StatsOf`] on every vehicle current, after the physics step.
pub fn install(app: &mut App) {
    app.fixed.add_systems(
        refresh
            .in_set(crate::physics::PostStep::Meta)
            .after(crate::craft::deliver)
            .in_set(FixedUpdate),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenarios::street_pickup;

    fn pickup() -> (VehicleDef, VehicleStats) {
        let def = crate::content::vehicle(crate::scenarios::PICKUP).expect("pickup");
        let s = preview(&def, crate::garage::library()).expect("assemble");
        (def, s)
    }

    #[test]
    fn the_config_parses_and_scores_clamp() {
        let c = StatsConfig::builtin();
        assert_eq!(score(180.0, c.top_speed_kmh), 50.0);
        assert_eq!(score(10.0, c.top_speed_kmh), 0.0);
        assert_eq!(score(999.0, c.top_speed_kmh), 100.0);
        let bad = STATS.1.replace(
            "handling_weights: (0.5, 0.3, 0.2)",
            "handling_weights: (0.5, 0.3, 0.3)",
        );
        assert!(StatsConfig::parse(&bad).is_err());
    }

    #[test]
    fn top_speed_and_acceleration_are_plausible() {
        let (_, s) = pickup();
        // test.pickup.accel measures 150–165 km/h and 10–12 s.
        assert!((140.0..175.0).contains(&s.top_speed.raw), "{s:?}");
        assert!((9.0..13.5).contains(&s.detail.zero_to_100_s), "{s:?}");
        assert!((s.acceleration.raw - 1.0 / s.detail.zero_to_100_s).abs() < 1e-6);
    }

    #[test]
    fn handling_blends_three_terms() {
        let (_, s) = pickup();
        assert_eq!(s.detail.steer_rate_rad_s, 2.5);
        assert!((0.4..1.2).contains(&s.detail.cog_height_m), "{s:?}");
        assert!(s.detail.roll_stiffness_nm_rad > 3000.0, "{s:?}");
        assert!((0.0..=1.0).contains(&s.handling.raw));
    }

    #[test]
    fn street_tyres_grip_more_and_pull_less_off_road() {
        let lib = crate::garage::library();
        let at = pickup().1;
        let st = preview(&street_pickup(), lib).expect("street");
        assert!(st.grip.score > at.grip.score, "{st:?}");
        assert!(st.traction.score < at.traction.score, "{st:?}");
        let d = compare(&st, &at);
        assert!(d.grip < 0.0 && d.traction > 0.0, "{d:?}");
    }

    #[test]
    fn durability_counts_frame_health_and_mounts() {
        let (def, s) = pickup();
        let mut w = fate_sim::RapierWorld::new();
        let mut a = fate_sim::vehicle::assemble(
            &mut w,
            &def,
            crate::garage::library(),
            fate_sim::Isometry::IDENTITY,
        )
        .expect("assemble");
        // Frame 4000 hp plus every breakable mount / 1000.
        assert!(
            s.durability.raw > 4000.0 && s.durability.raw < 4300.0,
            "{s:?}"
        );
        a.parts[0].health = 2000.0;
        let damaged = compute(&def, &a, crate::garage::library());
        assert!((s.durability.raw - damaged.durability.raw - 2000.0).abs() < 1e-3);
    }

    #[test]
    fn payload_is_the_smallest_limit() {
        let (_, s) = pickup();
        let (spring, frame, bed) = s.detail.payload_limits_kg;
        assert_eq!(s.payload.raw, spring.min(frame).min(bed));
        assert!(bed > 1500.0 && bed < 2500.0, "{s:?}");
    }

    #[test]
    fn efficiency_and_resonance() {
        let (_, s) = pickup();
        assert!((0.08..0.3).contains(&s.detail.kwh_per_km), "{s:?}");
        assert_eq!(s.resonance.raw, 20.0);
    }
}
