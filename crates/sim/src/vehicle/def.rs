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
