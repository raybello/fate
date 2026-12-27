//! The fitting rules (FATE-98, spec 07a §9): what may go where on a vehicle.
//!
//! [`validate_fit`] is the one check. It is pure: it reads a [`Loadout`]
//! (plain data), the vehicle's base definition, the part library and
//! [`GarageRules`], and touches no world. The garage screen asks it before
//! offering a part, [`super::fit`] runs it before a swap in the world, and
//! the garage ops ([`super::roster`]) run it before an `equip`, so a client
//! that skips the screen gets the same answer. The FATE-43 `equip` reducer
//! calls the same function.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use fate_sim::vehicle::{MountDef, MountSize, PartKind, PartLibrary, VehicleClass, VehicleDef};
use serde::{Deserialize, Serialize};

use crate::items::{ItemInstance, Rarity};

/// `data/garage.ron`, compiled in.
pub const GARAGE: (&str, &str) = (
    "data/garage.ron",
    include_str!("../../../../data/garage.ron"),
);

/// The loaner: the vehicle a player gets when no garage vehicle can go
/// (FATE-98), and after a wreck in an activity (FATE-46, FATE-100). One
/// definition for both.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoanerDef {
    /// `data/vehicles` id.
    pub vehicle: String,
    /// Shown name.
    pub name: String,
}

/// `data/garage.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GarageRules {
    /// Format version (1).
    pub version: u32,
    /// Vehicles a garage holds at settlement tier 0.
    pub capacity_base: u32,
    /// More vehicles per settlement tier.
    pub capacity_per_tier: u32,
    /// Exotic parts (not weapons) on one vehicle.
    pub max_exotic_parts: u32,
    /// Exotic weapons on one vehicle.
    pub max_exotic_weapons: u32,
    /// The frame carries at most this multiple of its stock parts' mass.
    pub frame_rating: f32,
    /// Construction machines: no weapons, whatever their file says, and
    /// never in a garage (they are possessed where they stand).
    pub construction: Vec<String>,
    /// Part kinds a vehicle cannot go without: Assemble needs every mount of
    /// these kinds filled, and they cannot be taken off (only swapped).
    pub needs: Vec<PartKind>,
    /// Longest vehicle name, characters.
    pub name_max_chars: u32,
    /// The loaner.
    pub loaner: LoanerDef,
}

impl GarageRules {
    /// Parses and validates the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported version {}", r.version));
        }
        if r.capacity_base == 0 {
            return Err("capacity_base must be at least 1".into());
        }
        if r.frame_rating.is_nan() || r.frame_rating < 1.0 {
            return Err("frame_rating must be at least 1 (the stock parts fit)".into());
        }
        if r.name_max_chars == 0 {
            return Err("name_max_chars must be at least 1".into());
        }
        if r.needs.contains(&PartKind::WeaponMount) || r.needs.contains(&PartKind::Frame) {
            return Err("needs cannot list WeaponMount or Frame".into());
        }
        Ok(r)
    }

    /// The compiled-in file.
    pub fn builtin() -> &'static Self {
        static RULES: OnceLock<GarageRules> = OnceLock::new();
        RULES.get_or_init(|| Self::parse(GARAGE.1).expect("data/garage.ron"))
    }

    /// Vehicles a garage holds at settlement tier `tier`.
    pub fn capacity(&self, tier: u8) -> u32 {
        self.capacity_base + self.capacity_per_tier * u32::from(tier)
    }

    /// Whether vehicle `id` is a construction machine.
    pub fn is_construction(&self, id: &str) -> bool {
        self.construction.iter().any(|c| c == id)
    }

    /// Whether a vehicle of `def` can be kept in a garage: drivable, not a
    /// prop or trailer, not a construction machine.
    pub fn garageable(&self, def: &VehicleDef) -> bool {
        !matches!(def.class, VehicleClass::Prop | VehicleClass::Trailer)
            && !self.is_construction(&def.id)
    }
}

/// What is on a vehicle, as plain data (FATE-98): the vehicle file it is
/// built on and what sits at each mount. Serialisable, so the solo save and
/// the FATE-43 `vehicle` and `item_instance.equipped_vehicle/slot` rows can
/// both hold it.
///
/// A mount of the file with no entry in `fitted` holds the file's stock
/// part (a Common item), unless its anchor is in `empty`. A weapon mount
/// holds what `fitted` has there, or nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Loadout {
    /// `data/vehicles` id, for example `vehicle.sedan`.
    pub vehicle: String,
    /// Items fitted from the inventory, by mount anchor.
    #[serde(default)]
    pub fitted: BTreeMap<String, ItemInstance>,
    /// Anchors of the file's mounts left with nothing on.
    #[serde(default)]
    pub empty: BTreeSet<String>,
}

