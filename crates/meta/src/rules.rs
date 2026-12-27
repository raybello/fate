//! What a store needs besides its rows: the tunable rules (`data/meta.ron`,
//! plus the tiers in `data/rarity.ron` and the repair fraction in
//! `data/crafting.ron`), the content catalog, the loot roller, the server
//! signature check and the clock. Each is injected, so the memory store,
//! the SpacetimeDB module and a Postgres service share them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ids::*;
use crate::types::*;

/// The sim's fixed tick rate. Must match `fate_core`'s 60 Hz step; claims
/// count ticks.
pub const TICK_HZ: u64 = 60;

/// The starter kit granted on first sign-in (07a §2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterKit {
    /// The starter vehicle's class.
    pub vehicle_class: String,
    /// Its name in the garage.
    pub vehicle_name: String,
    /// Parts fitted to it: (anchor, archetype).
    pub fitted: Vec<(String, String)>,
    /// Loose items.
    pub items: Vec<String>,
    /// Materials.
    pub materials: Vec<(String, u32)>,
    /// Patterns unlocked from the start.
    pub patterns: Vec<String>,
    /// Utilities the account starts with.
    pub utilities: Vec<Utility>,
}

/// The cost of a rarity relative to Common (07a §4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RarityCost {
    /// Multiplies the archetype's base cost (rounded up per material).
    pub factor: f32,
    /// Extra units of the archetype's tier material for each tier.
    pub extra: Vec<(Rarity, u32)>,
}

/// `data/meta.ron`: the store's rules. Every number is tunable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetaFile {
    /// File version.
    pub version: u32,
    /// The starter kit.
    pub starter: StarterKit,
    /// Units per account per UTC day from solo sources, by material tier.
    pub daily_caps: Vec<(Rarity, u64)>,
    /// The highest rarity a solo claim can roll.
    pub solo_max_rarity: Rarity,
    /// Slack on the per-minute yield table.
    pub plausibility_margin: f32,
    /// Wall-clock time since the previous claim, as a fraction of the tick
    /// time claimed, below which a claim is implausible.
    pub min_wall_clock_ratio: f32,
    /// Units per minute, by vehicle class, then material.
    pub max_yield_per_min: Vec<(String, Vec<(String, f32)>)>,
    /// Loot-source claims per minute of play.
    pub solo_item_claims_per_min: f32,
    /// The cost of each rarity above Common.
    pub rarity_cost: Vec<(Rarity, RarityCost)>,
    /// The utility each rarity's crafting needs; Exotic is never craftable.
    pub craft_gate: Vec<(Rarity, Utility)>,
    /// Fraction of the craft cost a dismantle returns, before condition.
    pub dismantle_return: f32,
    /// Dismantles of one archetype that unlock its pattern.
    pub pattern_dismantles: u16,
    /// Units of the tier material per tuning level, by rarity.
    pub tune_cost: Vec<(Rarity, u32)>,
    /// The least damage a wreck does to each part in a breakdown.
    pub min_wreck_damage: u16,
    /// Fraction of the frame's craft cost returned as scrap.
    pub frame_scrap_fraction: f32,
    /// The material frames scrap into.
    pub scrap_material: String,
}

/// One tier in `data/rarity.ron` (shared with fate-game).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TierDef {
    /// The tier.
    pub tier: Rarity,
    /// Random perk columns.
    pub random_perk_columns: u8,
    /// Fixed perks.
    pub fixed_perks: u8,
    /// Options per column.
    pub options_per_column: u8,
    /// Two options from top activities.
    pub double_options_from_top_activities: bool,
    /// The tuning cap.
    pub tuning_levels: u8,
    /// Shown in the reference docs.
    pub typical_source: String,
    /// Weight in a generic table.
    pub generic_drop_weight: u32,
}

/// `data/rarity.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RarityFile {
    /// File version.
    pub version: u32,
    /// The tiers.
    pub tiers: Vec<TierDef>,
}

/// `data/crafting.ron` (shared with the Phase 1 workbench).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CraftingFile {
    /// File version.
    pub version: u32,
    /// Workbench reach (Phase 1).
    pub workbench_radius_m: f32,
    /// Repair cost as a fraction of the craft cost.
    pub repair_fraction: f32,
}

/// A part kind, as `fate_sim::vehicle::PartKind` names it in data files.
/// A mount's [`SlotKind`] is `SlotKind::of` this name (`"Tire"`).
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PartKindName {
    Frame,
    Panel,
    Engine,
    Transmission,
    Differential,
    Suspension,
    Tire,
    Wheel,
    Brake,
    Battery,
    CoreChip,
    Cooling,
    Utility,
    WeaponMount,
    Bed,
}

