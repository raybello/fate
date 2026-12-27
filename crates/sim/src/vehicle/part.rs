//! Part definitions: `data/parts/*.ron` (spec 06b §1).

use std::collections::BTreeMap;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use super::VehicleError;

/// What a part is. Drives its default collision policy (see [`PartKind::collides_attached`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub enum PartKind {
    /// The root body; everything mounts on it.
    Frame,
    /// Body panels and armour.
    Panel,
    /// Engine.
    Engine,
    /// Gearbox.
    Transmission,
    /// Differential.
    Differential,
    /// Control arms and hubs (knuckles).
    Suspension,
    /// A tyre on its rim: the wheel body.
    Tire,
    /// A bare wheel (rim only).
    Wheel,
    /// Brakes.
    Brake,
    /// Battery.
    Battery,
    /// The alien core chip.
    CoreChip,
    /// Radiators and heat sinks.
    Cooling,
    /// Tools (winch, crane).
    Utility,
    /// Weapon mount.
    WeaponMount,
    /// Cargo bed.
    Bed,
}

impl PartKind {
    /// Whether the part has colliders while attached. Parts hidden inside the
    /// frame (engine, gearbox, arms, hubs, ...) carry only mass and inertia
    /// until they break off (FATE-101: hidden colliders cost broad-phase
    /// entries and give sliver inertia).
    pub fn collides_attached(self) -> bool {
        matches!(
            self,
            Self::Frame
                | Self::Panel
                | Self::Tire
                | Self::Wheel
                | Self::Utility
                | Self::WeaponMount
                | Self::Bed
        )
    }

    /// Whether the part is a wheel body (spins on its hub).
    pub fn is_wheel(self) -> bool {
        matches!(self, Self::Tire | Self::Wheel)
    }
}

/// A primitive collision shape in part-local space. Cylinders spin about
/// local X (the wheel convention), unlike the Y-aligned [`crate::Shape::Cylinder`].
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub enum PrimShape {
    /// Box with these half-extents, m.
    Box(f32, f32, f32),
    /// Cylinder along local X: radius and half width, m.
    Cylinder(f32, f32),
    /// Sphere with this radius, m.
    Ball(f32),
}

/// One primitive with its offset from the part origin.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prim {
    /// The shape.
    pub shape: PrimShape,
    /// Offset from the part origin, m.
    #[serde(default)]
    pub at: (f32, f32, f32),
}

/// Where a part's geometry comes from, parsed from [`PartDef::mesh`].
#[derive(Clone, Debug, PartialEq)]
pub enum MeshRef {
    /// A node in a glb: `assets/vehicles/pickup/pickup.glb#frame`.
    Node {
        /// Repo-relative path of the glb.
        path: String,
        /// Node name.
        node: String,
    },
    /// One primitive: `prim:box(0.9,0.25,2.6)`, `prim:cylinder(r,hw)`, `prim:ball(r)`.
    Prim(PrimShape),
    /// The `prims` list: `prim:compound`.
    Compound,
    /// A cylinder sized from the part's tyre stats: `prim:wheel`.
    Wheel,
    /// No geometry: a mass-only body (`prim:none`).
    None,
}

fn parse_args(s: &str, name: &str, n: usize) -> Option<Vec<f32>> {
    let inner = s.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')')?;
    let v: Option<Vec<f32>> = inner.split(',').map(|a| a.trim().parse().ok()).collect();
    v.filter(|v| v.len() == n && v.iter().all(|x| x.is_finite() && *x > 0.0))
}

impl MeshRef {
    /// Parses the `mesh` string of a part.
    pub fn parse(s: &str) -> Option<Self> {
        if let Some(p) = s.strip_prefix("prim:") {
            return match p {
                "none" => Some(Self::None),
                "compound" => Some(Self::Compound),
                "wheel" => Some(Self::Wheel),
                _ => {
                    if let Some(a) = parse_args(p, "box", 3) {
                        Some(Self::Prim(PrimShape::Box(a[0], a[1], a[2])))
                    } else if let Some(a) = parse_args(p, "cylinder", 2) {
                        Some(Self::Prim(PrimShape::Cylinder(a[0], a[1])))
                    } else {
                        parse_args(p, "ball", 1).map(|a| Self::Prim(PrimShape::Ball(a[0])))
                    }
                }
            };
        }
        let (path, node) = s.split_once('#')?;
        (path.ends_with(".glb") && !node.is_empty()).then(|| Self::Node {
            path: path.into(),
            node: node.into(),
        })
    }
}