impl Loadout {
    /// The stock vehicle: every mount holds the file's part.
    pub fn stock(vehicle: &str) -> Self {
        Self {
            vehicle: vehicle.to_string(),
            ..Self::default()
        }
    }

    /// The part id at `anchor`: the fitted item's, else the base's stock
    /// part, else `None` (empty, or a weapon mount with nothing on).
    pub fn part_at<'a>(&'a self, base: &'a VehicleDef, anchor: &str) -> Option<&'a str> {
        if let Some(i) = self.fitted.get(anchor) {
            return Some(&i.archetype);
        }
        if self.empty.contains(anchor) {
            return None;
        }
        base.mounts
            .iter()
            .find(|m| m.anchor == anchor)
            .map(|m| m.part.as_str())
    }

    /// The definition to assemble: `base` with the fitted parts in place,
    /// the empty mounts left out and the fitted weapons on their mounts.
    pub fn def(&self, base: &VehicleDef) -> VehicleDef {
        let mut def = base.clone();
        def.mounts.retain(|m| !self.empty.contains(&m.anchor));
        for m in &mut def.mounts {
            if let Some(i) = self.fitted.get(&m.anchor) {
                m.part.clone_from(&i.archetype);
            }
        }
        for (anchor, item) in &self.fitted {
            if !def.mounts.iter().any(|m| &m.anchor == anchor) {
                def.mounts.push(MountDef {
                    anchor: anchor.clone(),
                    part: item.archetype.clone(),
                    suffix: String::new(),
                    mirror: false,
                    node: None,
                });
            }
        }
        def
    }

    /// Mass the frame carries, kg: every part on the vehicle but the frame.
    pub fn carried_kg(&self, base: &VehicleDef, lib: &PartLibrary) -> f32 {
        anchors(base)
            .iter()
            .filter_map(|a| self.part_at(base, a))
            .filter_map(|p| lib.part(p))
            .map(|p| p.mass)
            .sum()
    }
}

/// Every anchor of `def`: its mounts, then its weapon mounts not among them.
fn anchors(def: &VehicleDef) -> Vec<String> {
    let mut v: Vec<String> = def.mounts.iter().map(|m| m.anchor.clone()).collect();
    for w in &def.weapon_mounts {
        if !v.contains(&w.anchor) {
            v.push(w.anchor.clone());
        }
    }
    v
}

/// The most the frame of `base` carries, kg: [`GarageRules::frame_rating`]
/// times the mass of the stock parts of its vehicle file.
pub fn rating_kg(rules: &GarageRules, lib: &PartLibrary, base: &VehicleDef) -> f32 {
    let file = crate::content::vehicle(&base.id).unwrap_or_else(|_| base.clone());
    rules.frame_rating * Loadout::stock(&file.id).carried_kg(&file, lib)
}

/// Why a part cannot go where it was asked to.
#[derive(Clone, Debug, PartialEq)]
pub enum FitError {
    /// The item's archetype is not a part.
    NotAPart(String),
    /// The vehicle has no mount at this anchor.
    NoMount(String),
    /// The mount takes another kind of part.
    WrongKind {
        /// Mount anchor.
        anchor: String,
        /// Kind the mount takes.
        wants: PartKind,
        /// The item's archetype.
        item: String,
        /// The item's kind.
        got: PartKind,
    },
    /// A weapon of another size.
    WrongSize {
        /// Mount label (`HOOD L`).
        label: String,
        /// Mount anchor.
        anchor: String,
        /// Size the mount takes.
        size: MountSize,
        /// The weapon's archetype.
        item: String,
    },
    /// A construction machine takes no weapons.
    NoWeapons(String),
    /// More exotic parts than [`GarageRules::max_exotic_parts`].
    ExoticParts(u32),
    /// More exotic weapons than [`GarageRules::max_exotic_weapons`].
    ExoticWeapons(u32),
    /// The frame would carry more than its rating.
    OverRating {
        /// Carried mass after the fit, kg.
        kg: f32,
        /// The frame's rating, kg.
        rating_kg: f32,
    },
}