impl PartKindName {
    /// The slot kind for mounts of this part kind.
    pub fn slot(self) -> SlotKind {
        SlotKind::of(&format!("{self:?}"))
    }
}

/// The loaner in `data/garage.ron`: the owner's scrap vehicle (FATE-100,
/// FATE-98). fate-game builds its loadout (`LoanerDef::loadout`); the store
/// only needs its name and vehicle, and reads the rest so the file stays one
/// source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoanerDef {
    /// The vehicle class.
    pub vehicle: String,
    /// Its name.
    pub name: String,
    /// Lower-tier parts in place of the file's: (anchor, part id).
    #[serde(default)]
    pub parts: Vec<(String, String)>,
    /// Every part's condition, (lowest, highest), 0 to 1.
    #[serde(default = "full_condition")]
    pub condition: (f32, f32),
    /// The scrap look the client draws.
    #[serde(default)]
    pub look: LoanerLook,
}

fn full_condition() -> (f32, f32) {
    (1.0, 1.0)
}

/// The loaner's scrap finish in `data/garage.ron` (fate-game's `Finish`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoanerLook {
    /// Linear RGB tint.
    pub tint: (f32, f32, f32),
    /// How far the albedo mixes towards the tint, 0 to 1.
    pub amount: f32,
    /// Lowest roughness.
    pub roughness: f32,
}

/// `data/garage.ron` (FATE-98, shared with fate-game's garage).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GarageFile {
    /// File version.
    pub version: u32,
    /// Garage size at settlement tier 0.
    pub capacity_base: u32,
    /// More vehicles per settlement tier.
    pub capacity_per_tier: u32,
    /// Exotic parts per vehicle.
    pub max_exotic_parts: u32,
    /// Exotic weapons per vehicle.
    pub max_exotic_weapons: u32,
    /// The frame carries at most this multiple of its stock parts' mass.
    pub frame_rating: f32,
    /// Construction machines, never in a garage.
    pub construction: Vec<String>,
    /// Part kinds a vehicle cannot go without: assemble fills every such
    /// mount, and they can be swapped but not taken off.
    pub needs: Vec<PartKindName>,
    /// Longest vehicle name, in characters.
    pub name_max_chars: u32,
    /// The loaner.
    pub loaner: LoanerDef,
}

impl GarageFile {
    /// Whether mounts of this slot kind must stay filled.
    pub fn needed(&self, kind: SlotKind) -> bool {
        self.needs.iter().any(|k| k.slot() == kind)
    }
}

/// The rules a store runs, resolved to ids.
#[derive(Clone, Debug)]
pub struct MetaRules {
    /// `data/meta.ron` as written.
    pub file: MetaFile,
    /// Perk columns per rarity.
    pub perk_columns: BTreeMap<Rarity, u8>,
    /// Tuning cap per rarity.
    pub tuning_cap: BTreeMap<Rarity, u8>,
    /// Repair fraction.
    pub repair_fraction: f32,
    /// Daily caps by tier.
    pub daily_caps: BTreeMap<Rarity, u64>,
    /// Yields by class and material.
    pub yields: BTreeMap<(VehicleClass, MaterialId), f32>,
    /// Cost per rarity.
    pub rarity_cost: BTreeMap<Rarity, RarityCost>,
    /// Utility needed per craftable rarity.
    pub craft_gate: BTreeMap<Rarity, Utility>,
    /// Tune cost per rarity.
    pub tune_cost: BTreeMap<Rarity, u32>,
    /// The scrap material.
    pub scrap: MaterialId,
    /// `data/garage.ron`.
    pub garage: GarageFile,
}

/// A rules file failed to parse or is inconsistent.
#[derive(Debug, thiserror::Error)]
pub enum RulesError {
    /// RON syntax or schema.
    #[error("{file}: {err}")]
    Parse {
        /// Which file.
        file: &'static str,
        /// The error.
        err: ron::error::SpannedError,
    },
    /// Reading from disk.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// A missing tier or similar.
    #[error("{0}")]
    Invalid(String),
}