/// The joint a child part gets when it mounts at an anchor.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
pub enum JointKindDef {
    /// Locks all six degrees of freedom.
    Fixed,
    /// Hinge about the anchor's local X, with optional limits in radians.
    Revolute(Option<(f32, f32)>),
    /// Slider along the anchor's local X, with optional limits in metres.
    Prismatic(Option<(f32, f32)>),
    /// Damped spring on the anchor distance.
    Spring {
        /// Rest length, m.
        rest: f32,
        /// Stiffness, N/m.
        stiffness: f32,
        /// Damping, N·s/m.
        damping: f32,
    },
    /// Ball and socket.
    Spherical,
    /// Distance kept within (min, max), m.
    Distance(f32, f32),
}

/// A joint template (spec 06b §1: kind, limits, break impulse, spring).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JointTemplate {
    /// Joint type. Axes are always the anchor's local X.
    pub kind: JointKindDef,
    /// Break when the solver impulse in one substep exceeds this, N·s.
    #[serde(default)]
    pub break_impulse: Option<f32>,
    /// Add a velocity motor (wheel spin); it starts at zero torque.
    #[serde(default)]
    pub motor: bool,
    /// Ask for a reduced-coordinate joint (FATE-23 suspension chains).
    #[serde(default)]
    pub multibody: bool,
}

/// A named anchor on a part, where a child part mounts.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnchorDef {
    /// The `ANCHOR_*` name. `{s}` is replaced by the mount's suffix, so one
    /// arm definition serves all four corners (`ANCHOR_steer_{s}`).
    pub name: String,
    /// The joint for a part mounted here. `None` marks an anchor used only by
    /// a vehicle's `links` (a spring's end).
    #[serde(default)]
    pub joint: Option<JointTemplate>,
    /// Part-local position, m. Used when the vehicle model has no node with
    /// this name (primitive vehicles).
    #[serde(default)]
    pub pos: (f32, f32, f32),
    /// Part-local direction of the anchor's local X (the hinge axis).
    #[serde(default = "default_axis")]
    pub axis: (f32, f32, f32),
}

fn default_axis() -> (f32, f32, f32) {
    (1.0, 0.0, 0.0)
}

/// Road surfaces with their own grip numbers.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub enum Surface {
    /// Asphalt and concrete.
    Asphalt,
    /// Dirt and grass.
    Dirt,
    /// Sand.
    Sand,
    /// Wet dirt.
    Mud,
    /// Rock.
    Rock,
}

/// Brush-model grip on one surface (spec 06b §4).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceGrip {
    /// Peak friction coefficient.
    pub mu_peak: f32,
    /// Sliding friction coefficient.
    pub mu_slide: f32,
    /// Longitudinal stiffness, N per unit slip.
    pub cs: f32,
    /// Cornering stiffness, N per radian.
    pub ca: f32,
}

/// Tyre stats (spec 06b §1). The tyre model is FATE-25; FATE-22 uses the size.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TireStats {
    /// Asphalt grip, 0–100.
    pub asphalt_grip: u8,
    /// Off-road traction, 0–100.
    pub offroad_traction: u8,
    /// Durability, 0–100.
    pub durability: u8,
    /// Outer radius, m.
    pub radius_m: f32,
    /// Tread width, m.
    pub width_m: f32,
    /// Grip per surface.
    pub surfaces: BTreeMap<Surface, SurfaceGrip>,
    /// The load the grip figures are for, N (FATE-109): load sensitivity
    /// counts from here. `None` uses the tyre model's `nominal_load_n`, so a
    /// truck tyre is not judged against a car's load.
    #[serde(default)]
    pub nominal_load_n: Option<f32>,
    /// Vertical compliance (FATE-113): a spring along the ground ray, with the
    /// sphere collider shrunk by `travel_m` as a backstop. `None` keeps the
    /// rigid sphere of the tyre's radius.
    #[serde(default)]
    pub vertical: Option<TireVertical>,
}

/// A tyre's vertical spring (FATE-113).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TireVertical {
    /// Stiffness, N/m.
    pub stiffness_n_m: f32,
    /// Damping, N·s/m.
    pub damping_ns_m: f32,
    /// How far the tyre deflects before the rim's sphere backstop meets the
    /// ground, m.
    pub travel_m: f32,
}

/// Kind-specific stats. Parts without stats omit the field.
#[derive(Clone, Debug, PartialEq, Default, Deserialize)]
pub enum PartStats {
    /// No kind-specific stats.
    #[default]
    Plain,
    /// Tyre stats.
    Tire(TireStats),
    /// Engine stats (FATE-24).
    Engine(crate::drivetrain::EngineDef),
    /// Gearbox stats (FATE-24).
    Gearbox(crate::drivetrain::GearboxDef),
    /// Differential stats (FATE-24).
    Diff(crate::drivetrain::DiffDef),
    /// Power-cell stats (FATE-24).
    Battery(crate::drivetrain::BatteryDef),
    /// A mounted weapon (FATE-49): which archetype it is and its rolled
    /// perks. The archetype's numbers live in `data/weapons/*.ron`.
    Weapon(WeaponStats),
}

