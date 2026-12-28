//! Tyre model: grip at each contact patch from slip ratio and slip angle
//! (spec 06b §4, FATE-25).
//!
//! Wheel colliders have zero friction; this model owns grip. Once per tick,
//! for each wheel:
//!
//! 1. **Contact.** A ray from the wheel centre along the frame's −up, of
//!    length `radius + contact_margin_m`, finds the ground point, normal and
//!    the body hit (the caller maps the body to a [`Surface`]).
//! 2. **Load** `Fz` comes from the caller (the corner spring force plus the
//!    unsprung weight), clamped at 0, and is 0 without contact.
//! 3. **Slip.** With `vx`, `vy` the contact velocity along the wheel's
//!    heading and side, and `ω r` the tread speed:
//!    `κ = (ω r − vx) / max(|vx|, v_min)` and `tan α = vy / (|vx| + v_min)`.
//! 4. **Brush model with combined slip:** `σx = κ / (1 + κ)`,
//!    `σy = tan α / (1 + κ)`, `σ = √(σx² + σy²)`, `θ = C / (3 μ Fz)`,
//!    `F = μ Fz f(θ σ)` with `f(s) = 3s − 3s² + s³` below 1 and 1 when
//!    sliding. `C` blends `cs` and `ca` by slip direction. `μ` falls from
//!    `mu_peak` to `mu_slide` as the slide speed rises, and with load
//!    (load sensitivity).
//! 5. **Stability.** Forces are applied for a whole tick, so each component
//!    is limited to what would stop its slip velocity within the tick
//!    (`m v / dt`, a dead-beat damper). This keeps a 60 Hz update stable at
//!    every speed.
//! 6. **Low speed.** Below `static_speed_mps` the force blends into a
//!    bristle: a spring on the integrated slip displacement plus a damper,
//!    clamped to `μ Fz`. A parked, braked vehicle on a slope then holds still
//!    instead of creeping.
//!
//! The longitudinal force acts on the wheel body at the contact point, so it
//! also brakes or drives the wheel's spin. The lateral force acts on the hub
//! body (spec 06b §4).

use glam::Vec3;
use serde::Deserialize;

use crate::types::{BodyHandle, CollisionGroups, QueryFilter, RayHit, groups};
use crate::vehicle::{Surface, SurfaceGrip, TireStats, VehicleError};
use crate::world::PhysicsWorld;

/// Global tyre-model constants: `data/tire_model.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TireModelDef {
    /// Format version; must be 1.
    pub version: u32,
    /// Extra ray length below the tyre radius for the contact query, m.
    pub contact_margin_m: f32,
    /// Speed floor in the slip denominators, m/s.
    pub slip_min_speed_mps: f32,
    /// Slide speed at which μ is halfway from peak to slide, m/s.
    pub slide_ref_mps: f32,
    /// Load sensitivity: μ falls by this fraction per unit of `Fz / nominal_load_n − 1`.
    pub load_sensitivity: f32,
    /// Nominal load for the sensitivity, N.
    pub nominal_load_n: f32,
    /// Below this speed the force blends into the static bristle, m/s.
    pub static_speed_mps: f32,
    /// Bristle stiffness as a fraction of the dead-beat stiffness `m / dt²`.
    pub bristle_stiffness: f32,
    /// Bristle damping as a fraction of the dead-beat damping `m / dt`.
    pub bristle_damping: f32,
    /// Fraction of the dead-beat limit the brush forces may use (≤ 1).
    pub deadbeat: f32,
    /// Pneumatic trail at zero slip, m: the self-aligning torque is
    /// `Mz = −t_p(s) · Fy`, with `t_p` falling to 0 as the tyre saturates.
    pub pneumatic_trail_m: f32,
    /// Camber thrust (FATE-107) as an equivalent slip angle: a wheel leaning
    /// by `γ` rad acts as if it slipped by `−k γ`, so it pulls toward its lean.
    pub camber_slip_per_rad: f32,
    /// Grip multiplier for a punctured tyre (spec 06b §10).
    pub puncture_grip: f32,
    /// Rolling radius multiplier for a punctured tyre.
    pub puncture_radius: f32,
    /// The foot brake's slip-ratio floor (FATE-121): below it the brake backs
    /// off, as ABS does, so the wheel stays near peak grip and keeps
    /// steering. The handbrake ignores it and locks.
    #[serde(default = "default_abs_slip")]
    pub abs_slip: f32,
}

