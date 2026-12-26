//! Vehicle definitions: `data/vehicles/*.ron` (spec 06b §1).

use serde::Deserialize;

use super::VehicleError;
use super::part::JointTemplate;

/// Vehicle classes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum VehicleClass {
    /// The Phase 1 4x4 pickup.
    Pickup4x4,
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
    /// Self-centring: with the wheel centred, steer against the yaw rate by
    /// this many radians per rad/s, standing in for caster's aligning torque.
    pub yaw_damping_s: f32,
    /// Straight-line assist: with the wheel centred, steer back toward the
    /// heading held when it was centred, rad per rad of heading error.
    /// A driver aid standing in for tyre self-alignment; 0 turns it off.
    pub heading_hold: f32,
}

/// The temporary wheel-motor drive used until the drivetrain (FATE-24) and
/// tyre model (FATE-25) land.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TempDriveDef {
    /// Wheel surface speed at full throttle, m/s.
    pub max_speed_mps: f32,
    /// Motor torque per wheel, N·m.
    pub drive_torque_nm: f32,
    /// Brake torque per wheel at full brake, N·m.
    pub brake_torque_nm: f32,
    /// Handbrake torque on each rear wheel, N·m.
    pub handbrake_torque_nm: f32,
    /// Fastest rise of the applied throttle, per second (launch control).
    pub throttle_rate: f32,
    /// Traction control: the wheel surface runs at most this much faster
    /// than the ground, m/s.
    pub max_slip_mps: f32,
    /// Locked-diff coupling: each wheel gets `−lock × (ω − ω_mean)` extra
    /// torque, N·m per rad/s (spec 06b §3 "Locking").
    pub lock_nm_per_rad_s: f32,
}

/// A vehicle's controller tuning.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerDef {
    /// Steering.
    pub steering: SteeringDef,
    /// Temporary drive.
    pub drive: TempDriveDef,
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
        Ok(v)
    }
}