/// A weapon part's stats (FATE-49).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponStats {
    /// Archetype id in `data/weapons/*.ron`, for example `mg.heavy`.
    pub archetype: String,
    /// Rolled perk ids from `data/perks/weapons.ron`, one per column at most.
    #[serde(default)]
    pub perks: Vec<String>,
    /// Where the barrel pitches, mount-local (the turret's `ANCHOR_pitch`),
    /// m.
    #[serde(default = "pitch_pivot")]
    pub pitch_pivot_m: (f32, f32, f32),
    /// The muzzle, barrel-local from the pivot (its `ANCHOR_muzzle`), m.
    #[serde(default = "muzzle")]
    pub muzzle_m: (f32, f32, f32),
}

fn pitch_pivot() -> (f32, f32, f32) {
    (0.0, 0.3, 0.0)
}

fn muzzle() -> (f32, f32, f32) {
    (0.0, 0.0, -0.6)
}

/// Armour a part is made of (FATE-49): a hit on it takes `1 − mitigation`
/// of the damage, with the mitigation from `data/weapons/mg.ron`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
pub enum ArmourKind {
    /// Pressed sheet steel (stock panels).
    SheetSteel,
    /// Composite armour plate.
    Composite,
}

/// A part's hit box (FATE-49): an oriented box in part-local space.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Obb {
    /// Centre, part-local, m.
    pub centre: (f32, f32, f32),
    /// Half extents along the part's axes, m.
    pub half: (f32, f32, f32),
}

/// One part: a rigid body with geometry, mass, health and anchors.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartDef {
    /// Format version; must be 1.
    pub version: u32,
    /// Unique id, for example `tire.all_terrain`.
    pub id: String,
    /// What the part is.
    pub kind: PartKind,
    /// Geometry: `path.glb#node` or `prim:...` (see [`MeshRef`]). `{s}` in the
    /// node name is replaced by the mount suffix.
    pub mesh: String,
    /// Primitives for `mesh: "prim:compound"`.
    #[serde(default)]
    pub prims: Vec<Prim>,
    /// `COL_*` hull nodes in the glb. `{s}` is replaced by the mount suffix.
    #[serde(default)]
    pub hulls: Vec<String>,
    /// Part-local height below which the hulls' points are raised to it, m:
    /// for flexible bits of the art (mud flaps) that must not carry the part
    /// on the ground. `None` keeps the hulls as modelled.
    #[serde(default)]
    pub hull_floor_m: Option<f32>,
    /// Mass, kg. Overrides collider density.
    pub mass: f32,
    /// Multiplier on the angular inertia.
    pub inertia_scale: f32,
    /// Hit points.
    pub health: f32,
    /// Anchors on this part where children mount.
    pub anchors: Vec<AnchorDef>,
    /// Part-local point that sits on the parent's anchor when the part is
    /// placed from the anchor (primitive parts), m.
    #[serde(default)]
    pub attach: (f32, f32, f32),
    /// Kind-specific stats.
    #[serde(default)]
    pub stats: PartStats,
    /// Perk slots.
    pub perk_slots: u8,
    /// Continuous collision detection on this body (wheels, FATE-23).
    #[serde(default)]
    pub ccd: bool,
    /// Hit box for projectiles (FATE-49). `None` boxes the part's shapes.
    #[serde(default)]
    pub hitbox: Option<Obb>,
    /// What the part is armoured with (FATE-49). `None`: panels are sheet
    /// steel, every other part has no armour.
    #[serde(default)]
    pub armour: Option<ArmourKind>,
}

impl PartDef {
    /// Parses and validates one part file.
    pub fn parse(text: &str, path: &str) -> Result<Self, VehicleError> {
        let p: Self = ron::from_str(text).map_err(|e| VehicleError::Parse {
            path: path.into(),
            message: e.to_string(),
        })?;
        p.validate(path)?;
        Ok(p)
    }

    /// Checks the numbers and the mesh string.
    pub fn validate(&self, path: &str) -> Result<(), VehicleError> {
        let bad = |message: String| {
            Err(VehicleError::Invalid {
                path: path.into(),
                message,
            })
        };
        if self.version != 1 {
            return bad(format!("unsupported version {}", self.version));
        }
        let Some(mesh) = MeshRef::parse(&self.mesh) else {
            return bad(format!("bad mesh {:?}", self.mesh));
        };
        if !(self.mass > 0.0 && self.mass.is_finite()) {
            return bad(format!("mass must be positive, got {}", self.mass));
        }
        if self.inertia_scale.is_nan() || self.inertia_scale <= 0.0 {
            return bad("inertia_scale must be positive".into());
        }
        if self.health.is_nan() || self.health <= 0.0 {
            return bad("health must be positive".into());
        }
        if mesh == MeshRef::Compound && self.prims.is_empty() {
            return bad("prim:compound needs a prims list".into());
        }
        if mesh == MeshRef::Wheel && self.tire().is_none() {
            return bad("prim:wheel needs Tire stats".into());
        }
        for a in &self.anchors {
            if !a.name.starts_with("ANCHOR_") {
                return bad(format!("anchor {:?} must start with ANCHOR_", a.name));
            }
            if Vec3::from(a.axis).length_squared() < 1.0e-6 {
                return bad(format!("anchor {} has a zero axis", a.name));
            }
        }
        for h in &self.hulls {
            if !h.starts_with("COL_") {
                return bad(format!("hull {h:?} must start with COL_"));
            }
        }
        Ok(())
    }

