//! Cargo in a vehicle's bed (FATE-32, spec 06b §11): item prefabs from
//! `data/cargo/*.ron`, the tuning in `data/cargo/rules.ron`, the manifest and
//! the settle-weld release rule. The ECS side is `fate_game::cargo`.

use std::collections::BTreeMap;

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::types::Shape;
use crate::vehicle::VehicleError;

/// An item's collision shape.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CargoShape {
    /// A box with these half-extents, m (x right, y up, z forward).
    Box((f32, f32, f32)),
    /// A cylinder of radius `r` and half-length `half_h`, m. Upright unless
    /// `lying`, when its axis runs along the bed (Z).
    Cylinder {
        /// Half the length, m.
        half_h: f32,
        /// Radius, m.
        r: f32,
        /// Lying along the bed rather than standing.
        lying: bool,
    },
}

impl CargoShape {
    /// The physics shape and its rotation in the item's frame.
    pub fn physics(&self) -> (Shape, Quat) {
        match *self {
            CargoShape::Box((x, y, z)) => (Shape::Cuboid(Vec3::new(x, y, z)), Quat::IDENTITY),
            CargoShape::Cylinder { half_h, r, lying } => (
                Shape::Cylinder { half_h, r },
                if lying {
                    Quat::from_rotation_x(core::f32::consts::FRAC_PI_2)
                } else {
                    Quat::IDENTITY
                },
            ),
        }
    }

    /// Half-extents of the item's box in its frame, m.
    pub fn half_extents(&self) -> Vec3 {
        match *self {
            CargoShape::Box((x, y, z)) => Vec3::new(x, y, z),
            CargoShape::Cylinder { half_h, r, lying } => {
                if lying {
                    Vec3::new(r, r, half_h)
                } else {
                    Vec3::new(r, half_h, r)
                }
            }
        }
    }
}

/// A cargo item prefab (`data/cargo/<id>.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoDef {
    /// Format version; must be 1.
    pub version: u32,
    /// Unique id, for example `cargo.crate_small`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Collision shape.
    pub shape: CargoShape,
    /// Mass, kg.
    pub mass_kg: f32,
    /// Friction coefficient μ against the bed; the item slides once the bed
    /// tilts past `atan(μ)`.
    pub friction: f32,
    /// Restitution (bounce), 0 to 1.
    pub restitution: f32,
    /// The model the client draws for it: (glb, node), centred on the
    /// item's origin (FATE-52). Without one, its shape is drawn.
    #[serde(default)]
    pub model: Option<(String, String)>,
    /// A contact impulse on it above this breaks it, N·s, and so does
    /// falling out of the bed (FATE-52: the Mission 2 pipe sections).
    /// Without one, it never breaks, and a fallen item becomes a pickup.
    #[serde(default)]
    pub break_impulse_ns: Option<f32>,
}

/// Cargo tuning (`data/cargo/rules.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoRules {
    /// Format version; must be 1.
    pub version: u32,
    /// Weld once the item moves slower than this relative to the bed, m/s.
    pub weld_lin_mps: f32,
    /// ... and turns slower than this relative to the bed, rad/s.
    pub weld_ang_rad_s: f32,
    /// ... for this long, s.
    pub weld_settle_s: f32,
    /// A contact impulse on the item or the bed above this releases the weld, N·s.
    pub release_impulse_ns: f32,
    /// The weld also releases when the bed's apparent gravity presses the item
    /// into the floor with less than this fraction of g (over a bump).
    pub release_min_normal_g: f32,
    /// Time constant of the low-pass filter on the bed's acceleration, s.
    pub accel_filter_s: f32,
    /// A vehicle velocity change in one tick above this releases every weld, m/s.
    pub release_delta_v_mps: f32,
    /// Strap slack beyond the length when strapped, m.
    pub strap_slack_m: f32,
    /// A strap breaks above this impulse in one substep, N·s.
    pub strap_break_impulse_ns: f32,
    /// Stow the cargo into the manifest once the vehicle has been parked this long, s.
    pub stow_parked_s: f32,
    /// ... or is this far from the focus, m.
    pub stow_far_m: f32,
    /// The vehicle counts as parked below this speed, m/s.
    pub parked_mps: f32,
    /// An item this far outside the cargo area has fallen out, m.
    pub fall_out_margin_m: f32,
}

