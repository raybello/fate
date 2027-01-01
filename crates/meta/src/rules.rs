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
    /// The condition of the `fitted` parts, per mille (Mission 1's worn
    /// street tyres, FATE-136); full when absent.
    #[serde(default)]
    pub fitted_condition: Option<u16>,
    /// Weapons fitted to it at full condition: (mount anchor, archetype).
    /// The starter pickup comes armed, so it plays Scrapyard Brawl as it is
    /// (owner-approved 2026-12-31). An account made before that gets them on
    /// its next sign-in ([`crate::engine::Engine::arm_starter`]).
    #[serde(default)]
    pub weapons: Vec<(String, String)>,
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
    /// The material each tier's extra craft cost and tuning cost are paid in.
    pub tier_materials: Vec<(Rarity, String)>,
    /// Stats tuning can raise, in `StatId` order (`data/stats.ron` names).
    pub tunable_stats: Vec<String>,
    /// Runs of one activity without a Legendary before pity applies.
    pub pity_runs: u16,
    /// The Legendary weight multiplier under pity.
    pub pity_legendary_multiplier: u32,
    /// Every account's matchmaking rating until match results move it.
    pub mmr_start: i32,
    /// The least damage a wreck does to each part in a breakdown.
    pub min_wreck_damage: u16,
    /// Fraction of the frame's craft cost returned as scrap.
    pub frame_scrap_fraction: f32,
    /// The material frames scrap into.
    pub scrap_material: String,
    /// Display names and account links (FATE-99).
    #[serde(default)]
    pub accounts: AccountRules,
}

/// `meta.ron`'s `accounts` (FATE-99): what a display name may be, and how
/// long an account-link secret lasts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AccountRules {
    /// Shortest display name, in characters.
    pub name_min: usize,
    /// Longest display name, in characters.
    pub name_max: usize,
    /// Words a display name may not contain, after folding case, look-alike
    /// digits and symbols, and dropping everything but letters.
    pub blocked_words: Vec<String>,
    /// How long a `begin_link` secret works, s.
    pub link_secret_s: u64,
}

impl Default for AccountRules {
    fn default() -> Self {
        Self {
            name_min: 3,
            name_max: 20,
            blocked_words: vec![],
            link_secret_s: 600,
        }
    }
}

impl AccountRules {
    /// Whether `name` is a good display name: its length, its characters
    /// (letters, digits, and single spaces, `-`, `_` or `.` between them), and
    /// no blocked word.
    pub fn check_name(&self, name: &str) -> bool {
        let n = name.chars().count();
        if n < self.name_min || n > self.name_max || name.trim() != name || name.contains("  ") {
            return false;
        }
        if !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
        {
            return false;
        }
        let folded: String = name
            .chars()
            .filter_map(|c| match c.to_ascii_lowercase() {
                '0' => Some('o'),
                '1' | '!' => Some('i'),
                '3' => Some('e'),
                '4' | '@' => Some('a'),
                '5' | '$' => Some('s'),
                '7' => Some('t'),
                c if c.is_alphabetic() => Some(c.to_lowercase().next().unwrap_or(c)),
                _ => None,
            })
            .collect();
        !self
            .blocked_words
            .iter()
            .any(|w| folded.contains(w.as_str()))
    }
}

/// `data/economy.ron` (FATE-48): the limits on solo sources and the rate
/// limit. Every number is tunable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EconomyFile {
    /// File version.
    pub version: u32,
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
    /// Loot-source claims per minute for sources whose key starts with a
    /// prefix (`"enemy."`), in place of `solo_item_claims_per_min`; each
    /// prefix is checked on its own (FATE-136).
    #[serde(default)]
    pub claim_rates: Vec<(String, f32)>,
    /// The share of a part's material bill its salvage gives back
    /// (FATE-31's `salvage_fraction`, FATE-136).
    #[serde(default)]
    pub salvage_fraction: f32,
    /// Salvage claims a minute (`salvage_item`, FATE-136).
    #[serde(default)]
    pub debris_claims_per_min: f32,
    /// Salvage grams a minute, by material (FATE-136).
    #[serde(default)]
    pub debris_grams_per_min: Vec<(String, f32)>,
    /// A world object of at least this mass (kg) is a set piece: claimable
    /// once per world, whatever its placement, and outside the grams a
    /// minute (FATE-136).
    #[serde(default)]
    pub debris_set_piece_kg: f32,
    /// The world's chunk grid: a debris placement's chunk is within this many
    /// chunks of the origin on every axis (FATE-136).
    #[serde(default)]
    pub debris_grid_half_chunks: i32,
    /// Mutating calls per second per account (token refill rate).
    pub rate_limit_per_s: u32,
    /// The token bucket's size: the longest burst.
    pub rate_limit_burst: u32,
    /// Match results (FATE-61).
    #[serde(default)]
    pub matches: MatchRules,
}

