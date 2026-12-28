//! Vehicle definitions: `data/vehicles/*.ron` (spec 06b §1).

use serde::Deserialize;

use super::VehicleError;
use super::part::JointTemplate;

/// Vehicle classes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum VehicleClass {
    /// The Phase 1 4x4 pickup.
    Pickup4x4,
    /// Saloon and police car (FATE-109).
    Car,
    /// Panel van and ambulance.
    Van,
    /// Armoured car and cash van.
    Armoured,
    /// Box or cab truck.
    Truck,
    /// City bus.
    Bus,
    /// Semi tractor (tows a trailer).
    SemiTractor,
    /// Towed trailer.
    Trailer,
    /// A prop: rigid bodies, no driving.
    Prop,
}

/// Performance targets a vehicle's tests check (FATE-109): its class band.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetsDef {
    /// Acceleration is timed from rest to this speed, km/h (100, or 80 for
    /// a governed bus).
    pub accel_to_kmh: f32,
    /// Acceleration time band, s.
    pub accel_s: (f32, f32),
    /// Top speed band, km/h.
    pub top_kmh: (f32, f32),
}

/// One part mounted at an anchor.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountDef {
    /// The anchor on an already-mounted part (after `{s}` substitution).
    pub anchor: String,
    /// Part id from the library.
    pub part: String,
    /// Replaces `{s}` in this part's anchor and hull names, for example `fl`.
    #[serde(default)]
    pub suffix: String,
    /// Mirror the part's anchor positions and attach point in X (left side).
    #[serde(default)]
    pub mirror: bool,
    /// A node in the vehicle model that places this part and draws it,
    /// for example `wheel_fl`. Without it a part from the model is placed at
    /// its own node and a primitive part at the anchor.
    #[serde(default)]
    pub node: Option<String>,
}

/// An extra joint between two anchors on mounted parts (springs, anti-roll bars).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkDef {
    /// Anchor on the first body.
    pub a: String,
    /// Anchor on the second body.
    pub b: String,
    /// The joint.
    pub joint: JointTemplate,
}

/// Steering controller tuning (spec 06b §2).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SteeringDef {
    /// Full lock when stopped, rad.
    pub max_rad: f32,
    /// Fastest change of the commanded angle, rad/s.
    pub rate_rad_s: f32,
    /// Full lock at and above `min_at_mps`, rad.
    pub min_rad: f32,
    /// Speed at which full lock reaches `min_rad`, m/s.
    pub min_at_mps: f32,
    /// Proportional gain from angle error to hub motor speed, 1/s.
    pub gain: f32,
    /// Integral gain, 1/s², which removes the steady toe error the tyres'
    /// drag leaves under a proportional hold.
    pub integral_gain: f32,
    /// Torque limit of the steering motor, N·m.
    pub max_torque_nm: f32,
    /// Caster trail of the front hubs, m: the aligning torque's lever.
    pub caster_trail_m: f32,
    /// Steering-motor torque limit with the wheel centred, N·m: low enough
    /// that the aligning torque centres the wheels, as with hands off.
    pub centred_torque_nm: f32,
    /// Ackermann percentage (FATE-107): 0 steers both front wheels to the
    /// same angle, 100 puts the turn centre on the rear axle line, and
    /// negative values give anti-Ackermann.
    #[serde(default)]
    pub ackermann_pct: f32,
    /// Bump steer (FATE-107): toe change of a front wheel per metre of
    /// bump travel, rad/m. Positive steers a compressed wheel outward (toe-out).
    #[serde(default)]
    pub bump_steer_rad_per_m: f32,
    /// Steering damper (FATE-107), N·m·s/rad: a torque against each front
    /// hub's steering rate relative to its arm, which stops shimmy while the
    /// hold eases off around centre.
    #[serde(default)]
    pub damper_nms_rad: f32,
    /// Steering trim, rad (FATE-109): a fixed offset on the steering target,
    /// the alignment shop's thrust-angle correction, so a vehicle whose mass
    /// is not centred still tracks straight with the wheel straight.
    #[serde(default)]
    pub trim_rad: f32,
}