fn default_abs_slip() -> f32 {
    -0.12
}

impl TireModelDef {
    /// Parses and checks `data/tire_model.ron`.
    pub fn parse(text: &str, path: &str) -> Result<Self, VehicleError> {
        let d: Self = ron::from_str(text).map_err(|e| VehicleError::Parse {
            path: path.into(),
            message: e.to_string(),
        })?;
        let bad = |m: &str| {
            Err(VehicleError::Invalid {
                path: path.into(),
                message: m.into(),
            })
        };
        if d.version != 1 {
            return bad("unsupported version");
        }
        if !(d.deadbeat > 0.0 && d.deadbeat <= 1.0) {
            return bad("deadbeat must be in (0, 1]");
        }
        if !(d.slip_min_speed_mps > 0.0 && d.slide_ref_mps > 0.0 && d.nominal_load_n > 0.0) {
            return bad("speeds and nominal load must be positive");
        }
        if !(d.abs_slip > -0.5 && d.abs_slip < 0.0) {
            return bad("abs_slip must be in (-0.5, 0)");
        }
        Ok(d)
    }
}

/// Per-wheel state carried between ticks.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TireState {
    /// Integrated longitudinal slip displacement of the bristle, m.
    pub bristle_x: f32,
    /// Integrated lateral slip displacement of the bristle, m.
    pub bristle_y: f32,
    /// A punctured tyre: less grip and a smaller rolling radius.
    pub punctured: bool,
}

/// What one wheel did this tick, for debugging and telemetry.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TireTelemetry {
    /// The ray found ground.
    pub contact: bool,
    /// Surface under the tyre.
    pub surface: Option<Surface>,
    /// Normal load, N.
    pub fz: f32,
    /// Slip ratio κ.
    pub kappa: f32,
    /// tan of the slip angle α.
    pub tan_alpha: f32,
    /// Longitudinal force along the heading, N (positive drives forward).
    pub fx: f32,
    /// Lateral force, N (positive pushes to the wheel's right).
    pub fy: f32,
    /// Friction coefficient used.
    pub mu: f32,
    /// Self-aligning torque about the contact normal, N·m (positive turns the
    /// wheel left, toward a slip to the right).
    pub mz: f32,
    /// Wheel lean against the ground normal, rad (positive: top toward the
    /// wheel's right). Static camber plus body roll and steering.
    pub lean: f32,
    /// Vertical deflection of a compliant tyre, m (FATE-113).
    pub deflection_m: f32,
    /// Its spring's force on the wheel, N.
    pub spring_n: f32,
}

/// One wheel's inputs.
#[derive(Copy, Clone, Debug)]
pub struct WheelInput<'a> {
    /// Wheel body (spins about its local X).
    pub wheel: BodyHandle,
    /// Hub body, which steers the wheel; the lateral force goes here.
    pub hub: BodyHandle,
    /// Unpunctured radius, m.
    pub radius: f32,
    /// Spin moment of inertia of the wheel, kg·m².
    pub spin_inertia: f32,
    /// The tyre's stats (grip per surface).
    pub tire: &'a TireStats,
    /// Normal load estimate (spring force plus unsprung weight), N.
    pub load_n: f32,
    /// Mass the corner carries, for the dead-beat limits, kg.
    pub corner_mass: f32,
    /// The frame's up direction (the ray goes along its negative).
    pub up: Vec3,
    /// Mechanical (caster) trail of the steering axis ahead of the contact
    /// patch, m; added to the pneumatic trail for the aligning torque.
    pub caster_trail_m: f32,
    /// The brake holds this wheel. Below the static speed the bristle then
    /// anchors the contact patch to the ground, not to the tread, so a
    /// parked vehicle holds even though the brake motor lets the wheel creep;
    /// above it, the longitudinal dead-beat limit uses the corner's mass, not
    /// the spin inertia, because the brake holds the spin (FATE-121).
    pub brake_hold: bool,
}

