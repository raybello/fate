//! The store's content, built from the repository's data (FATE-45): the
//! catalog (archetypes from `data/parts` with their Common recipe costs from
//! `data/recipes`, vehicle classes and stock parts from `data/vehicles`,
//! materials from `data/materials_items.ron`) and the loot library.
//! `fate-tools docs-gen` writes it as the bundle the SpacetimeDB module
//! embeds; native stores load it directly.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::craft::Recipe;
use crate::loot::LootLibrary;
use crate::rules::{
    ArchetypeDef, Catalog, DebrisDef, ItemKind, MetaRules, PartKindName, RulesError,
    VehicleClassDef,
};
use crate::*;

/// Everything a store resolves against.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Content {
    /// Archetypes, vehicles, materials and projects.
    pub catalog: Catalog,
    /// Loot tables and perk pools.
    pub loot: LootLibrary,
    /// Every recipe, by id (refining recipes included).
    pub recipes: BTreeMap<String, Recipe>,
}

// Readers for files other crates own: only the fields used here.
#[derive(Deserialize)]
struct PartFile {
    id: String,
    kind: PartKindName,
    /// kg; a frame's craft cost is its scrap bill times this (FATE-46).
    #[serde(default)]
    mass: f32,
}

/// The part of `data/damage.ron` the store reads: each part kind's material
/// bill, g per kg (FATE-46: a frame's craft cost).
#[derive(Deserialize)]
struct DamageBills {
    bills: BTreeMap<PartKindName, Vec<(String, f32)>>,
}

/// A prop file (`data/props`, fate-game's): its chunks' kinds and masses.
#[derive(Deserialize)]
struct PropFile {
    id: String,
    chunks: Vec<PropChunkFile>,
}

#[derive(Deserialize)]
struct PropChunkFile {
    node: String,
    mass: f32,
    kind: PartKindName,
}

#[derive(Deserialize)]
struct Mount {
    anchor: String,
    part: String,
}

#[derive(Deserialize)]
struct WeaponMount {
    anchor: String,
    size: WeaponSize,
}

#[derive(Deserialize, Debug, Clone, Copy)]
enum WeaponSize {
    Light,
    Medium,
    Heavy,
}

#[derive(Deserialize)]
struct VehicleFile {
    id: String,
    frame: String,
    mounts: Vec<Mount>,
    #[serde(default)]
    weapon_mounts: Vec<WeaponMount>,
}

/// One project in `data/settlements/projects.ron` (FATE-52's file).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectEntry {
    key: String,
    settlement: String,
    /// Units of each material; the loader converts with `unit_g`.
    needs_units: Vec<(String, u64)>,
    unlocks: Vec<Utility>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectsFile {
    version: u32,
    projects: Vec<ProjectEntry>,
}

#[derive(Deserialize)]
struct MatEntry {
    id: String,
    tier: Rarity,
    unit_g: u32,
}

#[derive(Deserialize)]
struct MatFile {
    materials: Vec<MatEntry>,
}

/// A weapon mount's slot: the anchor plus `#weapon`, since the mount part
/// itself sits at the same anchor.
pub fn weapon_slot(anchor: &str) -> MountSlot {
    MountSlot::of(&format!("{anchor}#weapon"))
}

/// The slot kind of a weapon mount of a size (`"Weapon.Heavy"`).
fn weapon_kind(size: WeaponSize) -> SlotKind {
    SlotKind::of(&format!("Weapon.{size:?}"))
}

fn invalid(m: String) -> RulesError {
    RulesError::Invalid(m)
}