impl SteeringDef {
    /// Front wheel steering angles `[left, right]`, rad (positive turns
    /// left), for a mean angle `delta` (FATE-107).
    ///
    /// Full Ackermann puts both wheels square to radii from one centre on the
    /// rear axle line: `cot δo − cot δi = T / L`, with `R = L / tan δ` to the
    /// centre line, `δi = atan(L / (R − T/2))` and `δo = atan(L / (R + T/2))`.
    /// `ackermann_pct` blends from parallel (0) toward that (100).
    pub fn wheel_angles(&self, delta: f32, wheelbase_m: f32, track_m: f32) -> [f32; 2] {
        let mag = delta.abs();
        if mag < 1e-6 || wheelbase_m <= 0.0 {
            return [delta, delta];
        }
        let r = wheelbase_m / libm::tanf(mag);
        let inner = libm::atanf(wheelbase_m / (r - 0.5 * track_m).max(1e-3));
        let outer = libm::atanf(wheelbase_m / (r + 0.5 * track_m));
        let p = self.ackermann_pct / 100.0;
        let inner = mag + p * (inner - mag);
        let outer = mag + p * (outer - mag);
        if delta > 0.0 {
            // Turning left: the left wheel is inside.
            [inner, outer]
        } else {
            [-outer, -inner]
        }
    }
}

/// Largest steering trim a vehicle file may set, rad (0.5°, FATE-109).
pub const MAX_TRIM_RAD: f32 = 0.008_726_646;

/// Static toe and camber of one axle (FATE-107).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxleAlignmentDef {
    /// Toe per wheel, degrees; positive is toe-in (the front of the wheel points inward).
    pub toe_deg: f32,
    /// Camber, degrees; negative leans the top of the wheel inward.
    pub camber_deg: f32,
}

/// Wheel alignment (FATE-107), applied when the vehicle is assembled.
///
/// Toe and camber turn each wheel's spin axis. Caster and kingpin
/// inclination tilt the steering axes (the revolute joints at the
/// `ANCHOR_steer_*` anchors), so steering also changes camber, as on a car.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlignmentDef {
    /// Front axle.
    pub front: AxleAlignmentDef,
    /// Rear axle.
    pub rear: AxleAlignmentDef,
    /// Caster angle, degrees: the top of the steering axis leans rearward.
    pub caster_deg: f32,
    /// Kingpin inclination, degrees: the top of the steering axis leans inward.
    pub kpi_deg: f32,
}

/// Damper and end-stop tuning of one axle's corners (FATE-107). Compression
/// `c` is measured from the spring link's rest length (positive is bump);
/// compression speed `v` is positive in bump and negative in rebound.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CornerSuspensionDef {
    /// Progressive spring: the rate rises by this fraction per metre of
    /// compression, 1/m. `F = k c (1 + p c)` for `c > 0`; 0 is linear.
    #[serde(default)]
    pub progressive_per_m: f32,
    /// Bump damping below `knee_mps`, N·s/m.
    pub bump_low_ns_m: f32,
    /// Bump damping above `knee_mps`, N·s/m.
    pub bump_high_ns_m: f32,
    /// Rebound damping below `knee_mps`, N·s/m.
    pub rebound_low_ns_m: f32,
    /// Rebound damping above `knee_mps`, N·s/m.
    pub rebound_high_ns_m: f32,
    /// Damper speed where the low-speed rate gives way to the high-speed rate, m/s.
    pub knee_mps: f32,
    /// Compression at which the bump stop touches, m.
    pub bump_stop_at_m: f32,
    /// Bump-stop rate: `F = k e²` for `e` metres past touch, N/m².
    pub bump_stop_n_m2: f32,
    /// Extension (negative compression) at which the droop stop touches, m.
    pub droop_at_m: f32,
    /// Droop-stop rate: `F = −k e²` for `e` metres past touch, N/m².
    pub droop_stop_n_m2: f32,
}

impl CornerSuspensionDef {
    /// Spring and end-stop force at compression `c` m for a linear rate `k`
    /// N/m, and its slope `dF/dc` (FATE-107). Positive force pushes the
    /// spring's ends apart.
    ///
    /// `F = k c (1 + p c⁺) + k_b ((c − c_b)⁺)² − k_d ((−c − d)⁺)²`, where
    /// `x⁺ = max(x, 0)`, `c_b` is `bump_stop_at_m` and `d` is `droop_at_m`.
    pub fn spring(&self, k: f32, c: f32) -> (f32, f32) {
        let p = self.progressive_per_m;
        let (mut f, mut rate) = if c > 0.0 {
            (k * c * (1.0 + p * c), k * (1.0 + 2.0 * p * c))
        } else {
            (k * c, k)
        };
        let e = c - self.bump_stop_at_m;
        if e > 0.0 {
            f += self.bump_stop_n_m2 * e * e;
            rate += 2.0 * self.bump_stop_n_m2 * e;
        }
        let e = -c - self.droop_at_m;
        if e > 0.0 {
            f -= self.droop_stop_n_m2 * e * e;
            rate += 2.0 * self.droop_stop_n_m2 * e;
        }
        (f, rate)
    }

