//! Server-side loot rolls (FATE-44, spec 07a §3).
//!
//! Tables are `data/loot/*.ron` (salvage too since FATE-136) and perk
//! pools are `data/perks/*.ron`. [`LootLibrary`]
//! resolves them against the part ids in `data/parts` and the materials in
//! `data/materials_items.ron`, and implements [`LootRoller`]: pure and
//! deterministic in [`RollRequest::seed`], so the memory store, the
//! SpacetimeDB module and the balance simulator roll identically. The client
//! never calls it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use rand_core::{Rng, SeedableRng};
use rand_pcg::Pcg64Mcg;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::rules::{LootRoller, MetaRules, RollRequest, RulesError};
use crate::*;

// ------------------------------------------------------------ file formats

/// How many drops a run gives: `base + floor(contribution / per_drop)`,
/// clamped to `max`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DropCount {
    /// Drops for any completed run.
    pub base: u32,
    /// Contribution score per extra drop (0: no extra drops).
    pub per_drop: u32,
    /// The most drops.
    pub max: u32,
}

impl DropCount {
    /// The drops a completed run with `contribution` gives.
    pub fn count(&self, contribution: u32) -> u32 {
        let extra = contribution.checked_div(self.per_drop).unwrap_or(0);
        self.base.saturating_add(extra).min(self.max)
    }
}

/// How an entry picks its rarity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RarityPick {
    /// Always this tier.
    Fixed(Rarity),
    /// Weighted tiers.
    Weights(BTreeMap<Rarity, u32>),
    /// The generic weights in `data/rarity.ron`.
    Generic,
}

/// One weighted entry: an item from an archetype pool, or a material.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryFile {
    /// Weight against the table's other entries.
    pub weight: u32,
    /// Archetype keys (`"tire.mud"`) or globs (`"tire.*"`); with `amount`,
    /// material keys or globs (`"mat.*"`).
    pub pool: Vec<String>,
    /// The rarity of an item entry.
    #[serde(default)]
    pub rarity: Option<RarityPick>,
    /// A material entry: a uniform whole amount in `[min, max]`.
    #[serde(default)]
    pub amount: Option<(u32, u32)>,
    /// The unique perk an Exotic from this entry always carries.
    #[serde(default)]
    pub exotic_perk: Option<String>,
}

/// `data/loot/<source>.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootTableFile {
    /// File version (1).
    pub version: u32,
    /// The source id (`"activity.scrapyard_brawl"`), also the
    /// [`LootSourceId`] key.
    pub source: String,
    /// The Origin trait drops from this source carry.
    #[serde(default)]
    pub origin: Option<String>,
    /// How many drops a run gives.
    pub drops: DropCount,
    /// The weighted entries.
    pub entries: Vec<EntryFile>,
    /// A Legendary drop rolls two options per column (top activities).
    #[serde(default)]
    pub legendary_double_options: bool,
    /// Materials given on every roll, before the weighted picks (FATE-136:
    /// a salvage line that always dropped in FATE-34).
    #[serde(default)]
    pub fixed: Vec<FixedLine>,
}

/// A material a table gives on every roll.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedLine {
    /// The material key.
    pub material: String,
    /// Units, inclusive, uniform.
    pub amount: (u32, u32),
}

/// A stat modifier (07a §3). Adds apply before Muls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatMod {
    /// The stat (`data/stats.ron`).
    pub stat: String,
    /// Add or Mul.
    pub op: ModOp,
    /// The amount.
    pub value: f32,
}

/// How a modifier applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModOp {
    /// Added to the base.
    Add,
    /// Multiplies the result.
    Mul,
}

/// One perk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerkDef {
    /// The perk key (`"perk.tire.soft_compound"`).
    pub id: String,
    /// Shown name.
    pub name: String,
    /// Weight within its column.
    pub weight: u32,
    /// Its modifiers.
    #[serde(default)]
    pub mods: Vec<StatMod>,
    /// Tags (`"noise"`, `"origin"`...).
    #[serde(default)]
    pub tags: Vec<String>,
}

/// One perk column.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerkColumn {
    /// The column's name (`"compound"`).
    pub name: String,
    /// Its options.
    pub perks: Vec<PerkDef>,
}

/// `data/perks/<family>.ron`: the perk pool of a family of archetypes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerkFile {
    /// File version (1).
    pub version: u32,
    /// The archetype keys or globs this pool applies to.
    pub applies_to: Vec<String>,
    /// The fixed perk every Common carries.
    pub stock: PerkDef,
    /// Random columns, in order: a tier with `n` random columns rolls the
    /// first `n`. Must cover the most columns any tier rolls (4).
    pub columns: Vec<PerkColumn>,
}