impl std::fmt::Display for FitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAPart(a) => write!(f, "{a} is not a part"),
            Self::NoMount(a) => write!(f, "nothing at {a}"),
            Self::WrongKind {
                anchor,
                wants,
                item,
                got,
            } => write!(f, "{anchor} takes a {wants:?}, {item} is a {got:?}"),
            Self::WrongSize {
                label,
                anchor,
                size,
                item,
            } => write!(f, "{label} ({anchor}) takes a {size:?} weapon, not {item}"),
            Self::NoWeapons(v) => write!(f, "{v} is a construction machine: no weapons"),
            Self::ExoticParts(1) => write!(f, "one exotic part per vehicle"),
            Self::ExoticParts(n) => write!(f, "{n} exotic parts per vehicle"),
            Self::ExoticWeapons(1) => write!(f, "one exotic weapon per vehicle"),
            Self::ExoticWeapons(n) => write!(f, "{n} exotic weapons per vehicle"),
            Self::OverRating { kg, rating_kg } => write!(
                f,
                "too heavy for the frame: {kg:.0} kg of a {rating_kg:.0} kg rating"
            ),
        }
    }
}

impl std::error::Error for FitError {}

/// Checks putting `item` at `anchor` on a vehicle with `loadout` built on
/// `base` (FATE-98). In order:
///
/// 1. the item is a part, and `anchor` is a mount or weapon mount of `base`;
/// 2. on a weapon mount: a weapon of the mount's size, and the vehicle not a
///    construction machine; elsewhere: the kind of the stock part there;
/// 3. at most [`GarageRules::max_exotic_parts`] exotic parts and
///    [`GarageRules::max_exotic_weapons`] exotic weapons after the fit;
/// 4. the carried mass after the fit within [`rating_kg`].
///
/// Pure: the same inputs give the same answer on the client and the server.
pub fn validate_fit(
    rules: &GarageRules,
    lib: &PartLibrary,
    base: &VehicleDef,
    loadout: &Loadout,
    anchor: &str,
    item: &ItemInstance,
) -> Result<(), FitError> {
    let new = lib
        .part(&item.archetype)
        .ok_or_else(|| FitError::NotAPart(item.archetype.clone()))?;
    let weapon_mount = base.weapon_mounts.iter().find(|m| m.anchor == anchor);
    if let Some(m) = weapon_mount {
        if rules.is_construction(&base.id) {
            return Err(FitError::NoWeapons(base.id.clone()));
        }
        if new.kind != PartKind::WeaponMount {
            return Err(FitError::WrongKind {
                anchor: anchor.to_string(),
                wants: PartKind::WeaponMount,
                item: item.archetype.clone(),
                got: new.kind,
            });
        }
        if !m.size.fits(&item.archetype) {
            return Err(FitError::WrongSize {
                label: m.label.clone(),
                anchor: anchor.to_string(),
                size: m.size,
                item: item.archetype.clone(),
            });
        }
    } else {
        let stock = base
            .mounts
            .iter()
            .find(|m| m.anchor == anchor)
            .ok_or_else(|| FitError::NoMount(anchor.to_string()))?;
        let wants = lib.part(&stock.part).map_or(new.kind, |p| p.kind);
        if new.kind == PartKind::WeaponMount && rules.is_construction(&base.id) {
            return Err(FitError::NoWeapons(base.id.clone()));
        }
        if new.kind != wants {
            return Err(FitError::WrongKind {
                anchor: anchor.to_string(),
                wants,
                item: item.archetype.clone(),
                got: new.kind,
            });
        }
    }

    let mut after = loadout.clone();
    after.fitted.insert(anchor.to_string(), item.clone());
    after.empty.remove(anchor);
    let is_weapon = |i: &ItemInstance| {
        lib.part(&i.archetype)
            .is_some_and(|p| p.kind == PartKind::WeaponMount)
    };
    let (weapons, parts): (Vec<&ItemInstance>, Vec<&ItemInstance>) = after
        .fitted
        .values()
        .filter(|i| i.rarity == Rarity::Exotic)
        .partition(|i| is_weapon(i));
    if parts.len() as u32 > rules.max_exotic_parts {
        return Err(FitError::ExoticParts(rules.max_exotic_parts));
    }
    if weapons.len() as u32 > rules.max_exotic_weapons {
        return Err(FitError::ExoticWeapons(rules.max_exotic_weapons));
    }

    let rating = rating_kg(rules, lib, base);
    let kg = after.carried_kg(base, lib);
    // A little slack for float sums: the stock vehicle always fits.
    if kg > rating + 1e-3 {
        return Err(FitError::OverRating {
            kg,
            rating_kg: rating,
        });
    }
    Ok(())
}