    /// Damper force at compression speed `v` m/s (positive in bump), N:
    /// the low-speed rate up to the knee, then the high-speed rate.
    pub fn damper(&self, v: f32) -> f32 {
        let (low, high) = if v >= 0.0 {
            (self.bump_low_ns_m, self.bump_high_ns_m)
        } else {
            (self.rebound_low_ns_m, self.rebound_high_ns_m)
        };
        let s = v.abs();
        let f = if s <= self.knee_mps {
            low * s
        } else {
            low * self.knee_mps + high * (s - self.knee_mps)
        };
        f * v.signum()
    }
}

/// Suspension feel (FATE-107): progressive springs, two-rate bump and
/// rebound damping and progressive end stops on the spring links.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuspensionDef {
    /// Front corners.
    pub front: CornerSuspensionDef,
    /// Rear corners.
    pub rear: CornerSuspensionDef,
}

/// Brake torques.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrakeDef {
    /// Brake torque per wheel at full brake, N·m.
    pub brake_torque_nm: f32,
    /// Handbrake torque on each rear wheel, N·m.
    pub handbrake_torque_nm: f32,
}

/// Which differential parts the drivetrain uses (FATE-24). The engine,
/// gearbox and power cell are the mounted parts of those kinds.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrivetrainSpec {
    /// Front axle differential part id.
    pub front_diff: String,
    /// Rear axle differential part id.
    pub rear_diff: String,
    /// Centre differential part id (locked in low range).
    pub centre_diff: String,
    /// Driven axles by letter (`f`, `m`, `r`, FATE-109); empty drives every axle.
    #[serde(default)]
    pub driven: Vec<String>,
    /// Where the drive torque reacts (FATE-109). Defaults to the axle.
    #[serde(default)]
    pub reaction: DriveReaction,
}

/// Where a driven wheel's torque reaction goes (FATE-109): to the body the
/// differential is mounted on.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub enum DriveReaction {
    /// A live axle: the diff is in the axle housing, so the reaction loads
    /// the suspension arm (the pickup).
    #[default]
    Axle,
    /// Independent suspension: the diff is on the chassis, so the reaction
    /// pitches the chassis and the arm carries only the tyre's force.
    Chassis,
}

/// Aerodynamic and rolling drag (FATE-24).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AeroDef {
    /// Drag area C_d·A, m².
    pub cd_a_m2: f32,
    /// Rolling-resistance coefficient.
    pub rolling: f32,
    /// Air density, kg/m³.
    pub air_density: f32,
}

/// A vehicle's controller tuning.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerDef {
    /// Steering.
    pub steering: SteeringDef,
    /// Brakes.
    pub brakes: BrakeDef,
}

/// An anti-roll bar: a torsion spring between the arms mounted at two anchors.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AntiRollDef {
    /// Anchor where the left arm is mounted, for example `ANCHOR_susp_fl`.
    pub left: String,
    /// Anchor where the right arm is mounted.
    pub right: String,
    /// Torsional stiffness, N·m per radian of arm-angle difference.
    pub stiffness_nm_rad: f32,
}

/// Impact breakage until the damage model (FATE-31): a contact on the frame
/// or bed above `min_impulse_ns` breaks off the panels mounted within
/// `radius_m` of the contact point.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImpactBreakDef {
    /// Contact impulse in one substep that counts as a crash, N·s.
    pub min_impulse_ns: f32,
    /// Panels mounted this close to the contact point break off, m.
    pub radius_m: f32,
}

/// Impact solver boost (FATE-106, ADR 0005): after a hard hit, the vehicle's
/// joints get extra solver iterations for a few ticks.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImpactBoostDef {
    /// A frame or bed contact impulse in one substep above this triggers it, N·s.
    pub contact_impulse_ns: f32,
    /// A frame velocity change in one tick above this triggers it, m/s.
    pub delta_v_mps: f32,
    /// Extra solver iterations while boosted.
    pub iterations: u32,
    /// How many ticks the boost lasts.
    pub ticks: u32,
    /// Look-ahead: above `min_speed_mps`, a box the size of the vehicle is
    /// swept along its velocity for this many seconds; a face-on hit starts
    /// the boost before the impact, s.
    pub lookahead_s: f32,
    /// No look-ahead below this speed, m/s.
    pub min_speed_mps: f32,
    /// Half extents of the look-ahead box, m (x right, y up, z forward).
    pub probe_half_extents: (f32, f32, f32),
}

