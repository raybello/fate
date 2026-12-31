//! Local saves (FATE-34, spec 06b §14): the inventory as RON text in a slot,
//! behind a small [`SaveStore`] trait. Native writes `save/<slot>.ron`; the
//! web client stores the same text in IndexedDB. Phase 2 replaces this with
//! fate-meta (FATE-43).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::items::Inventory;

/// The slot Phase 1 uses.
pub const SLOT0: &str = "slot0";

/// What a save holds. Version 1 files without the FATE-37 fields
/// (`unlocks`, `missions`) still load: they default to empty.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SaveFile {
    /// Format version (1).
    pub version: u32,
    /// The inventory. Once the store holds it ([`SaveFile::meta_imported`])
    /// the text leaves it out, and keeps only [`SaveFile::cargo`] and
    /// [`SaveFile::local_materials`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub inventory: Inventory,
    /// Profile unlock flags (FATE-37): `camp`, `workbench`, `possession`,
    /// `m1_complete`.
    #[serde(default)]
    pub unlocks: BTreeSet<String>,
    /// Story mission progress by mission id (FATE-37).
    #[serde(default)]
    pub missions: BTreeMap<String, MissionSave>,
    /// The garage (FATE-98): owned vehicles and the run lock. Files without
    /// it load with an empty garage. Once the store holds it the text leaves
    /// it out, and keeps only each vehicle's cell charge
    /// ([`SaveFile::charges`]).
    #[serde(default, skip_serializing_if = "is_default")]
    pub garage: crate::garage::Garage,
    /// Settlements by id (FATE-52): the camp's utilities. Files without it
    /// load with none.
    #[serde(default)]
    pub settlements: BTreeMap<String, crate::settlement::SettlementRecord>,
    /// The player's world in the world store (FATE-47): its edits persist.
    /// Files without it make a new world on first attach.
    #[serde(default)]
    pub world: Option<fate_world::persist::WorldId>,
    /// The garage and inventory went into the solo store (FATE-136): the
    /// one-time import ran, and the store holds them from then on. Files
    /// without it have not been imported.
    #[serde(default)]
    pub meta_imported: bool,
    /// Since the import (FATE-136): the cargo items, which the store does
    /// not hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cargo: Vec<crate::items::ItemInstance>,
    /// Since the import: materials the store does not know.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub local_materials: BTreeMap<String, u32>,
    /// Since the import: each garage vehicle's cell charge, by store id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub charges: BTreeMap<u64, f32>,
    /// The world loot caches the player has emptied (FATE-128), by world
    /// seed, then cache id, with the store time each was emptied, ms since
    /// the epoch ([`crate::world_caches::LootedCaches`]): a player world
    /// keeps them empty until they refill. Files without it have none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub looted_caches: BTreeMap<u64, BTreeMap<u64, u64>>,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// One mission's progress: where it resumes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MissionSave {
    /// The beat of the last checkpoint.
    pub checkpoint_beat: u32,
    /// The area the player resumes in.
    pub checkpoint_area: String,
    /// The player's vehicle: the part at each anchor.
    pub loadout: Vec<(String, String)>,
    /// Finished.
    pub complete: bool,
    /// The mission's settlement-project calls (FATE-52), resent unchanged
    /// on resume. Files without it have none.
    #[serde(default)]
    pub project: crate::project::ProjectCalls,
}

impl SaveFile {
    /// A save of `inventory`.
    pub fn new(inventory: Inventory) -> Self {
        Self {
            version: 1,
            inventory,
            unlocks: BTreeSet::new(),
            missions: BTreeMap::new(),
            garage: crate::garage::Garage::default(),
            settlements: BTreeMap::new(),
            world: None,
            meta_imported: false,
            cargo: Vec::new(),
            local_materials: BTreeMap::new(),
            charges: BTreeMap::new(),
            looted_caches: BTreeMap::new(),
        }
    }

    /// The save as written once the store holds the inventory and garage
    /// (FATE-136): without them, keeping only what the store does not hold
    /// (the cargo, materials it does not know, each vehicle's charge).
    /// Unchanged before the import.
    pub fn slimmed(&self) -> Self {
        if !self.meta_imported {
            return self.clone();
        }
        let keys = crate::garage::store::Keys::solo();
        let mut s = self.clone();
        s.cargo.extend(
            self.inventory
                .items
                .iter()
                .filter(|i| i.flags & crate::items::item_flags::CARGO != 0)
                .cloned(),
        );
        s.local_materials.extend(
            self.inventory
                .materials
                .iter()
                .filter(|(k, g)| **g > 0 && !keys.knows_material(k))
                .map(|(k, g)| (k.clone(), *g)),
        );
        s.charges
            .extend(self.garage.vehicles.iter().map(|v| (v.id, v.charge)));
        s.inventory = Inventory::default();
        s.garage = crate::garage::Garage::default();
        s
    }

    /// The inventory and garage a load starts from, after the import: the
    /// cargo and local materials, and a placeholder for each vehicle with
    /// its charge, which the store's projection completes on attach.
    fn widened(mut self) -> Self {
        if !self.meta_imported {
            return self;
        }
        let cargo = std::mem::take(&mut self.cargo);
        let materials = std::mem::take(&mut self.local_materials);
        let charges = std::mem::take(&mut self.charges);
        if self.inventory == Inventory::default() {
            self.inventory.next_instance = cargo.iter().map(|i| i.instance_id).max().unwrap_or(0);
            self.inventory.items = cargo;
            self.inventory.materials = materials;
        }
        if self.garage == crate::garage::Garage::default() {
            self.garage.vehicles = charges
                .iter()
                .map(|(&id, &charge)| crate::garage::GarageVehicle {
                    id,
                    name: String::new(),
                    state: Default::default(),
                    loadout: Default::default(),
                    wreck_damage: BTreeMap::new(),
                    charge,
                })
                .collect();
            self.garage.next_id = charges.keys().max().map_or(1, |m| m + 1);
        }
        self
    }

