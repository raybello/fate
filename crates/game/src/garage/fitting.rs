//! The fitting rules (FATE-98, spec 07a §9): what may go where on a vehicle.
//!
//! [`validate_fit`] is the one check. It is pure: it reads a [`Loadout`]
//! (plain data), the vehicle's base definition, the part library and
//! [`GarageRules`], and touches no world. The garage screen asks it before
//! offering a part, [`super::fit`] runs it before a swap in the world, and
//! the garage ops ([`super::roster`]) run it before an `equip`, so a client
//! that skips the screen gets the same answer. The FATE-43 `equip` reducer
//! calls the same function.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use fate_sim::vehicle::{MountDef, MountSize, PartKind, PartLibrary, VehicleClass, VehicleDef};
use serde::{Deserialize, Serialize};

use crate::items::{Inventory, ItemInstance, Rarity};

/// `data/garage.ron`, compiled in.
pub const GARAGE: (&str, &str) = (
    "data/garage.ron",
    include_str!("../../../../data/garage.ron"),
);

/// A vehicle's paint finish (FATE-98): the client mixes each material's
/// albedo `amount` of the way to `tint` and raises its roughness to at
/// least `roughness`. The loaner's scrap look.
#[derive(bevy_ecs::component::Component, Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finish {
    /// Linear RGB.
    pub tint: (f32, f32, f32),
    /// 0 keeps the material, 1 is all tint.
    pub amount: f32,
    /// Lowest roughness.
    pub roughness: f32,
}

impl Finish {
    /// `desc` with the finish applied: (rgb, roughness).
    pub fn apply(&self, rgb: [f32; 3], roughness: f32) -> ([f32; 3], f32) {
        let t = [self.tint.0, self.tint.1, self.tint.2];
        let k = self.amount;
        (
            [
                rgb[0] + (t[0] - rgb[0]) * k,
                rgb[1] + (t[1] - rgb[1]) * k,
                rgb[2] + (t[2] - rgb[2]) * k,
            ],
            roughness.max(self.roughness),
        )
    }
}

/// The loaner (owner decision, FATE-100): a scrap vehicle the player gets
/// when no garage vehicle can go (FATE-98), and after a wreck in an
/// activity (FATE-46). One definition for both.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoanerDef {
    /// `data/vehicles` id.
    pub vehicle: String,
    /// Shown name.
    pub name: String,
    /// Lower-tier parts in place of the file's: (anchor, part id).
    pub parts: Vec<(String, String)>,
    /// Every part's condition, (lowest, highest), 0 to 1.
    pub condition: (f32, f32),
    /// The scrap look.
    pub look: Finish,
}