impl MetaRules {
    /// Parses the three files' text (for wasm, which has no file system).
    pub fn from_ron(
        meta: &str,
        rarity: &str,
        crafting: &str,
        garage: &str,
    ) -> Result<Self, RulesError> {
        let garage: GarageFile = ron::from_str(garage).map_err(|err| RulesError::Parse {
            file: "garage.ron",
            err,
        })?;
        let file: MetaFile = ron::from_str(meta).map_err(|err| RulesError::Parse {
            file: "meta.ron",
            err,
        })?;
        let rarity: RarityFile = ron::from_str(rarity).map_err(|err| RulesError::Parse {
            file: "rarity.ron",
            err,
        })?;
        let crafting: CraftingFile = ron::from_str(crafting).map_err(|err| RulesError::Parse {
            file: "crafting.ron",
            err,
        })?;
        let mut perk_columns = BTreeMap::new();
        let mut tuning_cap = BTreeMap::new();
        for t in &rarity.tiers {
            perk_columns.insert(t.tier, t.random_perk_columns);
            tuning_cap.insert(t.tier, t.tuning_levels);
        }
        for r in Rarity::ALL {
            if !perk_columns.contains_key(&r) {
                return Err(RulesError::Invalid(format!("rarity.ron has no {r:?} tier")));
            }
        }
        let yields = file
            .max_yield_per_min
            .iter()
            .flat_map(|(class, mats)| {
                mats.iter()
                    .map(move |(m, y)| ((VehicleClass::of(class), MaterialId::of(m)), *y))
            })
            .collect();
        Ok(Self {
            perk_columns,
            tuning_cap,
            repair_fraction: crafting.repair_fraction,
            garage,
            daily_caps: file.daily_caps.iter().copied().collect(),
            yields,
            rarity_cost: file.rarity_cost.iter().cloned().collect(),
            craft_gate: file.craft_gate.iter().copied().collect(),
            tune_cost: file.tune_cost.iter().copied().collect(),
            scrap: MaterialId::of(&file.scrap_material),
            file,
        })
    }

    /// Loads `meta.ron`, `rarity.ron`, `crafting.ron` and `garage.ron` from a
    /// data folder.
    pub fn load(data_dir: &std::path::Path) -> Result<Self, RulesError> {
        let read = |f: &str| std::fs::read_to_string(data_dir.join(f));
        Self::from_ron(
            &read("meta.ron")?,
            &read("rarity.ron")?,
            &read("crafting.ron")?,
            &read("garage.ron")?,
        )
    }

    /// The repository's `data/` folder (tests and tools).
    pub fn repo_data_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
    }

    /// The craft cost of an archetype at a rarity: the base cost times the
    /// rarity factor, rounded up per material, plus the extra tier
    /// materials. Sorted by material.
    pub fn craft_cost(&self, a: &ArchetypeDef, rarity: Rarity) -> Vec<(MaterialId, u32)> {
        let mut out: BTreeMap<MaterialId, u32> = BTreeMap::new();
        let cost = self.rarity_cost.get(&rarity);
        let factor = cost.map_or(1.0, |c| c.factor);
        for &(m, n) in &a.base_cost {
            *out.entry(m).or_default() += (n as f32 * factor).ceil() as u32;
        }
        for &(tier, n) in cost.map_or(&[][..], |c| &c.extra[..]) {
            if let Some(&m) = a.tier_material.get(&tier) {
                *out.entry(m).or_default() += n;
            }
        }
        out.into_iter().collect()
    }
}

/// What kind of thing an archetype is, for the Exotic equip limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemKind {
    /// A vehicle frame.
    Frame,
    /// A part.
    Part,
    /// A weapon.
    Weapon,
}

/// What the store knows about an archetype. Built from `data/parts` and
/// `data/weapons` by FATE-45; tests build it in code.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArchetypeDef {
    /// The data key.
    pub key: String,
    /// Frame, part or weapon.
    pub kind: ItemKind,
    /// The slot kind it fits (none for frames).
    pub slot: Option<SlotKind>,
    /// The Common craft cost.
    pub base_cost: Vec<(MaterialId, u32)>,
    /// The material each tier's extra cost is paid in.
    pub tier_material: BTreeMap<Rarity, MaterialId>,
    /// Stats that tuning can raise.
    pub tunable: Vec<StatId>,
}

/// A vehicle class: its frame and slots.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VehicleClassDef {
    /// The data key.
    pub key: String,
    /// The frame archetype.
    pub frame: ArchetypeId,
    /// Mounts and the slot kind each takes.
    pub slots: Vec<(MountSlot, SlotKind)>,
}

/// A settlement project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectDef {
    /// The data key.
    pub key: String,
    /// Materials needed in total.
    pub needs: Vec<(MaterialId, u64)>,
    /// Utilities granted when it completes.
    pub unlocks: Vec<Utility>,
}

/// The content a store resolves ids against.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    /// Archetypes.
    pub archetypes: BTreeMap<ArchetypeId, ArchetypeDef>,
    /// Vehicle classes.
    pub vehicles: BTreeMap<VehicleClass, VehicleClassDef>,
    /// Material tiers (for the daily caps).
    pub materials: BTreeMap<MaterialId, Rarity>,
    /// Settlement projects.
    pub projects: BTreeMap<ProjectId, ProjectDef>,
}

