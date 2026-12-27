//! The settlement camp (FATE-52, spec 07a §13): the player's home at the
//! world generator's settlement site.
//!
//! - The camp's layout is data (`data/settlements/camp.ron`): slots for the
//!   workbench, the garage pad (FATE-98), a grid point (FATE-97), the
//!   crystal seed and the smelter, as offsets from the settlement anchor.
//! - A [`SettlementRecord`] in the save holds the camp's utilities. Water
//!   (Mission 2) unlocks the smelter and Uncommon crafting.
//! - The solo map is the player's world ([`fate_world::persist::WorldKind::PlayerWorld`]),
//!   so the camp's ground keeps its edits (FATE-47); the camp is a record
//!   inside it, not a world of its own. `WorldKind::Settlement` is for
//!   hosted settlements later.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::craft::{Recipe, Station};
use crate::items::Rarity;

/// `data/settlements/camp.ron`, compiled in.
pub const CAMP: (&str, &str) = (
    "data/settlements/camp.ron",
    include_str!("../../../data/settlements/camp.ron"),
);

/// A utility a settlement can have: fate-meta's, so the record's bits are
/// the same as the account view's (`AccountView::utilities`).
pub use fate_meta::Utility;

/// What a slot holds.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum SlotKind {
    /// The workbench (Common crafting).
    Workbench,
    /// The garage pad (FATE-98).
    GaragePad,
    /// A grid point (FATE-97).
    GridPoint,
    /// The crystal seed.
    CrystalSeed,
    /// The smelter.
    Smelter,
}

/// One place on the camp.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    /// Id, unique in the camp.
    pub id: String,
    /// What it holds.
    pub kind: SlotKind,
    /// Offset from the settlement anchor, m: (east, along the road).
    pub offset: (f32, f32),
    /// Utilities it needs before it appears.
    pub needs: Vec<Utility>,
}

/// What a utility unlocks.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum Unlock {
    /// A crafting station.
    Station(Station),
    /// Crafting at this rarity and below.
    Rarity(Rarity),
}

/// A utility and its unlocks.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UtilityDef {
    /// The utility.
    pub utility: Utility,
    /// What it unlocks.
    pub unlocks: Vec<Unlock>,
}

/// A settlement's layout (`data/settlements/*.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementDef {
    /// Format version (1).
    pub version: u32,
    /// Id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Its places.
    pub slots: Vec<Slot>,
    /// Its utilities.
    pub utilities: Vec<UtilityDef>,
}

impl SettlementDef {
    /// Parses and validates a settlement file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let d: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if d.version != 1 {
            return Err(format!("unsupported version {}", d.version));
        }
        let mut ids = BTreeSet::new();
        for s in &d.slots {
            if !ids.insert(s.id.as_str()) {
                return Err(format!("slot {} appears twice", s.id));
            }
        }
        Ok(d)
    }

    /// The camp (`data/settlements/camp.ron`).
    pub fn camp() -> &'static Self {
        static D: OnceLock<SettlementDef> = OnceLock::new();
        D.get_or_init(|| Self::parse(CAMP.1).expect("data/settlements/camp.ron"))
    }

    /// The slot with id `id`.
    pub fn slot(&self, id: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.id == id)
    }

    /// The slots a settlement with `record`'s utilities shows.
    pub fn present<'a>(&'a self, record: &'a SettlementRecord) -> impl Iterator<Item = &'a Slot> {
        self.slots
            .iter()
            .filter(move |s| s.needs.iter().all(|u| record.has(*u)))
    }

    /// The stations and the top rarity `record`'s settlement can craft at:
    /// the workbench and Common always, plus what its utilities unlock.
    pub fn crafting(&self, record: &SettlementRecord) -> CraftAccess {
        let mut access = CraftAccess {
            stations: BTreeSet::from([Station::Workbench]),
            max_rarity: Rarity::Common,
        };
        for u in self.utilities.iter().filter(|u| record.has(u.utility)) {
            for unlock in &u.unlocks {
                match unlock {
                    Unlock::Station(s) => {
                        access.stations.insert(*s);
                    }
                    Unlock::Rarity(r) => access.max_rarity = access.max_rarity.max(*r),
                }
            }
        }
        access
    }
}