/// The brush curve: `f(s) = 3s − 3s² + s³` for `s < 1`, else 1.
pub fn brush(s: f32) -> f32 {
    if s >= 1.0 {
        1.0
    } else {
        s * (3.0 - 3.0 * s + s * s)
    }
}

/// Friction coefficient after the slide-speed blend and load sensitivity.
pub fn mu(def: &TireModelDef, g: &SurfaceGrip, slide_speed: f32, fz: f32) -> f32 {
    let blend = 1.0 / (1.0 + slide_speed / def.slide_ref_mps);
    let base = g.mu_slide + (g.mu_peak - g.mu_slide) * blend;
    let load = 1.0 - def.load_sensitivity * (fz / def.nominal_load_n - 1.0);
    base * load.clamp(0.5, 1.5)
}

/// Pneumatic trail at brush saturation `s = θσ`: `t0 (1−s)³ / (1 − s + s²/3)`
/// below 1, else 0 (the brush model's trail).
pub fn pneumatic_trail(t0: f32, s: f32) -> f32 {
    if s >= 1.0 {
        0.0
    } else {
        let q = 1.0 - s;
        t0 * q * q * q / (1.0 - s + s * s / 3.0)
    }
}

/// Pure brush-model force for a slip state: returns `(Fx, Fy)` where `Fx`
/// follows κ and `Fy` opposes `tan α`. Used by the model and the docs charts.
pub fn brush_force(
    def: &TireModelDef,
    g: &SurfaceGrip,
    kappa: f32,
    tan_alpha: f32,
    fz: f32,
    slide_speed: f32,
) -> (f32, f32, f32) {
    let m = mu(def, g, slide_speed, fz);
    if fz <= 0.0 {
        return (0.0, 0.0, m);
    }
    let denom = (1.0 + kappa).max(0.01);
    let sx = kappa / denom;
    let sy = tan_alpha / denom;
    let s2 = sx * sx + sy * sy;
    if s2 <= 1.0e-12 {
        return (0.0, 0.0, m);
    }
    let s = s2.sqrt();
    let c = ((g.cs * sx) * (g.cs * sx) + (g.ca * sy) * (g.ca * sy)).sqrt() / s;
    let theta = c / (3.0 * m * fz);
    let f = m * fz * brush(theta * s);
    (f * sx / s, -f * sy / s, m)
}