impl LoanerDef {
    /// Part condition at `anchor`: a fixed point in [`Self::condition`]
    /// from a hash of the anchor, so every loaner is worn the same way.
    pub fn condition_at(&self, anchor: &str) -> f32 {
        // FNV-1a: stable across platforms and builds.
        let mut h: u32 = 0x811c_9dc5;
        for b in anchor.bytes() {
            h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
        let u = (h >> 8) as f32 / (1u32 << 24) as f32;
        let (lo, hi) = self.condition;
        lo + (hi - lo) * u
    }

    /// The loaner's loadout: the file's parts as Common items with the
    /// lower-tier swaps, every part at its [`Self::condition_at`], and no
    /// weapons. Item ids are 0: the loaner is never stored.
    pub fn loadout(&self, lib: &PartLibrary) -> Result<Loadout, String> {
        let base = crate::content::vehicle(&self.vehicle).map_err(|e| e.to_string())?;
        let mut l = Loadout::stock(&base, None);
        l.fitted.retain(|a, i| {
            !base.weapon_mounts.iter().any(|m| &m.anchor == a)
                && lib
                    .part(&i.archetype)
                    .is_none_or(|p| p.kind != PartKind::WeaponMount)
        });
        for (anchor, part) in &self.parts {
            let item = l
                .fitted
                .get_mut(anchor)
                .ok_or_else(|| format!("loaner: no part at {anchor}"))?;
            item.archetype.clone_from(part);
        }
        for (anchor, item) in &mut l.fitted {
            item.health = self.condition_at(anchor);
        }
        Ok(l)
    }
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
        let (lo, hi) = r.loaner.condition;
        if !(0.0..=1.0).contains(&lo) || !(lo..=1.0).contains(&hi) {
            return Err("loaner condition must be 0 <= lowest <= highest <= 1".into());
        }
        let look = r.loaner.look;
        if !(0.0..=1.0).contains(&look.amount) || !(0.0..=1.0).contains(&look.roughness) {
            return Err("loaner look amount and roughness must be in 0..=1".into());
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
/// built on and the item at each mount. Serialisable, so the solo save and
/// the FATE-43 `vehicle` and `item_instance.equipped_vehicle/slot` rows can
/// both hold it.
///
/// Every fitted part is an item, stock parts too (Common, from
/// [`Loadout::stock`]), so a breakdown returns every part with its perks. A
/// mount with no entry is empty.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Loadout {
    /// `data/vehicles` id, for example `vehicle.sedan`.
    pub vehicle: String,
    /// The item at each mount anchor.
    #[serde(default)]
    pub fitted: BTreeMap<String, ItemInstance>,
}

/// A Common, undamaged item of part `archetype`, fitted.
pub fn stock_item(archetype: &str) -> ItemInstance {
    ItemInstance {
        instance_id: 0,
        archetype: archetype.to_string(),
        rarity: Rarity::Common,
        perks: Vec::new(),
        health: 1.0,
        flags: crate::items::item_flags::EQUIPPED,
    }
}

impl Loadout {
    /// The stock vehicle of `base`: a Common item of the file's part at
    /// every mount. With `ids`, each item takes the next instance id from
    /// that inventory (it is not added to its items); without, ids are 0
    /// (the loaner, which is never stored).
    pub fn stock(base: &VehicleDef, mut ids: Option<&mut Inventory>) -> Self {
        let fitted = base
            .mounts
            .iter()
            .map(|m| {
                let mut item = stock_item(&m.part);
                if let Some(inv) = ids.as_deref_mut() {
                    inv.next_instance += 1;
                    item.instance_id = inv.next_instance;
                }
                (m.anchor.clone(), item)
            })
            .collect();
        Self {
            vehicle: base.id.clone(),
            fitted,
        }
    }

    /// The part id at `anchor`, or `None` when the mount is empty.
    pub fn part_at(&self, anchor: &str) -> Option<&str> {
        self.fitted.get(anchor).map(|i| i.archetype.as_str())
    }

    /// The definition to assemble: `base` with the fitted parts in place,
    /// empty mounts left out and the fitted weapons on their mounts.
    pub fn def(&self, base: &VehicleDef) -> VehicleDef {
        let mut def = base.clone();
        def.mounts.retain(|m| self.fitted.contains_key(&m.anchor));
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

    /// Mass the frame carries, kg: every fitted part (the frame is not one).
    pub fn carried_kg(&self, lib: &PartLibrary) -> f32 {
        self.fitted
            .values()
            .filter_map(|i| lib.part(&i.archetype))
            .map(|p| p.mass)
            .sum()
    }
}

/// Mass of the stock parts of `def`'s mounts, kg.
pub fn stock_kg(def: &VehicleDef, lib: &PartLibrary) -> f32 {
    def.mounts
        .iter()
        .filter_map(|m| lib.part(&m.part))
        .map(|p| p.mass)
        .sum()
}

/// The most the frame of `base` carries, kg: [`GarageRules::frame_rating`]
/// times the mass of the stock parts of its vehicle file.
pub fn rating_kg(rules: &GarageRules, lib: &PartLibrary, base: &VehicleDef) -> f32 {
    let file = crate::content::vehicle(&base.id).unwrap_or_else(|_| base.clone());
    rules.frame_rating * stock_kg(&file, lib)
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

/// Checks putting `item` at `anchor` on a vehicle with `loadout`, whose
/// vehicle file (or current definition) is `base` (FATE-98). In order:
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
    let kg = after.carried_kg(lib);
    // A little slack for float sums: the stock vehicle always fits.
    if kg > rating + 1e-3 {
        return Err(FitError::OverRating {
            kg,
            rating_kg: rating,
        });
    }
    Ok(())
}