impl CargoRules {
    /// Parses and checks the rules file.
    pub fn parse(text: &str, path: &str) -> Result<Self, VehicleError> {
        let r: Self = ron::from_str(text).map_err(|e| VehicleError::Parse {
            path: path.into(),
            message: e.to_string(),
        })?;
        if r.version != 1 {
            return Err(VehicleError::Invalid {
                path: path.into(),
                message: format!("unsupported version {}", r.version),
            });
        }
        Ok(r)
    }
}

/// Every cargo prefab by id.
#[derive(Clone, Debug, Default)]
pub struct CargoLibrary {
    /// Prefabs by id.
    pub items: BTreeMap<String, CargoDef>,
}

impl CargoLibrary {
    /// Parses and adds prefab files `(path, text)`.
    pub fn add<'a>(
        &mut self,
        files: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<(), VehicleError> {
        for (path, text) in files {
            let d: CargoDef = ron::from_str(text).map_err(|e| VehicleError::Parse {
                path: path.into(),
                message: e.to_string(),
            })?;
            let bad = |m: String| VehicleError::Invalid {
                path: path.into(),
                message: m,
            };
            if d.version != 1 {
                return Err(bad(format!("unsupported version {}", d.version)));
            }
            if d.mass_kg <= 0.0 || d.friction < 0.0 {
                return Err(bad("mass must be positive and friction non-negative".into()));
            }
            if self.items.insert(d.id.clone(), d).is_some() {
                return Err(bad("duplicate cargo id".into()));
            }
        }
        Ok(())
    }

    /// A prefab by id.
    pub fn get(&self, id: &str) -> Option<&CargoDef> {
        self.items.get(id)
    }
}

/// One item a vehicle carries, relative to its cargo part (the bed).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CargoEntry {
    /// Prefab id.
    pub item_id: String,
    /// Position in the bed body's frame, m.
    pub local_pos: Vec3,
    /// Rotation in the bed body's frame.
    pub local_rot: Quat,
    /// Held by straps.
    pub strapped: bool,
}

/// What a vehicle carries (spec 06b §11). Always current while the items
/// are bodies; the only record while they are stowed. Phase 3 syncs it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// The items, in load order.
    pub entries: Vec<CargoEntry>,
}

/// Whether a welded item must let go because the bed's apparent gravity no
/// longer holds it, from the bed's acceleration `accel` (world, m/s²), its
/// floor normal `up` and the item's friction μ.
///
/// The apparent gravity is `g_a = g − a`. Split into a part along the floor
/// normal, `n = −g_a · up`, and a part along the floor, `t`, friction holds
/// the item while `t ≤ μ n`, so the weld releases when `t > μ n` (the static
/// tilt rule `θ > atan μ` when the bed is still) or when `n` falls below
/// `min_normal_g` of g (the bed drops away over a bump).
pub fn apparent_gravity_releases(accel: Vec3, up: Vec3, friction: f32, min_normal_g: f32) -> bool {
    let g = Vec3::new(0.0, -9.81, 0.0);
    let ga = g - accel;
    let n = -ga.dot(up);
    let t = (ga + up * n).length();
    n < min_normal_g * 9.81 || t > friction * n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilt_rule_matches_the_friction_angle() {
        let mu = 0.6_f32;
        let limit = libm::atanf(mu).to_degrees();
        assert!((limit - 30.96).abs() < 0.01);
        for (deg, releases) in [(29.0_f32, false), (30.5, false), (31.5, true), (35.0, true)] {
            let r = deg.to_radians();
            let up = Vec3::new(0.0, libm::cosf(r), libm::sinf(r));
            assert_eq!(
                apparent_gravity_releases(Vec3::ZERO, up, mu, 0.5),
                releases,
                "{deg}°"
            );
        }
    }

    #[test]
    fn braking_and_bumps_release() {
        // Level bed braking at 0.5 g holds a μ 0.6 item; 0.7 g does not.
        let up = Vec3::Y;
        assert!(!apparent_gravity_releases(
            Vec3::new(0.0, 0.0, 4.9),
            up,
            0.6,
            0.5
        ));
        assert!(apparent_gravity_releases(
            Vec3::new(0.0, 0.0, 6.9),
            up,
            0.6,
            0.5
        ));
        // Dropping away at 0.6 g leaves 0.4 g of normal load.
        assert!(apparent_gravity_releases(
            Vec3::new(0.0, -5.9, 0.0),
            up,
            0.6,
            0.5
        ));
    }
}