fn ron_files(dir: &Path) -> Result<Vec<(String, String)>, RulesError> {
    let mut v = vec![];
    for e in std::fs::read_dir(dir)? {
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
}

/// What a client's solo store is built from, pre-parsed: the rules, the
/// catalog and the loot library (FATE-136). A game build script encodes it
/// from the RON files and the client decodes it, so the web build carries
/// no RON parser for them.
pub type SoloBundle = (MetaRules, Catalog, LootLibrary);

/// Encodes a [`SoloBundle`].
pub fn encode_solo_bundle(rules: &MetaRules, content: &Content) -> Vec<u8> {
    crate::wire::encode(&(rules, &content.catalog, &content.loot))
}

/// Decodes a [`SoloBundle`]. Not generic, so the decoder is built once, in
/// this crate (sized for the web build).
pub fn decode_solo_bundle(bytes: &[u8]) -> Result<SoloBundle, MetaError> {
    crate::wire::decode(bytes)
}

impl Content {
    /// Builds everything from a data folder.
    pub fn load(data: &Path, rules: &MetaRules) -> Result<Self, RulesError> {
        let mut catalog = Catalog::default();
        let mats: MatFile =
            ron::from_str(&std::fs::read_to_string(data.join("materials_items.ron"))?)
                .map_err(|e| invalid(format!("materials_items.ron: {e}")))?;
        for m in &mats.materials {
            catalog.add_material_g(&m.id, m.tier, m.unit_g);
        }
        let mut recipes = BTreeMap::new();
        for (name, text) in ron_files(&data.join("recipes"))? {
            let r = Recipe::parse(&text, |m| {
                catalog.materials.contains_key(&MaterialId::of(m))
            })
            .map_err(|e| invalid(format!("recipes/{name}: {e}")))?;
            recipes.insert(r.id.clone(), r);
        }
        let tier_material: BTreeMap<Rarity, MaterialId> = rules
            .file
            .tier_materials
            .iter()
            .map(|(r, k)| (*r, MaterialId::of(k)))
            .collect();
        for m in tier_material.values() {
            if !catalog.materials.contains_key(m) {
                return Err(invalid(format!(
                    "meta.ron tier_materials names an unknown material {m:?}"
                )));
            }
        }
        let tunable: Vec<StatId> = (0..rules.file.tunable_stats.len() as u8)
            .map(StatId)
            .collect();
        let bills: DamageBills = ron::from_str(&std::fs::read_to_string(data.join("damage.ron"))?)
            .map_err(|e| invalid(format!("damage.ron: {e}")))?;
        let scrap = rules.file.scrap_material.clone();
        // FATE-46: frames have no recipe; a frame's craft cost is its
        // scrap-material bill from data/damage.ron times its mass.
        let frame_cost = |mass: f32| -> Vec<(MaterialId, u32)> {
            bills
                .bills
                .get(&PartKindName::Frame)
                .into_iter()
                .flatten()
                .filter(|(m, _)| *m == scrap)
                .map(|(m, g_per_kg)| (MaterialId::of(m), (g_per_kg * mass).round() as u32))
                .filter(|(_, g)| *g > 0)
                .collect()
        };
        // FATE-31's material bills by part kind (grams per kg), for the
        // repair bill of a part with no recipe (FATE-136). fate-game owns
        // the file; this reader takes only the bills.
        #[derive(Deserialize)]
        struct DamageFile {
            bills: BTreeMap<PartKindName, Vec<(String, f32)>>,
        }
        let damage: DamageFile = ron::from_str(&std::fs::read_to_string(data.join("damage.ron"))?)
            .map_err(|e| invalid(format!("damage.ron: {e}")))?;
        let bill = |kind: PartKindName, mass: f32| -> Vec<(MaterialId, u32)> {
            damage.bills.get(&kind).map_or(vec![], |b| {
                b.iter()
                    .map(|(m, g_per_kg)| (MaterialId::of(m), (g_per_kg * mass).round() as u32))
                    .filter(|(_, g)| *g > 0)
                    .collect()
            })
        };
        let mut kinds: BTreeMap<String, PartKindName> = BTreeMap::new();
        let mut parts: Vec<(String, PartKindName, f32)> = vec![];
        for (name, text) in ron_files(&data.join("parts"))? {
            let p: PartFile =
                ron::from_str(&text).map_err(|e| invalid(format!("parts/{name}: {e}")))?;
            let common = recipes
                .values()
                .find(|r| r.output == p.id && r.rarity == Rarity::Common);
            catalog.add_archetype(ArchetypeDef {
                key: p.id.clone(),
                kind: if p.kind == PartKindName::Frame {
                    ItemKind::Frame
                } else {
                    ItemKind::Part
                },
                slot: (p.kind != PartKindName::Frame).then(|| p.kind.slot()),
                base_cost: match common {
                    Some(r) => r
                        .inputs
                        .iter()
                        .map(|(m, g)| (MaterialId::of(m), *g))
                        .collect(),
                    None if p.kind == PartKindName::Frame => frame_cost(p.mass),
                    None => vec![],
                },
                craft_count: common.map_or(1, |r| r.count),
                common_needs_pattern: common.is_none_or(|r| r.requires_pattern),
                tier_material: tier_material.clone(),
                tunable: tunable.clone(),
                chip_slot: None,
                repair_bill: if common.is_none() && p.kind != PartKindName::Frame {
                    bill(p.kind, p.mass)
                } else {
                    vec![]
                },
            })?;
            if p.kind != PartKindName::Frame {
                parts.push((p.id.clone(), p.kind, p.mass));
            }
            kinds.insert(p.id, p.kind);
        }
        // FATE-136: the world objects whose debris can be claimed, priced
        // from FATE-31's bills: every prop chunk and every part a vehicle
        // can shed (a frame is never shed).
        let set_piece_kg = rules.economy.debris_set_piece_kg;
        let mut debris = vec![];
        for (name, text) in ron_files(&data.join("props"))? {
            let p: PropFile =
                ron::from_str(&text).map_err(|e| invalid(format!("props/{name}: {e}")))?;
            for c in p.chunks {
                debris.push((
                    format!("{}/{}", p.id, c.node),
                    DebrisClass::Prop,
                    c.kind,
                    c.mass,
                ));
            }
        }
        for (id, kind, mass) in parts {
            debris.push((id, DebrisClass::VehiclePart, kind, mass));
        }
        for (key, class, kind, mass) in debris {
            let id = DebrisId::of(&key);
            if let Some(old) = catalog.debris.get(&id) {
                return Err(invalid(format!(
                    "debris ids of {} and {key} collide",
                    old.key
                )));
            }
            catalog.debris.insert(
                id,
                DebrisDef {
                    key,
                    class,
                    mass_kg: mass,
                    bill: bill(kind, mass),
                    set_piece: set_piece_kg > 0.0 && mass >= set_piece_kg,
                },
            );
        }
        for (name, text) in ron_files(&data.join("vehicles"))? {
            let v: VehicleFile =
                ron::from_str(&text).map_err(|e| invalid(format!("vehicles/{name}: {e}")))?;
            if !kinds.contains_key(&v.frame) {
                return Err(invalid(format!("{}: unknown frame {}", v.id, v.frame)));
            }
            let mut slots = vec![];
            let mut stock = vec![];
            for m in &v.mounts {
                let k = kinds
                    .get(&m.part)
                    .ok_or_else(|| invalid(format!("{}: unknown part {}", v.id, m.part)))?;
                slots.push((MountSlot::of(&m.anchor), k.slot()));
                stock.push((MountSlot::of(&m.anchor), ArchetypeId::of(&m.part)));
            }
            for w in &v.weapon_mounts {
                slots.push((weapon_slot(&w.anchor), weapon_kind(w.size)));
            }
            catalog.add_vehicle(VehicleClassDef {
                key: v.id,
                frame: ArchetypeId::of(&v.frame),
                slots,
                stock,
            })?;
        }
        for r in recipes.values() {
            let out = MaterialId::of(&r.output);
            if catalog.materials.contains_key(&out) {
                catalog.refining.insert(
                    r.id.clone(),
                    crate::rules::RefineDef {
                        station: r.station.utility(),
                        inputs: r
                            .inputs
                            .iter()
                            .map(|(m, g)| (MaterialId::of(m), *g))
                            .collect(),
                        output: out,
                        count: r.count,
                    },
                );
            }
            let known = catalog.archetypes.contains_key(&ArchetypeId::of(&r.output))
                || catalog.materials.contains_key(&MaterialId::of(&r.output));
            // The winch is data only (06b §15): there is no winch part yet.
            if !known && !r.output.starts_with("winch.") {
                return Err(invalid(format!(
                    "{}: output {} is neither a part nor a material",
                    r.id, r.output
                )));
            }
        }
        let projects = data.join("settlements/projects.ron");
        if projects.exists() {
            let f: ProjectsFile = ron::from_str(&std::fs::read_to_string(&projects)?)
                .map_err(|e| invalid(format!("settlements/projects.ron: {e}")))?;
            if f.version != 1 {
                return Err(invalid(format!(
                    "settlements/projects.ron: version {}",
                    f.version
                )));
            }
            for p in f.projects {
                let mut needs = vec![];
                for (m, n) in &p.needs_units {
                    let id = MaterialId::of(m);
                    if !catalog.materials.contains_key(&id) || *n == 0 {
                        return Err(invalid(format!("project {}: bad need {m} {n}", p.key)));
                    }
                    needs.push((id, n * catalog.unit_g(id) as u64));
                }
                catalog.add_project(crate::rules::ProjectDef {
                    key: p.key,
                    settlement: p.settlement,
                    needs,
                    unlocks: p.unlocks,
                });
            }
        }
        // Core chips: drop-only items for the account's four slots (FATE-51).
        let chips = crate::chips::CoreChipFile::parse(&std::fs::read_to_string(
            data.join("core_chips.ron"),
        )?)
        .map_err(invalid)?;
        for c in &chips.chips {
            catalog.add_archetype(ArchetypeDef {
                key: c.id.clone(),
                kind: ItemKind::Chip,
                slot: None,
                base_cost: vec![],
                craft_count: 1,
                common_needs_pattern: true,
                tier_material: tier_material.clone(),
                tunable: vec![],
                chip_slot: Some(c.slot),
                repair_bill: vec![],
            })?;
        }
        // Lineages: the store only needs which can be chosen.
        #[derive(Deserialize)]
        struct LineageHead {
            id: String,
            selectable: bool,
        }
        for (name, text) in ron_files(&data.join("lineages"))? {
            let l: LineageHead =
                ron::from_str(&text).map_err(|e| invalid(format!("lineages/{name}: {e}")))?;
            catalog.lineages.insert(LineageId::of(&l.id), l.selectable);
        }
        catalog.check(rules)?;
        let loot = LootLibrary::load(data, rules)?;
        catalog.sources = loot
            .tables
            .iter()
            .map(|(id, t)| (*id, t.file.source.clone()))
            .collect();
        Ok(Self {
            catalog,
            loot,
            recipes,
        })
    }
}