// ------------------------------------------------------------ resolved

/// A material from `data/materials_items.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialRef {
    /// The key.
    pub key: String,
    /// The id.
    pub id: MaterialId,
    /// The tier.
    pub tier: Rarity,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Pool {
    Items {
        archetypes: Vec<(ArchetypeId, u32)>,
        rarity: BTreeMap<Rarity, u32>,
        exotic_perk: Option<PerkId>,
    },
    Material {
        materials: Vec<MaterialId>,
        min: u32,
        max: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    weight: u32,
    pool: Pool,
}

/// A table resolved to ids.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LootTable {
    /// The file as written.
    pub file: LootTableFile,
    entries: Vec<Entry>,
    /// The fixed lines, resolved: (material, min, max) units.
    #[serde(default)]
    fixed: Vec<(MaterialId, u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Column {
    perks: Vec<(PerkId, u32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pools {
    stock: PerkId,
    columns: Vec<Column>,
}

/// The tier rules the roller needs (from `data/rarity.ron` and
/// `data/meta.ron`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TierRules {
    /// Random perk columns per tier.
    pub columns: BTreeMap<Rarity, u8>,
    /// Generic drop weights per tier.
    pub generic: BTreeMap<Rarity, u32>,
    /// Dry runs before pity applies.
    pub pity_runs: u16,
    /// The Legendary weight multiplier under pity.
    pub pity_multiplier: u32,
    /// Core chip point totals, by rarity (`data/core_chips.ron`).
    #[serde(default)]
    pub chip_totals: BTreeMap<Rarity, (u8, u8)>,
    /// Each chip archetype's primary and secondary options.
    #[serde(default)]
    pub chip_options: BTreeMap<ArchetypeId, (Vec<ChipStat>, Vec<ChipStat>)>,
    /// The primary and secondary shares, in millionths.
    #[serde(default)]
    pub chip_weights: (u32, u32),
}

/// The pool index of a core chip: chips roll stat points, not perks.
/// A u32, not a usize: the bundle must read the same on wasm32.
const CHIP: u32 = u32::MAX;

/// Every loot table and perk pool, resolved. Serialisable, so the
/// SpacetimeDB module and the web client embed it as a bundle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LootLibrary {
    /// Tables by source.
    pub tables: BTreeMap<LootSourceId, LootTable>,
    pools: Vec<Pools>,
    /// Perk files as written (for docs and the balance tool).
    pub perk_files: Vec<PerkFile>,
    /// Perk names, by id.
    pub perk_names: BTreeMap<PerkId, String>,
    /// Archetype keys, by id.
    pub archetype_keys: BTreeMap<ArchetypeId, String>,
    /// Materials.
    pub materials: Vec<MaterialRef>,
    /// The tier rules.
    pub tiers: TierRules,
}

/// Whether `key` matches a pattern: exact, or a `prefix*` glob.
pub fn glob(pattern: &str, key: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => key.starts_with(prefix),
        None => pattern == key,
    }
}

fn invalid(m: String) -> RulesError {
    RulesError::Invalid(m)
}

impl LootLibrary {
    /// Resolves tables and perk files against the archetype keys and
    /// materials.
    pub fn build(
        tables: Vec<LootTableFile>,
        perk_files: Vec<PerkFile>,
        archetype_keys: Vec<String>,
        materials: Vec<MaterialRef>,
        rules: &MetaRules,
        generic: BTreeMap<Rarity, u32>,
        chips: Option<&crate::chips::CoreChipFile>,
    ) -> Result<Self, RulesError> {
        let is_chip = |k: &str| chips.is_some_and(|c| c.chips.iter().any(|d| d.id == k));
        let mut perk_names = BTreeMap::new();
        let mut pools = vec![];
        let max_cols = rules.perk_columns.values().copied().max().unwrap_or(0) as usize;
        for (i, f) in perk_files.iter().enumerate() {
            if f.version != 1 {
                return Err(invalid(format!("perk file {i}: version {}", f.version)));
            }
            if f.columns.len() < max_cols {
                return Err(invalid(format!(
                    "perk file for {:?} has {} columns; tiers roll up to {max_cols}",
                    f.applies_to,
                    f.columns.len()
                )));
            }
            let mut seen = BTreeSet::new();
            let mut add = |p: &PerkDef| -> Result<PerkId, RulesError> {
                let id = PerkId::of(&p.id);
                if let Some(old) = perk_names.insert(id, p.name.clone())
                    && old != p.name
                {
                    return Err(invalid(format!("perk id {} collides", p.id)));
                }
                Ok(id)
            };
            let stock = add(&f.stock)?;
            let mut columns = vec![];
            for c in &f.columns {
                if c.perks.is_empty() || c.perks.iter().all(|p| p.weight == 0) {
                    return Err(invalid(format!("perk column {} is empty", c.name)));
                }
                let mut perks = vec![];
                for p in &c.perks {
                    if !seen.insert((c.name.clone(), p.id.clone())) {
                        return Err(invalid(format!("perk {} twice in column {}", p.id, c.name)));
                    }
                    perks.push((add(p)?, p.weight));
                }
                columns.push(Column { perks });
            }
            pools.push(Pools { stock, columns });
        }
        let pool_of = |key: &str| {
            perk_files
                .iter()
                .position(|f| f.applies_to.iter().any(|g| glob(g, key)))
        };
        let mut out = BTreeMap::new();
        for t in tables {
            if t.version != 1 {
                return Err(invalid(format!("{}: version {}", t.source, t.version)));
            }
            if (t.entries.is_empty() || t.entries.iter().all(|e| e.weight == 0))
                && t.fixed.is_empty()
            {
                return Err(invalid(format!("{}: no weighted entries", t.source)));
            }
            let mut fixed = vec![];
            for f in &t.fixed {
                let (min, max) = f.amount;
                if min > max {
                    return Err(invalid(format!(
                        "{}: fixed amount ({min}, {max})",
                        t.source
                    )));
                }
                let m = materials
                    .iter()
                    .find(|m| m.key == f.material)
                    .ok_or_else(|| {
                        invalid(format!(
                            "{}: fixed {}: no such material",
                            t.source, f.material
                        ))
                    })?;
                fixed.push((m.id, min, max));
            }
            if t.drops.max < t.drops.base {
                return Err(invalid(format!("{}: max drops below base", t.source)));
            }
            let mut entries = vec![];
            for e in &t.entries {
                let pool = match (&e.amount, &e.rarity) {
                    (Some((min, max)), None) => {
                        let (min, max) = (*min, *max);
                        if min > max {
                            return Err(invalid(format!("{}: amount ({min}, {max})", t.source)));
                        }
                        let ms: Vec<MaterialId> = materials
                            .iter()
                            .filter(|m| e.pool.iter().any(|g| glob(g, &m.key)))
                            .map(|m| m.id)
                            .collect();
                        if ms.is_empty() {
                            return Err(invalid(format!(
                                "{}: material pool {:?} matches nothing",
                                t.source, e.pool
                            )));
                        }
                        Pool::Material {
                            materials: ms,
                            min,
                            max,
                        }
                    }
                    (None, Some(pick)) => {
                        let rarity = match pick {
                            RarityPick::Fixed(r) => BTreeMap::from([(*r, 1)]),
                            RarityPick::Weights(w) => w.clone(),
                            RarityPick::Generic => generic.clone(),
                        };
                        if rarity.values().all(|w| *w == 0) {
                            return Err(invalid(format!("{}: rarity weights are all 0", t.source)));
                        }
                        let mut archetypes = vec![];
                        for k in archetype_keys
                            .iter()
                            .filter(|k| e.pool.iter().any(|g| glob(g, k)))
                        {
                            let p = if is_chip(k) {
                                CHIP
                            } else {
                                pool_of(k).ok_or_else(|| {
                                    invalid(format!("{}: {k} has no perk file", t.source))
                                })? as u32
                            };
                            archetypes.push((ArchetypeId::of(k), p));
                        }
                        if archetypes.is_empty() {
                            return Err(invalid(format!(
                                "{}: item pool {:?} matches nothing",
                                t.source, e.pool
                            )));
                        }
                        let exotic_perk = e.exotic_perk.as_deref().map(PerkId::of);
                        if rarity.get(&Rarity::Exotic).is_some_and(|w| *w > 0)
                            && exotic_perk.is_none()
                        {
                            return Err(invalid(format!(
                                "{}: an Exotic entry needs exotic_perk",
                                t.source
                            )));
                        }
                        if let (Some(k), Some(id)) = (&e.exotic_perk, exotic_perk) {
                            perk_names.entry(id).or_insert_with(|| k.clone());
                        }
                        Pool::Items {
                            archetypes,
                            rarity,
                            exotic_perk,
                        }
                    }
                    _ => {
                        return Err(invalid(format!(
                            "{}: an entry has either rarity or amount",
                            t.source
                        )));
                    }
                };
                entries.push(Entry {
                    weight: e.weight,
                    pool,
                });
            }
            let id = LootSourceId::of(&t.source);
            if out
                .insert(
                    id,
                    LootTable {
                        file: t.clone(),
                        entries,
                        fixed,
                    },
                )
                .is_some()
            {
                return Err(invalid(format!("loot source {} twice", t.source)));
            }
        }
        Ok(Self {
            tables: out,
            pools,
            perk_files,
            perk_names,
            archetype_keys: archetype_keys
                .iter()
                .map(|k| (ArchetypeId::of(k), k.clone()))
                .collect(),
            materials,
            tiers: TierRules {
                columns: rules.perk_columns.clone(),
                generic,
                pity_runs: rules.file.pity_runs,
                pity_multiplier: rules.file.pity_legendary_multiplier,
                chip_totals: chips.map_or(BTreeMap::new(), |c| c.totals.iter().copied().collect()),
                chip_options: chips.map_or(BTreeMap::new(), |c| {
                    c.chips
                        .iter()
                        .map(|d| {
                            (
                                ArchetypeId::of(&d.id),
                                (d.primaries.clone(), d.secondaries.clone()),
                            )
                        })
                        .collect()
                }),
                chip_weights: chips.map_or((0, 0), |c| {
                    (
                        (c.weights.primary as f64 * 1e6).round() as u32,
                        (c.weights.secondary as f64 * 1e6).round() as u32,
                    )
                }),
            },
        })
    }

    /// Loads everything from a data folder: `loot/*.ron`, `perks/*.ron`, the part ids in `parts/*.ron` and
    /// `materials_items.ron`.
    pub fn load(data: &Path, rules: &MetaRules) -> Result<Self, RulesError> {
        let files = |dir: &str| -> Result<Vec<(String, String)>, RulesError> {
            let mut v = vec![];
            for e in std::fs::read_dir(data.join(dir))? {
                let p = e?.path();
                if p.extension().is_some_and(|x| x == "ron") {
                    v.push((
                        p.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                        std::fs::read_to_string(&p)?,
                    ));
                }
            }
            v.sort();
            Ok(v)
        };
        // Readers for files other crates own: only the fields used here.
        #[derive(Deserialize)]
        struct PartId {
            id: String,
        }
        #[derive(Deserialize)]
        struct MatEntry {
            id: String,
            tier: Rarity,
        }
        #[derive(Deserialize)]
        struct MatFile {
            materials: Vec<MatEntry>,
        }
        let mut tables = vec![];
        for (name, text) in files("loot")?.iter() {
            tables.push(ron::from_str(text).map_err(|e| invalid(format!("loot/{name}: {e}")))?);
        }
        let mut perks = vec![];
        for (name, text) in files("perks")? {
            perks.push(ron::from_str(&text).map_err(|e| invalid(format!("perks/{name}: {e}")))?);
        }
        let mut keys = vec![];
        for (name, text) in files("parts")? {
            let p: PartId =
                ron::from_str(&text).map_err(|e| invalid(format!("parts/{name}: {e}")))?;
            keys.push(p.id);
        }
        let chips = crate::chips::CoreChipFile::parse(&std::fs::read_to_string(
            data.join("core_chips.ron"),
        )?)
        .map_err(invalid)?;
        keys.extend(chips.chips.iter().map(|c| c.id.clone()));
        keys.sort();
        let mats: MatFile =
            ron::from_str(&std::fs::read_to_string(data.join("materials_items.ron"))?)
                .map_err(|e| invalid(format!("materials_items.ron: {e}")))?;
        let materials = mats
            .materials
            .into_iter()
            .map(|m| MaterialRef {
                id: MaterialId::of(&m.id),
                key: m.id,
                tier: m.tier,
            })
            .collect();
        let rarity: crate::rules::RarityFile =
            ron::from_str(&std::fs::read_to_string(data.join("rarity.ron"))?)
                .map_err(|e| invalid(format!("rarity.ron: {e}")))?;
        let generic = rarity
            .tiers
            .iter()
            .map(|t| (t.tier, t.generic_drop_weight))
            .collect();
        Self::build(tables, perks, keys, materials, rules, generic, Some(&chips))
    }

    /// The table for a source.
    pub fn table(&self, source: &str) -> Option<&LootTable> {
        self.tables.get(&LootSourceId::of(source))
    }

    /// The exact chance that one drop from a table is an item of each tier,
    /// or a material, with or without pity:
    /// `P(r) = Σ_e (w_e / W) · (v_e,r / V_e)`.
    pub fn odds(&self, table: &LootTable, pity: bool) -> BTreeMap<Option<Rarity>, f64> {
        let total: f64 = table.entries.iter().map(|e| e.weight as f64).sum();
        let mut out = BTreeMap::new();
        for e in &table.entries {
            let we = e.weight as f64 / total;
            match &e.pool {
                Pool::Material { .. } => *out.entry(None).or_default() += we,
                Pool::Items { rarity, .. } => {
                    let w = self.weights(rarity, pity);
                    let v: f64 = w.values().map(|x| *x as f64).sum();
                    for (r, x) in w {
                        *out.entry(Some(r)).or_default() += we * x as f64 / v;
                    }
                }
            }
        }
        out
    }

    fn weights(&self, rarity: &BTreeMap<Rarity, u32>, pity: bool) -> BTreeMap<Rarity, u32> {
        let mut w = rarity.clone();
        if pity && let Some(l) = w.get_mut(&Rarity::Legendary) {
            *l *= self.tiers.pity_multiplier;
        }
        w
    }

    /// The perk options a column offers for an archetype.
    pub fn column_perks(&self, archetype: ArchetypeId, column: usize) -> Vec<PerkId> {
        let key = self.archetype_keys.get(&archetype);
        let Some(p) = key.and_then(|k| {
            self.perk_files
                .iter()
                .position(|f| f.applies_to.iter().any(|g| glob(g, k)))
        }) else {
            return vec![];
        };
        self.pools[p]
            .columns
            .get(column)
            .map_or(vec![], |c| c.perks.iter().map(|x| x.0).collect())
    }

    /// A chip's stat points: a total uniform in the tier's range, spread one
    /// point at a time over the six stats.
    /// A chip's stat points: a total uniform in the tier's range; a
    /// primary and a secondary picked from the slot's options; then each
    /// point goes to the primary, the secondary or one of the other four by
    /// the weights.
    fn roll_chip(
        &self,
        rng: &mut Pcg64Mcg,
        r: Rarity,
        archetype: ArchetypeId,
    ) -> Vec<(ChipStat, u8)> {
        let (lo, hi) = self.tiers.chip_totals.get(&r).copied().unwrap_or((0, 0));
        let total = uniform(rng, lo as u32, hi as u32);
        let (prims, secs) = self
            .tiers
            .chip_options
            .get(&archetype)
            .cloned()
            .unwrap_or_default();
        let primary = prims
            .get(uniform(rng, 0, prims.len().max(1) as u32 - 1) as usize)
            .copied();
        let secondary = secs
            .get(uniform(rng, 0, secs.len().max(1) as u32 - 1) as usize)
            .copied();
        let (wp, ws) = self.tiers.chip_weights;
        let rest: Vec<ChipStat> = ChipStat::ALL
            .iter()
            .copied()
            .filter(|s| Some(*s) != primary && Some(*s) != secondary)
            .collect();
        let mut pts = [0u8; 6];
        let idx = |s: ChipStat| ChipStat::ALL.iter().position(|x| *x == s).unwrap_or(0);
        for _ in 0..total {
            let x = uniform(rng, 0, 999_999);
            let s = match (primary, secondary) {
                (Some(p), _) if x < wp => p,
                (_, Some(q)) if x < wp + ws => q,
                _ => rest[uniform(rng, 0, rest.len().max(1) as u32 - 1) as usize],
            };
            pts[idx(s)] += 1;
        }
        ChipStat::ALL
            .iter()
            .zip(pts)
            .filter(|(_, p)| *p > 0)
            .map(|(s, p)| (*s, p))
            .collect()
    }

    fn roll_perks(
        &self,
        rng: &mut Pcg64Mcg,
        pool: u32,
        rarity: Rarity,
        double: bool,
        exotic: Option<PerkId>,
    ) -> Vec<PerkSlotRoll> {
        let pools = &self.pools[pool as usize];
        if rarity == Rarity::Common {
            return vec![PerkSlotRoll {
                column: 0,
                options: SmallVec::from_slice(&[pools.stock]),
                selected: 0,
            }];
        }
        let n = self.tiers.columns.get(&rarity).copied().unwrap_or(0) as usize;
        let per = if double && rarity == Rarity::Legendary {
            2
        } else {
            1
        };
        // A perk appears once per item, across all its columns.
        let mut used: BTreeSet<PerkId> = BTreeSet::new();
        let mut out = vec![];
        for (c, col) in pools.columns.iter().take(n).enumerate() {
            let mut options: SmallVec<[PerkId; 2]> = SmallVec::new();
            for _ in 0..per {
                let free: Vec<(PerkId, u32)> = col
                    .perks
                    .iter()
                    .copied()
                    .filter(|(p, w)| *w > 0 && !used.contains(p))
                    .collect();
                if let Some(p) = pick(rng, &free) {
                    used.insert(p);
                    options.push(p);
                }
            }
            if !options.is_empty() {
                out.push(PerkSlotRoll {
                    column: c as u8,
                    options,
                    selected: 0,
                });
            }
        }
        if let (Rarity::Exotic, Some(e)) = (rarity, exotic) {
            out.push(PerkSlotRoll {
                column: out.len() as u8,
                options: SmallVec::from_slice(&[e]),
                selected: 0,
            });
        }
        out
    }
}

/// A weighted pick, unbiased up to 2^-64.
fn pick<T: Copy>(rng: &mut Pcg64Mcg, items: &[(T, u32)]) -> Option<T> {
    let total: u64 = items.iter().map(|x| x.1 as u64).sum();
    if total == 0 {
        return None;
    }
    let mut x = ((rng.next_u64() as u128 * total as u128) >> 64) as u64;
    for &(t, w) in items {
        if x < w as u64 {
            return Some(t);
        }
        x -= w as u64;
    }
    None
}

fn uniform(rng: &mut Pcg64Mcg, min: u32, max: u32) -> u32 {
    let span = (max - min) as u64 + 1;
    min + ((rng.next_u64() as u128 * span as u128) >> 64) as u32
}

impl LootRoller for LootLibrary {
    fn roll(&self, req: &RollRequest) -> Vec<Drop> {
        let Some(table) = self.tables.get(&req.source) else {
            return vec![];
        };
        let mut rng = Pcg64Mcg::seed_from_u64(req.seed);
        let n = table.file.drops.count(req.contribution);
        let pity = req.pity_runs >= self.tiers.pity_runs;
        let origin = req
            .origin
            .or(table.file.origin.as_deref().map(OriginId::of));
        let entries: Vec<(usize, u32)> = table
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (i, e.weight))
            .collect();
        let mut out = vec![];
        // The fixed lines first, every roll.
        for &(id, min, max) in &table.fixed {
            let amount = uniform(&mut rng, min, max);
            if amount > 0 {
                out.push(Drop::Material { id, amount });
            }
        }
        for _ in 0..n {
            let Some(i) = pick(&mut rng, &entries) else {
                break;
            };
            match &table.entries[i].pool {
                Pool::Material {
                    materials,
                    min,
                    max,
                } => {
                    let m = materials[uniform(&mut rng, 0, materials.len() as u32 - 1) as usize];
                    let amount = uniform(&mut rng, *min, *max);
                    if amount > 0 {
                        out.push(Drop::Material { id: m, amount });
                    }
                }
                Pool::Items {
                    archetypes,
                    rarity,
                    exotic_perk,
                } => {
                    let w: Vec<(Rarity, u32)> = self.weights(rarity, pity).into_iter().collect();
                    // Solo claims cap the tier: a higher roll is lowered.
                    let Some(r) = pick(&mut rng, &w).map(|r| r.min(req.max_rarity)) else {
                        continue;
                    };
                    let (archetype, pool) =
                        archetypes[uniform(&mut rng, 0, archetypes.len() as u32 - 1) as usize];
                    let (perks, chip_stats) = if pool == CHIP {
                        let perks = match (r, exotic_perk) {
                            (Rarity::Exotic, Some(e)) => vec![PerkSlotRoll {
                                column: 0,
                                options: SmallVec::from_slice(&[*e]),
                                selected: 0,
                            }],
                            _ => vec![],
                        };
                        (perks, self.roll_chip(&mut rng, r, archetype))
                    } else {
                        (
                            self.roll_perks(
                                &mut rng,
                                pool,
                                r,
                                table.file.legendary_double_options,
                                *exotic_perk,
                            ),
                            vec![],
                        )
                    };
                    out.push(Drop::Item {
                        archetype,
                        rarity: r,
                        perks,
                        origin,
                        chip_stats,
                    });
                }
            }
        }
        out
    }
}