    /// The parsed mesh reference (validated at load). A `{s}` in a node name
    /// is left as is; see [`mesh_ref_for`](Self::mesh_ref_for).
    pub fn mesh_ref(&self) -> MeshRef {
        MeshRef::parse(&self.mesh).unwrap_or(MeshRef::None)
    }

    /// The mesh reference with `{s}` replaced by a mount suffix, so one door
    /// definition can name `panel_door_l` and `panel_door_r`.
    pub fn mesh_ref_for(&self, suffix: &str) -> MeshRef {
        MeshRef::parse(&self.mesh.replace("{s}", suffix)).unwrap_or(MeshRef::None)
    }

    /// Tyre stats, if this is a tyre.
    pub fn tire(&self) -> Option<&TireStats> {
        match &self.stats {
            PartStats::Tire(t) => Some(t),
            _ => None,
        }
    }

    /// The weapon stats of a weapon part (FATE-49).
    pub fn weapon(&self) -> Option<&WeaponStats> {
        match &self.stats {
            PartStats::Weapon(w) => Some(w),
            _ => None,
        }
    }

    /// The armour a hit on this part meets (FATE-49): its own, or sheet
    /// steel for a panel.
    pub fn armour_kind(&self) -> Option<ArmourKind> {
        self.armour
            .or((self.kind == PartKind::Panel).then_some(ArmourKind::SheetSteel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_strings_parse() {
        assert_eq!(
            MeshRef::parse("prim:box(0.9,0.25,2.6)"),
            Some(MeshRef::Prim(PrimShape::Box(0.9, 0.25, 2.6)))
        );
        assert_eq!(
            MeshRef::parse("prim:cylinder(0.4, 0.14)"),
            Some(MeshRef::Prim(PrimShape::Cylinder(0.4, 0.14)))
        );
        assert_eq!(MeshRef::parse("prim:none"), Some(MeshRef::None));
        assert_eq!(
            MeshRef::parse("assets/vehicles/pickup/pickup.glb#frame"),
            Some(MeshRef::Node {
                path: "assets/vehicles/pickup/pickup.glb".into(),
                node: "frame".into()
            })
        );
        assert_eq!(MeshRef::parse("prim:box(1,2)"), None);
        assert_eq!(MeshRef::parse("prim:box(1,-2,3)"), None);
        assert_eq!(MeshRef::parse("frame.glb"), None);
    }

    #[test]
    fn the_spec_tire_example_parses() {
        let text = r#"(version: 1, id: "tire.all_terrain", kind: Tire, mesh: "prim:wheel", hulls: [],
 mass: 22.0, inertia_scale: 1.0, health: 600.0, anchors: [], perk_slots: 0,
 stats: Tire(( asphalt_grip: 65, offroad_traction: 65, durability: 60, radius_m: 0.40, width_m: 0.28,
   surfaces: { Asphalt: (mu_peak: 1.00, mu_slide: 0.85, cs: 90000.0, ca: 80000.0),
               Dirt: (mu_peak: 0.80, mu_slide: 0.70, cs: 60000.0, ca: 55000.0) } )))"#;
        let p = PartDef::parse(text, "t.ron").expect("parse");
        assert_eq!(p.tire().expect("tire").radius_m, 0.40);
    }

    #[test]
    fn unknown_fields_and_bad_numbers_fail() {
        let ok = r#"(version: 1, id: "x", kind: Panel, mesh: "prim:box(1,1,1)", mass: 1.0,
            inertia_scale: 1.0, health: 1.0, anchors: [], perk_slots: 0)"#;
        assert!(PartDef::parse(ok, "x").is_ok());
        let unknown = ok.replace("perk_slots: 0", "perk_slots: 0, colour: 3");
        assert!(PartDef::parse(&unknown, "x").is_err());
        let massless = ok.replace("mass: 1.0", "mass: 0.0");
        assert!(PartDef::parse(&massless, "x").is_err());
        let wheel_without_stats = ok.replace("prim:box(1,1,1)", "prim:wheel");
        assert!(PartDef::parse(&wheel_without_stats, "x").is_err());
    }
}