/// A box of a cargo area, in vehicle space.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoWallDef {
    /// Name, for example `floor` or `tailgate`.
    pub name: String,
    /// Half-extents, m.
    pub half: (f32, f32, f32),
    /// Centre in vehicle space, m.
    pub at: (f32, f32, f32),
}

/// Where a vehicle carries cargo (FATE-32): the part that holds it (the bed),
/// the extra load surfaces that cargo rests on, and the tie-down anchors.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoAreaDef {
    /// Id of the mounted part that carries the cargo, for example `bed.pickup_utility`.
    pub part: String,
    /// Load surfaces added to that part's body; they meet only cargo.
    #[serde(default)]
    pub walls: Vec<CargoWallDef>,
    /// The load volume in vehicle space (centre, half-extents), m: where items
    /// are placed, and outside which (plus a margin) they have fallen out.
    pub volume: ((f32, f32, f32), (f32, f32, f32)),
    /// Tie-down anchors on the cargo part (`ANCHOR_tie_*`) for straps.
    #[serde(default)]
    pub ties: Vec<String>,
}

/// A vehicle: a frame, the parts mounted on it, and extra links.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VehicleDef {
    /// Format version; must be 1.
    pub version: u32,
    /// Unique id, for example `vehicle.pickup_4x4`.
    pub id: String,
    /// Vehicle class.
    pub class: VehicleClass,
    /// The vehicle glb whose `ANCHOR_*` empties and part nodes give positions.
    /// `None` for a primitive vehicle: anchors come from the part files.
    #[serde(default)]
    pub model: Option<String>,
    /// Root part id.
    pub frame: String,
    /// Frame origin in vehicle space when it has no model node, m.
    #[serde(default)]
    pub frame_at: (f32, f32, f32),
    /// Parts, mounted in order. A mount's anchor must belong to an earlier part.
    pub mounts: Vec<MountDef>,
    /// Extra joints, added after every mount.
    #[serde(default)]
    pub links: Vec<LinkDef>,
    /// Anti-roll bars (FATE-23).
    #[serde(default)]
    pub anti_roll: Vec<AntiRollDef>,
    /// Controller tuning (FATE-23).
    #[serde(default)]
    pub controller: Option<ControllerDef>,
    /// Impact breakage (FATE-23, until FATE-31).
    #[serde(default)]
    pub impact_break: Option<ImpactBreakDef>,
    /// Drivetrain differentials (FATE-24).
    #[serde(default)]
    pub drivetrain: Option<DrivetrainSpec>,
    /// Drag (FATE-24).
    #[serde(default)]
    pub aero: Option<AeroDef>,
    /// Impact solver boost (FATE-106).
    #[serde(default)]
    pub impact_boost: Option<ImpactBoostDef>,
    /// Wheel alignment (FATE-107).
    #[serde(default)]
    pub alignment: Option<AlignmentDef>,
    /// Suspension feel (FATE-107).
    #[serde(default)]
    pub suspension: Option<SuspensionDef>,
    /// Cargo area (FATE-32).
    #[serde(default)]
    pub cargo: Option<CargoAreaDef>,
    /// Performance targets (FATE-109).
    #[serde(default)]
    pub targets: Option<TargetsDef>,
    /// Where the frame's centre of mass sits, vehicle space, m (FATE-109).
    /// `None` puts it at the frame hulls' centroid, which for a body shell
    /// (a box truck's box, a bus) is far higher than the real chassis mass.
    #[serde(default)]
    pub frame_com: Option<(f32, f32, f32)>,
    /// Weapon mounts (FATE-109): where swappable weapons go. The class sets
    /// how many and what size.
    #[serde(default)]
    pub weapon_mounts: Vec<WeaponMountDef>,
    /// The coupling a towed vehicle locks onto (FATE-109): the semi's fifth
    /// wheel.
    #[serde(default)]
    pub hitch: Option<HitchDef>,
    /// How this vehicle is towed (FATE-109): the trailer's kingpin.
    #[serde(default)]
    pub towed: Option<TowedDef>,
    /// Walking-beam tandems (FATE-109): two corners on one beam, which
    /// shares the load between them.
    #[serde(default)]
    pub walking_beams: Vec<WalkingBeamDef>,
}