/// `economy.ron`'s `matches`: what a match report may claim and how mmr
/// moves (07b §7, §8; FATE-61).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MatchRules {
    /// The Elo K factor (the start is `meta.ron`'s `mmr_start`).
    pub mmr_k: f64,
    /// The most contribution one player can report.
    pub max_contribution: u32,
    /// The longest a match can last, in seconds.
    pub max_duration_s: u32,
    /// Activities whose wrecks persist (FATE-62's `persist_wrecks`): a
    /// wrecked owned vehicle is wrecked for good. Anywhere else a wreck
    /// only costs condition.
    pub persist_wrecks: Vec<String>,
}

impl Default for MatchRules {
    fn default() -> Self {
        Self {
            mmr_k: 24.0,
            max_contribution: 1000,
            max_duration_s: 3600,
            persist_wrecks: vec![],
        }
    }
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

/// The loaner in `data/garage.ron`: the fields the store needs. fate-game's
/// loader owns the file and rejects unknown fields; this reader takes only
/// what it uses, so FATE-98 can grow the file without breaking the store.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoanerDef {
    /// The vehicle class.
    pub vehicle: String,
    /// Its name.
    pub name: String,
}

/// `data/garage.ron` (FATE-98): the fields the store needs. fate-game's
/// `GarageRules` owns the file and rejects unknown fields; this reader
/// ignores the fields it does not use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

/// The rules a store runs, resolved to ids. Serializable, so a client can
/// embed them pre-parsed (the web build's solo store, FATE-136).
#[derive(Clone, Debug, Serialize, Deserialize)]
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
    /// `data/economy.ron`.
    pub economy: EconomyFile,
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
    /// Parses the files' text (for wasm, which has no file system).
    pub fn from_ron(
        meta: &str,
        rarity: &str,
        crafting: &str,
        garage: &str,
        economy: &str,
    ) -> Result<Self, RulesError> {
        let economy: EconomyFile = ron::from_str(economy).map_err(|err| RulesError::Parse {
            file: "economy.ron",
            err,
        })?;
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
        let yields = economy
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
            daily_caps: economy.daily_caps.iter().copied().collect(),
            economy,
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
            &read("economy.ron")?,
        )
    }

    /// The repository's `data/` folder (tests and tools).
    pub fn repo_data_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")
    }

    /// The cost of one craft of an archetype at a rarity, in grams: the
    /// Common recipe's inputs (`base_cost`, for `craft_count` items) times
    /// the rarity factor, rounded up per material, plus the extra tier
    /// materials, given in units and converted with each material's
    /// `unit_g`. Sorted by material.
    pub fn craft_cost(
        &self,
        catalog: &Catalog,
        a: &ArchetypeDef,
        rarity: Rarity,
    ) -> Vec<(MaterialId, u32)> {
        let mut out: BTreeMap<MaterialId, u32> = BTreeMap::new();
        let cost = self.rarity_cost.get(&rarity);
        let factor = cost.map_or(1.0, |c| c.factor) as f64;
        for &(m, n) in &a.base_cost {
            // Rounded to a millionth first, so f32 noise in the factor
            // cannot push a whole gram up.
            let exact = ((n as f64 * factor) * 1e6).round() / 1e6;
            *out.entry(m).or_default() += exact.ceil() as u32;
        }
        for &(tier, n) in cost.map_or(&[][..], |c| &c.extra[..]) {
            if let Some(&m) = a.tier_material.get(&tier) {
                *out.entry(m).or_default() += n * catalog.unit_g(m);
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
    /// A core chip (the alien's, not the vehicle's).
    Chip,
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
    /// The Common recipe's inputs in grams, for `craft_count` items.
    pub base_cost: Vec<(MaterialId, u32)>,
    /// The part's material bill in grams, for one item, when it has no
    /// recipe: `data/damage.ron`'s bill for its kind (grams per kg) times
    /// its mass, FATE-31's salvage bill. Repair prices from it; crafting
    /// still needs `base_cost` (FATE-136).
    #[serde(default)]
    pub repair_bill: Vec<(MaterialId, u32)>,
    /// Items one craft makes (a set of four tyres).
    #[serde(default = "one")]
    pub craft_count: u32,
    /// Whether a Common craft needs the pattern (`requires_pattern` in
    /// its recipe). Higher tiers always do.
    #[serde(default = "yes")]
    pub common_needs_pattern: bool,
    /// The material each tier's extra cost is paid in.
    pub tier_material: BTreeMap<Rarity, MaterialId>,
    /// Stats that tuning can raise.
    pub tunable: Vec<StatId>,
    /// The chip slot a core chip goes in.
    #[serde(default)]
    pub chip_slot: Option<ChipSlot>,
}

/// A material (`data/materials_items.ron`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialDef {
    /// The data key.
    pub key: String,
    /// Its tier (the daily caps are per tier).
    pub tier: Rarity,
    /// Grams in one unit. Stores hold grams; loot tables, caps, yields and
    /// the starter kit count units.
    pub unit_g: u32,
}

fn one() -> u32 {
    1
}

fn yes() -> bool {
    true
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
    /// The stock part at each mount (`data/vehicles` mounts). A new
    /// vehicle gets them as Common items.
    #[serde(default)]
    pub stock: Vec<(MountSlot, ArchetypeId)>,
}

/// A settlement project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectDef {
    /// The data key.
    pub key: String,
    /// The settlement it belongs to (`"camp"`).
    #[serde(default)]
    pub settlement: String,
    /// Materials needed in total, in grams.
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
    /// Materials: tier (for the daily caps) and grams per unit.
    pub materials: BTreeMap<MaterialId, MaterialDef>,
    /// Settlement projects.
    pub projects: BTreeMap<ProjectId, ProjectDef>,
    /// Refining recipes (a material out), by recipe id.
    #[serde(default)]
    pub refining: BTreeMap<String, RefineDef>,
    /// Lineages, and whether each can be chosen yet.
    #[serde(default)]
    pub lineages: BTreeMap<LineageId, bool>,
    /// Loot source keys by id (`"enemy.hollow_drone"`), for the claim rate
    /// each kind of source has (FATE-136, `EconomyFile::claim_rates`).
    #[serde(default)]
    pub sources: BTreeMap<LootSourceId, String>,
    /// World objects whose debris can be claimed (FATE-136): prop chunks
    /// and vehicle parts, with what breaking each gives.
    #[serde(default)]
    pub debris: BTreeMap<DebrisId, DebrisDef>,
}