/// Computes one wheel's forces, applies them for the next step, updates its
/// state and returns telemetry. `surface_of` maps the ground body hit to a
/// surface. `dt` is the tick length.
pub fn apply<W: PhysicsWorld + ?Sized>(
    world: &mut W,
    def: &TireModelDef,
    w: &WheelInput<'_>,
    state: &mut TireState,
    dt: f32,
    surface_of: &dyn Fn(&RayHit) -> Surface,
) -> TireTelemetry {
    // A tyre with its own nominal load judges load sensitivity from it.
    let local;
    let def = match w.tire.nominal_load_n {
        Some(n) => {
            local = TireModelDef {
                nominal_load_n: n,
                ..def.clone()
            };
            &local
        }
        None => def,
    };
    let mut out = TireTelemetry::default();
    let ws = world.body_state(w.wheel);
    let radius = if state.punctured {
        w.radius * def.puncture_radius
    } else {
        w.radius
    };
    let up = w.up.normalize_or_zero();
    let filter = QueryFilter {
        groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
        exclude_body: Some(w.wheel),
        exclude_sensors: true,
        exclude_fixed: false,
    };
    let Some(hit) = world.raycast(ws.pos, -up, radius + def.contact_margin_m, filter) else {
        state.bristle_x = 0.0;
        state.bristle_y = 0.0;
        return out;
    };
    let surface = surface_of(&hit);
    let Some(grip) = w.tire.surfaces.get(&surface) else {
        return out;
    };
    let fz = w.load_n.max(0.0);
    out.contact = true;
    out.surface = Some(surface);
    out.fz = fz;

    // Contact frame: the heading is along the ground, square to the spin
    // axis, so steering and static toe (FATE-107) both turn it.
    let n = hit.normal.normalize_or_zero();
    let axle = ws.rot * Vec3::X;
    let heading = n.cross(axle).normalize_or_zero();
    let side = heading.cross(n).normalize_or_zero(); // the wheel's right
    let v = ws.lin_vel;
    let vx = v.dot(heading);
    let vy_ground = v.dot(side);
    // Camber thrust: a lean toward the right acts as a slip to the left.
    let lean = -libm::asinf(axle.dot(n).clamp(-1.0, 1.0));
    out.lean = lean;
    let vy = vy_ground - def.camber_slip_per_rad * lean * vx.abs();
    let tread = -ws.ang_vel.dot(axle) * radius;
    let vmin = def.slip_min_speed_mps;
    let kappa = (tread - vx) / vx.abs().max(vmin);
    let tan_alpha = vy / (vx.abs() + vmin);
    let slip_x = tread - vx; // tread runs ahead of the ground when positive
    let hold = w.brake_hold && vx.abs() < def.static_speed_mps;
    let slide = (slip_x * slip_x + vy * vy).sqrt();
    let mut g = *grip;
    if state.punctured {
        g.mu_peak *= def.puncture_grip;
        g.mu_slide *= def.puncture_grip;
    }
    let (mut fx, mut fy, m) = brush_force(def, &g, kappa, tan_alpha, fz, slide);
    // Saturation of the lateral brush for the trail.
    let sat = if fz > 0.0 {
        let denom = (1.0 + kappa).max(0.01);
        let sy = (tan_alpha / denom).abs();
        let sx = kappa / denom;
        let s = (sx * sx + sy * sy).sqrt();
        let c = if s > 1e-9 {
            ((g.cs * sx).powi(2) + (g.ca * sy).powi(2)).sqrt() / s
        } else {
            g.ca
        };
        c / (3.0 * m * fz) * s
    } else {
        1.0
    };
    out.kappa = kappa;
    out.tan_alpha = tan_alpha;
    out.mu = m;

    // Dead-beat limits: never more than stops the slip within the tick.
    let m_lat = w.corner_mass.max(1.0);
    let m_spin = w.spin_inertia.max(1.0e-3) / (radius * radius);
    // A braked wheel's spin is held by its brake in the solver, so the tyre
    // force cannot reverse the slip within the tick through the light spin
    // inertia; only the corner moves (FATE-121). Otherwise a braked wheel
    // near peak slip had its force capped in proportion to its speed.
    let m_long = if w.brake_hold {
        m_lat
    } else {
        1.0 / (1.0 / m_lat + 1.0 / m_spin)
    };
    let lim_x = def.deadbeat * m_long * slip_x.abs() / dt;
    let lim_y = def.deadbeat * m_lat * vy.abs() / dt;
    fx = fx.clamp(-lim_x, lim_x);
    fy = fy.clamp(-lim_y, lim_y);

    // Low-speed bristle: spring on integrated slip plus a damper, ≤ μ Fz.
    let wgt = (1.0 - vx.abs() / def.static_speed_mps).clamp(0.0, 1.0);
    if wgt > 0.0 {
        // Holding: the patch is anchored to the ground, not the creeping tread.
        let slip_x = if hold { -vx } else { slip_x };
        let vy = vy_ground;
        state.bristle_x += slip_x * dt;
        state.bristle_y += vy * dt;
        let kx = def.bristle_stiffness * m_long / (dt * dt);
        let ky = def.bristle_stiffness * m_lat / (dt * dt);
        let cx = def.bristle_damping * m_long / dt;
        let cy = def.bristle_damping * m_lat / dt;
        let mut bx = kx * state.bristle_x + cx * slip_x;
        let mut by = -(ky * state.bristle_y + cy * vy);
        let cap = m * fz;
        let mag = (bx * bx + by * by).sqrt();
        if mag > cap && mag > 0.0 {
            // Sliding: scale back and let the bristle slip to the limit.
            let k = cap / mag;
            bx *= k;
            by *= k;
            state.bristle_x = (bx - cx * slip_x) / kx;
            state.bristle_y = -(by + cy * vy) / ky;
        }
        fx = fx * (1.0 - wgt) + bx * wgt;
        fy = fy * (1.0 - wgt) + by * wgt;
    } else {
        state.bristle_x = 0.0;
        state.bristle_y = 0.0;
    }

    let patch = hit.point;
    world.apply_force_at(w.wheel, heading * fx, patch);
    world.apply_force_at(w.hub, side * fy, patch);
    // Self-aligning torque: the lateral force acts behind the steering axis
    // by the pneumatic plus caster trail, turning the wheel toward its travel.
    // `fy` is along the wheel's right; a moment about +n (up) turns left.
    let trail = pneumatic_trail(def.pneumatic_trail_m, sat) + w.caster_trail_m;
    let mz = fy * trail;
    world.apply_torque(w.hub, n * mz);
    out.fx = fx;
    out.fy = fy;
    out.mz = mz;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> TireModelDef {
        TireModelDef {
            version: 1,
            contact_margin_m: 0.05,
            slip_min_speed_mps: 0.5,
            slide_ref_mps: 4.0,
            load_sensitivity: 0.0,
            nominal_load_n: 4000.0,
            static_speed_mps: 1.0,
            bristle_stiffness: 0.2,
            bristle_damping: 0.6,
            deadbeat: 0.8,
            pneumatic_trail_m: 0.035,
            camber_slip_per_rad: 0.0,
            puncture_grip: 0.4,
            puncture_radius: 0.85,
            abs_slip: -0.12,
        }
    }

    const ASPHALT: SurfaceGrip = SurfaceGrip {
        mu_peak: 1.0,
        mu_slide: 0.85,
        cs: 90_000.0,
        ca: 80_000.0,
    };

    #[test]
    fn the_brush_curve_is_smooth_and_saturates() {
        assert_eq!(brush(0.0), 0.0);
        assert!((brush(1.0) - 1.0).abs() < 1e-6);
        assert_eq!(brush(2.0), 1.0);
        // Slope 3 at the origin, 0 at s = 1.
        assert!((brush(1e-4) / 1e-4 - 3.0).abs() < 1e-2);
    }

    #[test]
    fn small_slip_is_linear_in_the_stiffness() {
        let d = def();
        let (fx, fy, _) = brush_force(&d, &ASPHALT, 0.001, 0.0, 4000.0, 0.0);
        assert!((fx - 90.0).abs() < 1.0, "Fx {fx}");
        assert_eq!(fy, 0.0);
        let (_, fy, _) = brush_force(&d, &ASPHALT, 0.0, 0.001, 4000.0, 0.0);
        assert!((fy + 80.0).abs() < 1.0, "Fy {fy}");
    }

    #[test]
    fn large_slip_saturates_at_mu_fz() {
        let d = def();
        let (fx, fy, m) = brush_force(&d, &ASPHALT, 0.6, 0.3, 4000.0, 20.0);
        let f = (fx * fx + fy * fy).sqrt();
        assert!((f - m * 4000.0).abs() < 1.0);
        assert!(m < 0.9 && m > 0.85, "sliding μ {m}");
    }

    /// FATE-121: a locked tyre slides, so the friction circle points along
    /// the slide and leaves only μ Fz sin α to the side: almost no cornering
    /// grip at small slip angles, whatever the cornering stiffness.
    #[test]
    fn a_locked_tyre_keeps_only_the_sliding_side_force() {
        let d = def();
        for a_deg in [2.0f32, 5.0, 10.0, 20.0] {
            let ta = libm::tanf(a_deg.to_radians());
            let v = 14.0;
            let slide = v * (1.0 + ta * ta).sqrt();
            let (fx, fy, m) = brush_force(&d, &ASPHALT, -1.0, ta, 4000.0, slide);
            let f = (fx * fx + fy * fy).sqrt();
            assert!((f - m * 4000.0).abs() < 1.0, "α {a_deg}: |F| {f}");
            let side = fy.abs() / f;
            let want = libm::sinf(a_deg.to_radians());
            assert!(
                (side - want).abs() < 0.01,
                "α {a_deg}: side share {side}, want {want}"
            );
            // Rolling at the same slip angle grips far more to the side.
            let (_, fy_roll, _) = brush_force(&d, &ASPHALT, 0.0, ta, 4000.0, ta * v);
            assert!(
                fy_roll.abs() > 2.5 * fy.abs(),
                "α {a_deg}: rolling {fy_roll}, locked {fy}"
            );
        }
    }
}