/// A walking beam (FATE-109): the two corners of a tandem on one side.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalkingBeamDef {
    /// The front corner, `ml`.
    pub front: String,
    /// The rear corner, `rl`.
    pub rear: String,
    /// How much of the springs' stiffness the beam takes out of the mode
    /// where the two axles move opposite ways, 0 to 1 (1: an ideal beam).
    pub share: f32,
}

/// A tractor's coupling (FATE-109): an anchor the towed vehicle's kingpin
/// locks onto.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HitchDef {
    /// The anchor on a mounted part (the fifth-wheel plate,
    /// `ANCHOR_fifth_wheel`), or a model node on the frame
    /// (`ANCHOR_mount_body`).
    pub anchor: String,
    /// How the coupling moves.
    #[serde(default)]
    pub kind: HitchKind,
    /// Articulation limit either way about the vertical, rad.
    pub yaw_limit_rad: f32,
    /// The coupling breaks when its solver impulse exceeds this, N·s: in one
    /// substep, or summed over `break_window_s`.
    pub break_impulse_ns: f32,
    /// Sum the coupling's impulse over about this long before comparing it
    /// with `break_impulse_ns`, s (an exponential window). One substep's
    /// impulse spikes with solver noise; the sum follows the load. `None`
    /// compares one substep's.
    #[serde(default)]
    pub break_window_s: Option<f32>,
}

/// How a coupling moves (FATE-109).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub enum HitchKind {
    /// Swivels about the anchor's up axis within `yaw_limit_rad` (a fifth
    /// wheel).
    #[default]
    Swivel,
    /// Rigid until it breaks (a body carried on a truck's frame).
    Fixed,
}

/// How a vehicle is towed (FATE-109).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TowedDef {
    /// The model anchor that locks into the hitch, `ANCHOR_kingpin`.
    pub kingpin: String,
}

/// How big a weapon a mount takes (FATE-109).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub enum MountSize {
    /// A light machine gun.
    Light,
    /// An autocannon.
    Medium,
    /// A rocket pod or heavy gun.
    Heavy,
}

impl MountSize {
    /// The size word in a weapon part's id (`weapon.mg_light`).
    pub fn word(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Medium => "medium",
            Self::Heavy => "heavy",
        }
    }

    /// The HUD's one-letter size (`L`, `M`, `H`).
    pub fn letter(self) -> char {
        match self {
            Self::Light => 'L',
            Self::Medium => 'M',
            Self::Heavy => 'H',
        }
    }

    /// Whether a weapon part with id `part_id` fits a mount of this size.
    pub fn fits(self, part_id: &str) -> bool {
        part_id.contains(self.word())
    }
}

/// One weapon mount on a vehicle (FATE-109). A part mounted at `anchor` in
/// `mounts` is the fitted weapon; with none there the mount is empty.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponMountDef {
    /// The anchor a weapon mounts at, `ANCHOR_mount_<place>`.
    pub anchor: String,
    /// The weapon size it takes.
    pub size: MountSize,
    /// Short label for the HUD and garage, `HOOD L`.
    pub label: String,
    /// Vehicle-space position when no model node or part anchor has this
    /// name; the mount then sits on the frame, its X along the vehicle's up.
    #[serde(default)]
    pub pos: Option<(f32, f32, f32)>,
}