/// One world object's debris (FATE-136), built from `data/props` and
/// `data/parts` with FATE-31's bills.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DebrisDef {
    /// The data key: `"<prop id>/<chunk node>"` or a part id.
    pub key: String,
    /// A prop chunk or a vehicle part.
    pub class: DebrisClass,
    /// kg.
    pub mass_kg: f32,
    /// `data/damage.ron`'s bill for its kind times its mass, in grams.
    pub bill: Vec<(MaterialId, u32)>,
    /// At least `debris_set_piece_kg`: claimable once per world.
    pub set_piece: bool,
}

/// A refining recipe: materials in, a material out, at a station.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefineDef {
    /// The utility (station) it needs.
    pub station: Utility,
    /// Grams in.
    pub inputs: Vec<(MaterialId, u32)>,
    /// The material made.
    pub output: MaterialId,
    /// Units made per run.
    pub count: u32,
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

    /// Adds a material with its tier, one gram per unit (test fixtures).
    pub fn add_material(&mut self, key: &str, tier: Rarity) -> MaterialId {
        self.add_material_g(key, tier, 1)
    }

    /// Adds a material with its tier and grams per unit.
    pub fn add_material_g(&mut self, key: &str, tier: Rarity, unit_g: u32) -> MaterialId {
        let id = MaterialId::of(key);
        self.materials.insert(
            id,
            MaterialDef {
                key: key.into(),
                tier,
                unit_g: unit_g.max(1),
            },
        );
        id
    }

    /// A material's tier.
    pub fn tier(&self, m: MaterialId) -> Option<Rarity> {
        self.materials.get(&m).map(|d| d.tier)
    }

    /// Grams in one unit of a material (1 if unknown).
    pub fn unit_g(&self, m: MaterialId) -> u32 {
        self.materials.get(&m).map_or(1, |d| d.unit_g)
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
        // A weapon part fits a weapon mount (the data's weapons are parts of
        // kind WeaponMount, as the mounts themselves are).
        let mount = PartKindName::WeaponMount.slot();
        for (_, key) in &s.weapons {
            match self.archetypes.get(&ArchetypeId::of(key)) {
                None => return Err(missing("archetype", key)),
                Some(a) if a.slot != Some(mount) => {
                    return Err(RulesError::Invalid(format!(
                        "starter weapon {key} does not fit a weapon mount"
                    )));
                }
                Some(_) => {}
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
        /// A core chip's rolled points (empty for other items).
        chip_stats: Vec<(ChipStat, u8)>,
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

/// The loot-source claims a minute `source` allows, with the index of the
/// rate it falls under: the first `EconomyFile::claim_rates` prefix its key
/// starts with, else `solo_item_claims_per_min` (index `u32::MAX`). A claim
/// is checked per rate (FATE-136).
pub fn claim_rate(rules: &MetaRules, catalog: &Catalog, source: LootSourceId) -> (u32, f32) {
    let e = &rules.economy;
    let key = catalog.sources.get(&source);
    e.claim_rates
        .iter()
        .enumerate()
        .find(|(_, (p, _))| key.is_some_and(|k| k.starts_with(p.as_str())))
        .map_or((u32::MAX, e.solo_item_claims_per_min), |(k, (_, r))| {
            (k as u32, *r)
        })
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn display_names_follow_the_repo_rules() {
        let rules = MetaRules::load(&MetaRules::repo_data_dir()).expect("rules");
        let a = &rules.file.accounts;
        for good in [
            "Road Warden",
            "Max_01",
            "Peacock",
            "Grapevine",
            "Dickens",
            "J.R.-9",
            "Ödön",
        ] {
            assert!(a.check_name(good), "{good:?} refused");
        }
        for bad in [
            "ab",
            "Sh1tlord",
            "B!TCH",
            "f.u.c.k",
            " lead",
            "trail ",
            "a  b",
            "x<y>z",
            "twenty-one characters",
        ] {
            assert!(!a.check_name(bad), "{bad:?} allowed");
        }
    }
}