impl Catalog {
    /// Adds an archetype, refusing a key whose id collides with another.
    pub fn add_archetype(&mut self, a: ArchetypeDef) -> Result<ArchetypeId, RulesError> {
        let id = ArchetypeId::of(&a.key);
        if let Some(old) = self.archetypes.get(&id).filter(|o| o.key != a.key) {
            return Err(RulesError::Invalid(format!(
                "archetype ids of {} and {} collide",
                old.key, a.key
            )));
        }
        self.archetypes.insert(id, a);
        Ok(id)
    }

    /// Adds a vehicle class, refusing an id collision.
    pub fn add_vehicle(&mut self, v: VehicleClassDef) -> Result<VehicleClass, RulesError> {
        let id = VehicleClass::of(&v.key);
        if let Some(old) = self.vehicles.get(&id).filter(|o| o.key != v.key) {
            return Err(RulesError::Invalid(format!(
                "vehicle class ids of {} and {} collide",
                old.key, v.key
            )));
        }
        self.vehicles.insert(id, v);
        Ok(id)
    }

    /// Adds a material with its tier.
    pub fn add_material(&mut self, key: &str, tier: Rarity) -> MaterialId {
        let id = MaterialId::of(key);
        self.materials.insert(id, tier);
        id
    }

    /// Adds a project.
    pub fn add_project(&mut self, p: ProjectDef) -> ProjectId {
        let id = ProjectId::of(&p.key);
        self.projects.insert(id, p);
        id
    }

    /// Checks that everything the rules name exists.
    pub fn check(&self, rules: &MetaRules) -> Result<(), RulesError> {
        let s = &rules.file.starter;
        let missing = |what: &str, key: &str| {
            RulesError::Invalid(format!("{what} {key} is not in the catalog"))
        };
        for key in [&s.vehicle_class, &rules.garage.loaner.vehicle] {
            if !self.vehicles.contains_key(&VehicleClass::of(key)) {
                return Err(missing("vehicle class", key));
            }
        }
        for key in s
            .fitted
            .iter()
            .map(|(_, k)| k)
            .chain(&s.items)
            .chain(&s.patterns)
        {
            if !self.archetypes.contains_key(&ArchetypeId::of(key)) {
                return Err(missing("archetype", key));
            }
        }
        for (key, _) in &s.materials {
            if !self.materials.contains_key(&MaterialId::of(key)) {
                return Err(missing("material", key));
            }
        }
        Ok(())
    }
}

/// What a roll is for. The store fills it in; the roller never sees client
/// input other than the loot source and contribution the server accepted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollRequest {
    /// The table.
    pub source: LootSourceId,
    /// Who it is for.
    pub account: AccountId,
    /// Deterministic per (store seed, request, account, roll index).
    pub seed: u64,
    /// Contribution score (match reports) or 0 (solo claims).
    pub contribution: u32,
    /// Drops above this rarity are lowered to it.
    pub max_rarity: Rarity,
    /// Runs of this activity since the last Legendary (07a §3 pity).
    pub pity_runs: u16,
    /// The Origin trait to add, if any.
    pub origin: Option<OriginId>,
}

/// One rolled drop (FATE-44's `Drop`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Drop {
    /// An item.
    Item {
        /// What.
        archetype: ArchetypeId,
        /// Tier.
        rarity: Rarity,
        /// Rolled perk columns.
        perks: Vec<PerkSlotRoll>,
        /// Origin trait.
        origin: Option<OriginId>,
    },
    /// Materials.
    Material {
        /// What.
        id: MaterialId,
        /// How many units.
        amount: u32,
    },
}

/// Rolls loot. `fate_game::loot` (FATE-44) implements it from
/// `data/loot/*.ron`; it must be pure and deterministic in `req.seed`.
pub trait LootRoller: Send + Sync {
    /// The drops for one roll.
    fn roll(&self, req: &RollRequest) -> Vec<Drop>;
}

/// Checks trusted servers' signatures (07a §2 `server_key`).
pub trait ServerVerifier: Send + Sync {
    /// Whether `sig` is `server_id`'s signature over `msg`, and the server
    /// is registered with `role` and not revoked.
    fn verify(&self, server_id: u32, role: ServerRole, msg: &[u8], sig: &[u8]) -> bool;
}

/// The bytes a trusted server signs for a call: a context string and the
/// bincode of the payload, so a signature for one call cannot be replayed
/// as another.
pub fn signing_bytes<T: Serialize>(context: &str, payload: &T) -> Vec<u8> {
    let mut out = context.as_bytes().to_vec();
    out.push(0);
    // Plain data types: encoding cannot fail.
    out.extend(
        bincode::serde::encode_to_vec(payload, bincode::config::standard())
            .expect("payload encodes"),
    );
    out
}

/// Wall-clock time for daily caps and claim checks.
pub trait Clock: Send + Sync {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> u64;
}

/// The UTC day number for a time.
pub fn utc_day(ms: u64) -> u32 {
    (ms / 86_400_000) as u32
}