impl VehicleDef {
    /// Parses and checks a vehicle file.
    pub fn parse(text: &str, path: &str) -> Result<Self, VehicleError> {
        let v: Self = ron::from_str(text).map_err(|e| VehicleError::Parse {
            path: path.into(),
            message: e.to_string(),
        })?;
        if v.version != 1 {
            return Err(VehicleError::Invalid {
                path: path.into(),
                message: format!("unsupported version {}", v.version),
            });
        }
        // The steering trim corrects a small thrust angle; a large one would
        // hide a geometry bug (FATE-109).
        if let Some(c) = &v.controller
            && c.steering.trim_rad.abs() > MAX_TRIM_RAD
        {
            return Err(VehicleError::Invalid {
                path: path.into(),
                message: format!(
                    "steering trim {} rad is over the {MAX_TRIM_RAD} rad (0.5°) cap",
                    c.steering.trim_rad
                ),
            });
        }
        // Weapon mounts: unique anchors and labels, short labels.
        let mut seen = std::collections::BTreeSet::new();
        for m in &v.weapon_mounts {
            let bad = if !m.anchor.starts_with("ANCHOR_mount") {
                Some(format!(
                    "weapon mount {} must be an ANCHOR_mount_* anchor",
                    m.anchor
                ))
            } else if !seen.insert(m.anchor.clone()) || !seen.insert(format!("label:{}", m.label)) {
                Some(format!(
                    "weapon mount {} or label {} repeats",
                    m.anchor, m.label
                ))
            } else if m.label.is_empty() || m.label.chars().count() > 8 {
                Some(format!(
                    "weapon mount label {:?} must be 1 to 8 characters",
                    m.label
                ))
            } else {
                None
            };
            if let Some(message) = bad {
                return Err(VehicleError::Invalid {
                    path: path.into(),
                    message,
                });
            }
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steering(pct: f32) -> SteeringDef {
        SteeringDef {
            max_rad: 0.6,
            rate_rad_s: 2.5,
            min_rad: 0.25,
            min_at_mps: 33.3,
            gain: 12.0,
            integral_gain: 40.0,
            max_torque_nm: 3000.0,
            caster_trail_m: 0.03,
            centred_torque_nm: 150.0,
            ackermann_pct: pct,
            bump_steer_rad_per_m: 0.0,
            damper_nms_rad: 0.0,
            trim_rad: 0.0,
        }
    }

    #[test]
    fn full_ackermann_meets_the_cot_rule() {
        let (l, t) = (3.081, 1.297);
        for delta in [0.05_f32, 0.3, 0.6, -0.4] {
            let [left, right] = steering(100.0).wheel_angles(delta, l, t);
            let (inner, outer) = if delta > 0.0 {
                (left, right)
            } else {
                (-right, -left)
            };
            let lhs = 1.0 / libm::tanf(outer) - 1.0 / libm::tanf(inner);
            assert!((lhs - t / l).abs() < 1e-4, "{delta}: {lhs} vs {}", t / l);
            assert!(inner > outer);
        }
    }

    #[test]
    fn parallel_and_anti_ackermann() {
        let [l, r] = steering(0.0).wheel_angles(0.4, 3.0, 1.5);
        assert_eq!(l, r);
        let [l, r] = steering(-50.0).wheel_angles(0.4, 3.0, 1.5);
        // Anti-Ackermann: the outer (right) wheel steers more.
        assert!(r > l);
        assert_eq!(steering(100.0).wheel_angles(0.0, 3.0, 1.5), [0.0, 0.0]);
    }

    fn corner() -> CornerSuspensionDef {
        CornerSuspensionDef {
            progressive_per_m: 1.0,
            bump_low_ns_m: 3000.0,
            bump_high_ns_m: 1500.0,
            rebound_low_ns_m: 4500.0,
            rebound_high_ns_m: 2500.0,
            knee_mps: 0.15,
            bump_stop_at_m: 0.2,
            bump_stop_n_m2: 2.5e7,
            droop_at_m: 0.03,
            droop_stop_n_m2: 2.5e7,
        }
    }

    #[test]
    fn spring_rate_is_the_slope_of_the_force() {
        let c = corner();
        for x in [-0.06_f32, -0.01, 0.0, 0.05, 0.12, 0.21, 0.25] {
            let h = 1e-4;
            let (f0, rate) = c.spring(28_000.0, x);
            let (f1, _) = c.spring(28_000.0, x + h);
            let (fm, _) = c.spring(28_000.0, x - h);
            let numeric = (f1 - fm) / (2.0 * h);
            assert!(
                (numeric - rate).abs() / rate < 0.02,
                "at {x}: {numeric} vs {rate} (F {f0})"
            );
        }
        // Worked example: 5 cm into the bump stop adds 2.5e7 × 0.05² N.
        let (with, _) = c.spring(28_000.0, 0.25);
        let base = 28_000.0 * 0.25 * 1.25;
        assert!((with - base - 62_500.0).abs() < 1.0);
    }

    #[test]
    fn damper_has_two_rates_each_way() {
        let c = corner();
        assert!((c.damper(0.1) - 300.0).abs() < 1e-3);
        assert!((c.damper(0.35) - (450.0 + 1500.0 * 0.2)).abs() < 1e-3);
        assert!((c.damper(-0.1) + 450.0).abs() < 1e-3);
        assert!((c.damper(-0.35) + (675.0 + 2500.0 * 0.2)).abs() < 1e-3);
        assert_eq!(c.damper(0.0), 0.0);
    }
}