    /// RON text, pretty-printed so a save can be read and diffed.
    pub fn to_text(&self) -> Result<String, SaveError> {
        ron::ser::to_string_pretty(&self.slimmed(), ron::ser::PrettyConfig::default())
            .map_err(|e| SaveError::Format(e.to_string()))
    }

    /// Parses RON text; rejects other versions.
    pub fn from_text(text: &str) -> Result<Self, SaveError> {
        let s: Self = ron::from_str(text).map_err(|e| SaveError::Format(e.to_string()))?;
        if s.version != 1 {
            return Err(SaveError::Format(format!(
                "unsupported save version {}",
                s.version
            )));
        }
        Ok(s.widened())
    }
}

/// A save that could not be read or written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
    /// The store failed (disk, IndexedDB).
    Store(String),
    /// The text is not a save.
    Format(String),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(m) => write!(f, "save store: {m}"),
            Self::Format(m) => write!(f, "save format: {m}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// Where saves live. Text in, text out; the format is [`SaveFile`].
pub trait SaveStore {
    /// The text in `slot`, or `None` if it was never written.
    fn load_text(&mut self, slot: &str) -> Result<Option<String>, SaveError>;
    /// Replaces the text in `slot`.
    fn store_text(&mut self, slot: &str, text: &str) -> Result<(), SaveError>;

    /// Loads the save in `slot`, if any.
    fn load(&mut self, slot: &str) -> Result<Option<SaveFile>, SaveError> {
        self.load_text(slot)?
            .map(|t| SaveFile::from_text(&t))
            .transpose()
    }

    /// Writes `save` to `slot`.
    fn store(&mut self, slot: &str, save: &SaveFile) -> Result<(), SaveError> {
        self.store_text(slot, &save.to_text()?)
    }
}

/// Saves kept in memory: tests, and the web client's cache in front of
/// IndexedDB.
#[derive(Clone, Debug, Default)]
pub struct MemoryStore {
    /// Text by slot.
    pub slots: std::collections::BTreeMap<String, String>,
}

impl SaveStore for MemoryStore {
    fn load_text(&mut self, slot: &str) -> Result<Option<String>, SaveError> {
        Ok(self.slots.get(slot).cloned())
    }
    fn store_text(&mut self, slot: &str, text: &str) -> Result<(), SaveError> {
        self.slots.insert(slot.to_string(), text.to_string());
        Ok(())
    }
}

/// Saves as files: `<dir>/<slot>.ron`. Writes go to a temporary file that
/// is then renamed, so a crash never leaves half a save.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct FileStore {
    /// The directory, `save/` by default.
    pub dir: std::path::PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
impl FileStore {
    /// A store in `dir`.
    pub fn new(dir: impl Into<std::path::PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, slot: &str) -> std::path::PathBuf {
        self.dir.join(format!("{slot}.ron"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for FileStore {
    fn default() -> Self {
        Self::new("save")
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl SaveStore for FileStore {
    fn load_text(&mut self, slot: &str) -> Result<Option<String>, SaveError> {
        match std::fs::read_to_string(self.path(slot)) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(SaveError::Store(e.to_string())),
        }
    }
    fn store_text(&mut self, slot: &str, text: &str) -> Result<(), SaveError> {
        let err = |e: std::io::Error| SaveError::Store(e.to_string());
        std::fs::create_dir_all(&self.dir).map_err(err)?;
        let tmp = self.dir.join(format!("{slot}.ron.tmp"));
        std::fs::write(&tmp, text).map_err(err)?;
        std::fs::rename(&tmp, self.path(slot)).map_err(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::{ItemInstance, PerkRoll, Rarity, item_flags};

    fn sample() -> Inventory {
        let mut inv = Inventory::default();
        inv.add_material("mat.scrap_steel", 23_000, 5_000_000);
        inv.add_material("mat.rubber", 7_000, 5_000_000);
        inv.add_item(ItemInstance {
            instance_id: 0,
            archetype: "tire.all_terrain".into(),
            rarity: Rarity::Common,
            perks: vec![PerkRoll {
                column: 0,
                perk_id: "perk.grip_fixed".into(),
            }],
            health: 0.75,
            flags: item_flags::CRAFTED,
        });
        inv
    }

    #[test]
    fn memory_round_trip() {
        let mut s = MemoryStore::default();
        assert_eq!(s.load(SLOT0).unwrap(), None);
        let save = SaveFile::new(sample());
        s.store(SLOT0, &save).unwrap();
        assert_eq!(s.load(SLOT0).unwrap(), Some(save));
    }

    #[test]
    fn file_round_trip() {
        let dir = std::env::temp_dir().join(format!("fate-save-test-{}", std::process::id()));
        let mut s = FileStore::new(&dir);
        let save = SaveFile::new(sample());
        s.store(SLOT0, &save).unwrap();
        let text = std::fs::read_to_string(dir.join("slot0.ron")).unwrap();
        assert!(text.contains("mat.scrap_steel"));
        assert_eq!(FileStore::new(&dir).load(SLOT0).unwrap(), Some(save));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn other_versions_are_rejected() {
        let text = SaveFile::new(sample())
            .to_text()
            .unwrap()
            .replace("version: 1", "version: 9");
        assert!(matches!(
            SaveFile::from_text(&text),
            Err(SaveError::Format(_))
        ));
    }
}