/// What a settlement lets the player craft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CraftAccess {
    /// Stations it has.
    pub stations: BTreeSet<Station>,
    /// The top rarity it can make.
    pub max_rarity: Rarity,
}

/// Why a recipe cannot be made at the settlement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CraftGate {
    /// The settlement has no such station yet.
    NoStation(Station),
    /// The settlement cannot make this rarity yet.
    Rarity(Rarity),
}

impl std::fmt::Display for CraftGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CraftGate::NoStation(s) => write!(f, "the camp has no {s:?} yet"),
            CraftGate::Rarity(r) => write!(f, "the camp cannot make {r:?} parts yet"),
        }
    }
}

impl CraftAccess {
    /// Whether `recipe` can be made here.
    pub fn allows(&self, recipe: &Recipe) -> Result<(), CraftGate> {
        if !self.stations.contains(&recipe.station) {
            return Err(CraftGate::NoStation(recipe.station));
        }
        if recipe.rarity > self.max_rarity {
            return Err(CraftGate::Rarity(recipe.rarity));
        }
        Ok(())
    }
}

/// Every settlement's record, by settlement id (the save's
/// `settlements`).
#[derive(bevy_ecs::prelude::Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct Settlements(pub std::collections::BTreeMap<String, SettlementRecord>);

impl Settlements {
    /// The camp's record (empty until something is granted).
    pub fn camp(&self) -> SettlementRecord {
        self.0
            .get(&SettlementDef::camp().id)
            .cloned()
            .unwrap_or_default()
    }

    /// Gives the camp utility `u`.
    pub fn grant_camp(&mut self, u: Utility) {
        self.0
            .entry(SettlementDef::camp().id.clone())
            .or_default()
            .grant(u);
    }
}

/// A settlement's state in the save.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettlementRecord {
    /// Utility bits ([`Utility::bit`]).
    pub utilities: u32,
}

impl SettlementRecord {
    /// Whether it has `u`.
    pub fn has(&self, u: Utility) -> bool {
        self.utilities & u.bit() != 0
    }

    /// Gives it `u`.
    pub fn grant(&mut self, u: Utility) {
        self.utilities |= u.bit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipe(station: Station, rarity: Rarity) -> Recipe {
        Recipe {
            version: 1,
            id: "recipe.test".into(),
            output: "test".into(),
            count: 1,
            rarity,
            station,
            inputs: Vec::new(),
            time_s: 1.0,
            requires_pattern: false,
        }
    }

    #[test]
    fn the_camp_file_parses_and_has_its_slots() {
        let camp = SettlementDef::camp();
        for id in ["workbench", "garage_pad", "grid_point", "seed", "smelter"] {
            assert!(camp.slot(id).is_some(), "{id}");
        }
    }

    #[test]
    fn water_unlocks_the_smelter_and_uncommon_crafting() {
        let camp = SettlementDef::camp();
        let mut rec = SettlementRecord::default();
        let dry = camp.crafting(&rec);
        assert!(
            dry.allows(&recipe(Station::Workbench, Rarity::Common))
                .is_ok()
        );
        assert_eq!(
            dry.allows(&recipe(Station::Smelter, Rarity::Common)),
            Err(CraftGate::NoStation(Station::Smelter))
        );
        assert_eq!(
            dry.allows(&recipe(Station::Workbench, Rarity::Uncommon)),
            Err(CraftGate::Rarity(Rarity::Uncommon))
        );
        assert!(camp.present(&rec).all(|s| s.id != "smelter"));
        rec.grant(Utility::Water);
        let wet = camp.crafting(&rec);
        assert!(
            wet.allows(&recipe(Station::Smelter, Rarity::Uncommon))
                .is_ok()
        );
        assert_eq!(
            wet.allows(&recipe(Station::Smelter, Rarity::Rare)),
            Err(CraftGate::Rarity(Rarity::Rare))
        );
        assert!(camp.present(&rec).any(|s| s.id == "smelter"));
    }
}
