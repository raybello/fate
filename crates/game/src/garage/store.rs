//! The garage through the store (FATE-136): a [`GarageStore`] whose
//! source of truth is a `fate_meta::MetaStore`, the player's solo store.
//!
//! [`StoreGarage`] turns each [`GarageOp`] into the store call it was shaped
//! after (FATE-43: `equip`, `unequip`, `rename_vehicle`, `assemble`,
//! `break_down`, `select_vehicle`, `release_vehicle`), then rebuilds the
//! [`Garage`] and the [`Inventory`] from the store's views ([`project`]). The
//! roster, the pad and the sim keep reading those types; they are a
//! projection of the store, never written on their own.
//!
//! The ids are the store's: a [`GarageVehicle`]'s id is its `VehicleId`, an
//! item's `instance_id` its `ItemId`. A mount anchor is the store's
//! `MountSlot::of(anchor)`, and a weapon on a weapon mount is at
//! `fate_meta::content::weapon_slot(anchor)` (the mount part keeps the
//! anchor's own slot). Condition is per mille in the store, 0 to 1 here.
//!
//! [`solo_import`] turns a pre-store save's garage and inventory into the
//! store's one-time import (`fate_meta::SoloImport`).
//!
//! [`StoreMode`] says whether the garage goes through the store. It is off
//! until the inventory's other writers (pickups, hauling, the workbench)
//! go through it too: until then a refresh would undo their changes.

use std::collections::BTreeMap;

use bevy_ecs::prelude::Resource;
use fate_meta::content::weapon_slot;
use fate_meta::loot::LootLibrary;
use fate_meta::wire::{Call, Reply};
use fate_meta::{
    AccountView, ArchetypeId, Catalog, ImportItem, ImportVehicle, ItemKind, ItemSource, ItemView,
    MaterialId, MetaError, MountSlot, PerkId, PerkSlotRoll, RequestId, SoloImport, VehicleClass,
    VehicleView,
};
use fate_sim::vehicle::VehicleDef;

use super::fitting::Loadout;
use super::roster::{
    self, BreakdownReceipt, Choice, Context, Garage, GarageError, GarageOp, GarageStore,
    GarageVehicle, Receipt, Selected, VehicleState,
};
use crate::items::{Inventory, ItemInstance, PerkRoll, item_flags};

/// Whether the garage goes through the store. Off by default.
#[derive(Resource, Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct StoreMode(pub bool);

/// The save's garage and inventory went into the solo store (the one-time
/// import ran): `SaveFile::meta_imported`, carried by the save.
#[derive(Resource, Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MetaImported(pub bool);

/// A store the client calls directly, outside the sim (the in-memory solo
/// store answers at once).
pub trait MetaCall {
    /// A new request id.
    fn next_req(&mut self) -> RequestId;
    /// Runs `call` as the player.
    fn call(&mut self, call: Call) -> Result<Reply, MetaError>;
}

/// The data keys behind the store's ids.
#[derive(Clone, Debug, Default)]
pub struct Keys {
    archetypes: BTreeMap<ArchetypeId, String>,
    materials: BTreeMap<MaterialId, String>,
    perks: BTreeMap<PerkId, String>,
    classes: BTreeMap<VehicleClass, String>,
    weapons: std::collections::BTreeSet<ArchetypeId>,
}

impl Keys {
    /// The keys of a catalog and its loot library.
    pub fn new(catalog: &Catalog, loot: &LootLibrary) -> Self {
        let mut perks = BTreeMap::new();
        for f in &loot.perk_files {
            for p in std::iter::once(&f.stock).chain(f.columns.iter().flat_map(|c| &c.perks)) {
                perks.insert(PerkId::of(&p.id), p.id.clone());
            }
        }
        // Exotic perks are only named in the loot tables.
        for (id, name) in &loot.perk_names {
            perks.entry(*id).or_insert_with(|| name.clone());
        }
        Self {
            archetypes: catalog
                .archetypes
                .iter()
                .map(|(id, a)| (*id, a.key.clone()))
                .collect(),
            materials: catalog
                .materials
                .iter()
                .map(|(id, m)| (*id, m.key.clone()))
                .collect(),
            perks,
            classes: catalog
                .vehicles
                .iter()
                .map(|(id, v)| (*id, v.key.clone()))
                .collect(),
            weapons: catalog
                .archetypes
                .iter()
                .filter(|(_, a)| a.kind == ItemKind::Weapon)
                .map(|(id, _)| *id)
                .collect(),
        }
    }

    /// The keys of the embedded solo data (built once).
    pub fn solo() -> &'static Self {
        static KEYS: std::sync::OnceLock<Keys> = std::sync::OnceLock::new();
        KEYS.get_or_init(|| {
            let (_, catalog, _) = crate::meta_bridge::solo_parts();
            Self::new(&catalog, &crate::meta_bridge::solo_library())
        })
    }

    /// The data key of material `id` (`material#<id>` when unknown).
    pub fn material_key(&self, id: MaterialId) -> String {
        self.materials
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("material#{}", id.0))
    }

    /// The data key of perk `id`, if known.
    pub fn perk_key(&self, id: PerkId) -> Option<String> {
        self.perks.get(&id).cloned()
    }

    /// The data key of vehicle class `id`, if known.
    pub fn class_key(&self, id: VehicleClass) -> Option<&str> {
        self.classes.get(&id).map(String::as_str)
    }

    /// The data key of item archetype `id`, if known.
    pub fn archetype_key(&self, id: ArchetypeId) -> Option<&str> {
        self.archetypes.get(&id).map(String::as_str)
    }

    /// Whether the store knows material `key`.
    pub fn knows_material(&self, key: &str) -> bool {
        self.materials.contains_key(&MaterialId::of(key))
    }

    fn is_weapon(&self, archetype: &str) -> bool {
        self.weapons.contains(&ArchetypeId::of(archetype))
    }
}

/// The store slot of the item `archetype` at `anchor`.
pub fn slot_of(keys: &Keys, anchor: &str, archetype: &str) -> MountSlot {
    if keys.is_weapon(archetype) {
        weapon_slot(anchor)
    } else {
        MountSlot::of(anchor)
    }
}

/// Every anchor of `base` by its store slots: the mount's own slot, and
/// the weapon slot of each weapon mount.
fn anchors(base: &VehicleDef) -> BTreeMap<MountSlot, (String, bool)> {
    let mut out = BTreeMap::new();
    for m in &base.mounts {
        out.insert(MountSlot::of(&m.anchor), (m.anchor.clone(), false));
    }
    for w in &base.weapon_mounts {
        out.entry(MountSlot::of(&w.anchor))
            .or_insert((w.anchor.clone(), false));
        out.insert(weapon_slot(&w.anchor), (w.anchor.clone(), true));
    }
    out
}

/// The store's bill for repairing `item` to full condition, as material
/// keys and grams (FATE-98): [`fate_meta::craft::repair_bill`] on the
/// embedded solo rules and catalog. The garage card shows it before
/// [`StoreGarage::repair`] charges it, with the same lock
/// ([`MetaError::Locked`] for an archetype the store cannot repair).
pub fn repair_bill(item: &ItemInstance) -> Result<Vec<(String, u32)>, MetaError> {
    let (rules, catalog, _) = crate::meta_bridge::solo_parts();
    let def = catalog
        .archetypes
        .get(&ArchetypeId::of(&item.archetype))
        .ok_or(MetaError::NotFound)?;
    let keys = Keys::solo();
    let bill =
        fate_meta::craft::repair_bill(&catalog, &rules, def, item.rarity, per_mille(item.health))?;
    Ok(bill
        .into_iter()
        .map(|(m, g)| (keys.material_key(m), g))
        .collect())
}

fn per_mille(health: f32) -> u16 {
    (health.clamp(0.0, 1.0) * 1000.0).round() as u16
}

fn import_item(i: &ItemInstance) -> ImportItem {
    ImportItem {
        archetype: ArchetypeId::of(&i.archetype),
        rarity: i.rarity,
        perks: i
            .perks
            .iter()
            .map(|p| PerkSlotRoll {
                column: p.column,
                options: vec![PerkId::of(&p.perk_id)].into(),
                selected: 0,
            })
            .collect(),
        condition: per_mille(i.health),
    }
}

/// A pre-store save's garage and inventory as the store's one-time import.
/// Cargo items stay out (they are not store items), and each material is
/// cut to `cap_g` grams. A weapon on a weapon mount also brings the
/// mount's stock part, which the store keeps in its own slot.
pub fn solo_import(keys: &Keys, garage: &Garage, inventory: &Inventory, cap_g: u32) -> SoloImport {
    let vehicles = garage
        .vehicles
        .iter()
        .map(|v| {
            let base = v.base().ok();
            let mut fitted: Vec<(MountSlot, ImportItem)> = v
                .loadout
                .fitted
                .iter()
                .map(|(a, i)| (slot_of(keys, a, &i.archetype), import_item(i)))
                .collect();
            if let Some(base) = &base {
                for (a, i) in &v.loadout.fitted {
                    if keys.is_weapon(&i.archetype)
                        && let Some(m) = base.mounts.iter().find(|m| &m.anchor == a)
                    {
                        fitted.push((
                            MountSlot::of(a),
                            import_item(&super::fitting::stock_item(&m.part)),
                        ));
                    }
                }
            }
            ImportVehicle {
                class: VehicleClass::of(&v.loadout.vehicle),
                name: v.name.clone(),
                state: match v.state {
                    VehicleState::Ok => fate_meta::VehicleState::Ok,
                    VehicleState::Wrecked => fate_meta::VehicleState::Wrecked,
                    VehicleState::BrokenDown => fate_meta::VehicleState::BrokenDown,
                },
                wreck_damage: v
                    .wreck_damage
                    .iter()
                    .filter_map(|(a, d)| {
                        let i = v.loadout.fitted.get(a)?;
                        Some((slot_of(keys, a, &i.archetype), *d))
                    })
                    .collect(),
                fitted,
            }
        })
        .collect();
    SoloImport {
        vehicles,
        items: inventory
            .items
            .iter()
            .filter(|i| i.flags & item_flags::CARGO == 0)
            .map(import_item)
            .collect(),
        materials: inventory
            .materials
            .iter()
            .filter(|(_, g)| **g > 0)
            .map(|(k, g)| (MaterialId::of(k), u64::from((*g).min(cap_g))))
            .collect(),
    }
}

fn item(keys: &Keys, v: &ItemView, flags: u32) -> ItemInstance {
    let source = if v.source == ItemSource::Craft {
        item_flags::CRAFTED
    } else {
        0
    };
    ItemInstance {
        instance_id: v.id,
        archetype: keys
            .archetypes
            .get(&v.archetype)
            .cloned()
            .unwrap_or_else(|| format!("archetype#{}", v.archetype.0)),
        rarity: v.rarity,
        perks: v
            .perks
            .iter()
            .filter_map(|p| {
                let id = p.options.get(p.selected as usize)?;
                Some(PerkRoll {
                    column: p.column,
                    perk_id: keys.perks.get(id).cloned()?,
                })
            })
            .collect(),
        health: f32::from(v.condition.min(1000)) / 1000.0,
        flags: flags | source,
    }
}

/// What a projection adds that the store has not seen yet (FATE-136 part
/// 3a, `crate::inventory_store::local`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Local {
    /// Grams credited locally and not claimed yet, by material.
    pub pending: BTreeMap<String, u32>,
    /// Crafted items still waiting for their delivery tick.
    pub hidden: std::collections::BTreeSet<u64>,
}

/// The store's views as the game's types.
#[derive(Clone, Debug, PartialEq)]
pub struct Projection {
    /// The garage (without the loaner).
    pub garage: Garage,
    /// The inventory: unfitted items and the materials.
    pub inventory: Inventory,
    /// The loaner's store id, while it is offered.
    pub loaner: Option<u64>,
}

/// Gives the save's garage vehicles the ids the import gave them
/// (`receipt.vehicles`, in the save's order), dropping those it left out,
/// so what the save keeps per vehicle (the cell's charge) finds its
/// vehicle in the projection.
///
/// A repeat import (`imported: false`, after a crash before the save was
/// marked) changes nothing here: the save's ids are then unknown, and its
/// vehicles' charge is lost (they load full).
pub fn renumber(garage: &mut Garage, receipt: &fate_meta::ImportReceipt) {
    if !receipt.imported {
        return;
    }
    let ids = &receipt.vehicles;
    let mut k = 0;
    garage.vehicles.retain_mut(|v| {
        let id = ids.get(k).copied().flatten();
        k += 1;
        if let Some(id) = id {
            v.id = id;
        }
        id.is_some()
    });
    garage.locked = None;
}

/// One store vehicle's loadout: its class's content vehicle and each
/// fitted item at its mount, a weapon in place of the mount part
/// (FATE-60: the online vehicle picker's cards).
pub fn vehicle_loadout(
    keys: &Keys,
    by_id: &BTreeMap<u64, &ItemView>,
    v: &VehicleView,
) -> Result<Loadout, GarageError> {
    let key = keys
        .classes
        .get(&v.class)
        .ok_or_else(|| GarageError::Store(format!("unknown vehicle class {}", v.class.0)))?;
    let base = crate::content::vehicle(key).map_err(|e| GarageError::Unknown(e.to_string()))?;
    let slots = anchors(&base);
    let mut fitted = BTreeMap::new();
    let mut weapons = BTreeMap::new();
    for (slot, id) in &v.fitted {
        let (Some((anchor, weapon)), Some(view)) = (slots.get(slot), by_id.get(id)) else {
            continue;
        };
        let it = item(keys, view, item_flags::EQUIPPED);
        if *weapon {
            weapons.insert(anchor.clone(), it);
        } else {
            fitted.insert(anchor.clone(), it);
        }
    }
    // A weapon shows on its mount in place of the mount part.
    fitted.extend(weapons);
    Ok(Loadout {
        vehicle: key.clone(),
        fitted,
    })
}

/// Builds the garage and inventory from the store's account, inventory and
/// garage views. `local` and `local_garage` give what the store does not
/// hold: cargo items, and each vehicle's cell charge (FATE-97), kept by
/// vehicle id (a new vehicle starts full).
pub fn project(
    keys: &Keys,
    account: &AccountView,
    inv: &fate_meta::Inventory,
    vehicles: &[VehicleView],
    local: &Inventory,
    local_garage: &Garage,
    extra: &Local,
) -> Result<Projection, GarageError> {
    let by_id: BTreeMap<u64, &ItemView> = inv.items.iter().map(|i| (i.id, i)).collect();
    let frames: std::collections::BTreeSet<u64> = vehicles.iter().map(|v| v.frame_item).collect();
    let mut garage = Garage::default();
    let mut loaner = None;
    for v in vehicles {
        if v.loaner {
            loaner = Some(v.id);
            continue;
        }
        let loadout = vehicle_loadout(keys, &by_id, v)?;
        let fitted = &loadout.fitted;
        let anchor_of = |id: &u64| {
            fitted
                .iter()
                .find(|(_, i)| i.instance_id == *id)
                .map(|(a, _)| a.clone())
        };
        let wreck_damage = v
            .wreck_damage
            .iter()
            .filter_map(|(id, d)| Some((anchor_of(id)?, *d)))
            .collect();
        garage.vehicles.push(GarageVehicle {
            id: v.id,
            name: v.name.clone(),
            state: match v.state {
                fate_meta::VehicleState::Ok => VehicleState::Ok,
                fate_meta::VehicleState::Wrecked => VehicleState::Wrecked,
                fate_meta::VehicleState::BrokenDown => VehicleState::BrokenDown,
            },
            loadout,
            wreck_damage,
            charge: local_garage.get(v.id).map_or(1.0, |l| l.charge),
        });
    }
    garage.next_id = garage.vehicles.iter().map(|v| v.id + 1).max().unwrap_or(1);
    garage.locked = account.selected.map(|s| {
        if Some(s) == loaner {
            Selected::Loaner
        } else {
            Selected::Owned(s)
        }
    });
    let chips: std::collections::BTreeSet<u64> = account.chips.iter().map(|c| c.1).collect();
    let mut items: Vec<ItemInstance> = inv
        .items
        .iter()
        .filter(|i| {
            i.equipped_on.is_none() && !frames.contains(&i.id) && !extra.hidden.contains(&i.id)
        })
        .map(|i| {
            let flags = if chips.contains(&i.id) {
                item_flags::EQUIPPED
            } else {
                0
            };
            item(keys, i, flags)
        })
        .collect();
    items.extend(
        local
            .items
            .iter()
            .filter(|i| i.flags & item_flags::CARGO != 0)
            .cloned(),
    );
    let mut materials: BTreeMap<String, u32> = inv
        .materials
        .iter()
        .filter_map(|m| {
            let k = keys.materials.get(&m.material)?;
            Some((k.clone(), m.amount.min(u64::from(u32::MAX)) as u32))
        })
        .collect();
    // Materials the store does not know stay as they were.
    for (k, g) in &local.materials {
        if !keys.materials.contains_key(&MaterialId::of(k)) {
            materials.insert(k.clone(), *g);
        }
    }
    // Grams not claimed yet show on top of the store's.
    for (k, g) in &extra.pending {
        let m = materials.entry(k.clone()).or_default();
        *m = m.saturating_add(*g);
    }
    let next_instance = items
        .iter()
        .map(|i| i.instance_id + 1)
        .chain(std::iter::once(local.next_instance))
        .max()
        .unwrap_or(1);
    Ok(Projection {
        garage,
        inventory: Inventory {
            materials,
            items,
            next_instance,
        },
        loaner,
    })
}

fn store_err(e: MetaError) -> GarageError {
    GarageError::Store(e.to_string())
}

/// The garage and inventory of the solo store: ops go to the store, and
/// `garage` and `inventory` are refreshed from it after each one.
pub struct StoreGarage<'a> {
    /// The garage (a projection of the store).
    pub garage: &'a mut Garage,
    /// The inventory (a projection of the store).
    pub inventory: &'a mut Inventory,
    /// Rules, parts and tier, for the game's own checks.
    pub cx: Context<'a>,
    /// The store.
    pub store: &'a mut dyn MetaCall,
    /// The data keys.
    pub keys: &'a Keys,
    /// What the store has not seen yet ([`Local::default`] outside play).
    pub local: Local,
}

/// The account's alien as the store keeps it (FATE-53): the chosen lineage
/// (Conduit until one is chosen) and the four slots' chips, summed and
/// capped as [`fate_meta::chips::CoreChipFile::sum`] does.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountAlien {
    /// Lineage id (`lineage.conduit`).
    pub lineage: String,
    /// The slotted chips' summed stats.
    pub totals: fate_meta::chips::ChipTotals,
}

impl AccountAlien {
    /// From the store's account and inventory replies. A lineage this
    /// build has no file for stays Conduit; a slotted chip missing from the
    /// inventory adds nothing.
    pub fn of(account: &AccountView, inv: &fate_meta::Inventory) -> Self {
        let lineage = account
            .lineage
            .and_then(|id| {
                crate::abilities::registry()
                    .iter()
                    .find(|l| fate_meta::LineageId::of(&l.def().id) == id)
                    .map(|l| l.def().id.clone())
            })
            .unwrap_or_else(|| "lineage.conduit".into());
        let chips = account.chips.iter().filter_map(|(_, item)| {
            inv.items
                .iter()
                .find(|i| i.id == *item)
                .map(|i| i.chip_stats.as_slice())
        });
        Self {
            lineage,
            totals: crate::abilities::chips().sum(chips),
        }
    }
}

impl StoreGarage<'_> {
    /// Rebuilds the garage and inventory from the store. Returns the
    /// loaner's id while it is offered.
    pub fn refresh(&mut self) -> Result<Option<u64>, GarageError> {
        self.refresh_with_patterns().map(|r| r.0)
    }

    /// [`StoreGarage::refresh`], also returning the account's patterns and
    /// utilities, for the workbench (FATE-136), and its alien: the lineage
    /// and the slotted chips' summed stats (FATE-53).
    pub fn refresh_with_patterns(
        &mut self,
    ) -> Result<(Option<u64>, crate::craft::StorePatterns, AccountAlien), GarageError> {
        let Reply::Account(account) = self.store.call(Call::Account).map_err(store_err)? else {
            return Err(GarageError::Store("account: unexpected reply".into()));
        };
        let Reply::Inventory(inv) = self.store.call(Call::Inventory).map_err(store_err)? else {
            return Err(GarageError::Store("inventory: unexpected reply".into()));
        };
        let Reply::Garage(vehicles) = self.store.call(Call::Garage).map_err(store_err)? else {
            return Err(GarageError::Store("garage: unexpected reply".into()));
        };
        let p = project(
            self.keys,
            &account,
            &inv,
            &vehicles,
            self.inventory,
            self.garage,
            &self.local,
        )?;
        *self.garage = p.garage;
        *self.inventory = p.inventory;
        Ok((
            p.loaner,
            crate::craft::StorePatterns {
                patterns: inv.patterns.clone(),
                utilities: account.utilities,
            },
            AccountAlien::of(&account, &inv),
        ))
    }

    /// Repairs item `item` (fitted or not) to full condition, paying the
    /// store's bill (`fate_meta::craft::repair_cost`), and refreshes.
    /// Returns the new condition, per mille.
    pub fn repair(&mut self, item: u64) -> Result<u16, GarageError> {
        let req = self.store.next_req();
        let r = self.store.call(Call::Repair { req, item });
        let condition = match r.map_err(store_err)? {
            Reply::Condition(c) => c,
            _ => return Err(GarageError::Store("repair: unexpected reply".into())),
        };
        self.refresh()?;
        Ok(condition)
    }

    /// Dismantles item `item` (not fitted) in the store (FATE-136): its
    /// materials come back and its pattern progresses, as the store's
    /// `dismantle` rules say. Refreshes, and returns the store's receipt.
    /// No screen calls it yet; a dismantle UI goes through it.
    pub fn dismantle(&mut self, item: u64) -> Result<fate_meta::DismantleReceipt, GarageError> {
        let req = self.store.next_req();
        let r = match self
            .store
            .call(Call::Dismantle { req, item })
            .map_err(store_err)?
        {
            Reply::Dismantle(r) => r,
            _ => return Err(GarageError::Store("dismantle: unexpected reply".into())),
        };
        self.refresh()?;
        Ok(r)
    }

    /// Tunes item `item`'s stat `stat` (a `data/meta.ron` `tunable_stats`
    /// name, `"grip"`) one level in the store (FATE-136), paying its
    /// tier material, and refreshes. Returns the new level.
    pub fn tune(&mut self, item: u64, stat: &str) -> Result<u8, GarageError> {
        let (rules, _, _) = crate::meta_bridge::solo_parts();
        let k = rules
            .file
            .tunable_stats
            .iter()
            .position(|s| s == stat)
            .ok_or_else(|| GarageError::Store(format!("no tunable stat {stat}")))?;
        let req = self.store.next_req();
        let level = match self
            .store
            .call(Call::Tune {
                req,
                item,
                stat: fate_meta::StatId(k as u8),
            })
            .map_err(store_err)?
        {
            Reply::Level(l) => l,
            _ => return Err(GarageError::Store("tune: unexpected reply".into())),
        };
        self.refresh()?;
        Ok(level)
    }

    fn call(&mut self, call: Call) -> Result<Reply, GarageError> {
        self.store.call(call).map_err(store_err)
    }

    /// Refreshes, and returns the items that were on `vehicle` before and
    /// are in the inventory now (an equip's or unequip's receipt).
    fn returned(&mut self, vehicle: u64) -> Result<Receipt, GarageError> {
        let was: std::collections::BTreeSet<u64> = self
            .garage
            .get(vehicle)
            .map(|v| v.loadout.fitted.values().map(|i| i.instance_id).collect())
            .unwrap_or_default();
        self.refresh()?;
        Ok(Receipt::Returned(
            self.inventory
                .items
                .iter()
                .filter(|i| was.contains(&i.instance_id))
                .cloned()
                .collect(),
        ))
    }

    fn fitted_archetype(&self, vehicle: u64, anchor: &str) -> Option<String> {
        self.garage
            .get(vehicle)?
            .loadout
            .fitted
            .get(anchor)
            .map(|i| i.archetype.clone())
    }

    fn item_archetype(&self, item: u64) -> Option<String> {
        self.inventory
            .items
            .iter()
            .find(|i| i.instance_id == item)
            .map(|i| i.archetype.clone())
    }
}

impl GarageStore for StoreGarage<'_> {
    fn garage(&self) -> &Garage {
        self.garage
    }

    fn inventory(&self) -> &Inventory {
        self.inventory
    }

    fn apply(&mut self, op: &GarageOp) -> Result<Receipt, GarageError> {
        // The game's own checks first, on copies: the same refusals as the
        // solo garage, and the receipt for the ops the store answers with
        // nothing.
        let mut g = self.garage.clone();
        let mut inv = self.inventory.clone();
        let predicted = roster::apply(&mut g, &mut inv, self.cx, op)?;
        let req = self.store.next_req();
        let receipt = match op {
            GarageOp::Equip {
                vehicle,
                anchor,
                item,
            } => {
                let a = self
                    .item_archetype(*item)
                    .ok_or(GarageError::NoItem(*item))?;
                let slot = slot_of(self.keys, anchor, &a);
                self.call(Call::Equip {
                    req,
                    vehicle: *vehicle,
                    slot,
                    item: *item,
                })?;
                return self.returned(*vehicle);
            }
            GarageOp::Unequip { vehicle, anchor } => {
                let a = self
                    .fitted_archetype(*vehicle, anchor)
                    .ok_or_else(|| GarageError::NothingThere(anchor.clone()))?;
                let slot = slot_of(self.keys, anchor, &a);
                self.call(Call::Unequip {
                    req,
                    vehicle: *vehicle,
                    slot,
                })?;
                return self.returned(*vehicle);
            }
            GarageOp::Rename { vehicle, name } => {
                self.call(Call::RenameVehicle {
                    req,
                    vehicle: *vehicle,
                    name: name.trim().to_string(),
                })?;
                predicted
            }
            GarageOp::Assemble { frame, parts, name } => {
                let parts = parts
                    .iter()
                    .map(|(a, id)| {
                        let arch = self.item_archetype(*id).ok_or(GarageError::NoItem(*id))?;
                        Ok((slot_of(self.keys, a, &arch), *id))
                    })
                    .collect::<Result<Vec<_>, GarageError>>()?;
                match self.call(Call::Assemble {
                    req,
                    frame: *frame,
                    parts,
                    name: name.trim().to_string(),
                })? {
                    Reply::Vehicle(id) => Receipt::Assembled(id),
                    _ => return Err(GarageError::Store("assemble: unexpected reply".into())),
                }
            }
            GarageOp::BreakDown { vehicle } => {
                match self.call(Call::BreakDown {
                    req,
                    vehicle: *vehicle,
                })? {
                    Reply::Breakdown(b) => Receipt::BrokenDown(BreakdownReceipt {
                        parts: b.items.iter().map(|i| item(self.keys, i, 0)).collect(),
                        steel: b.materials.iter().map(|m| m.1).sum(),
                    }),
                    _ => return Err(GarageError::Store("break down: unexpected reply".into())),
                }
            }
            GarageOp::Select(choice) => {
                let (vehicle, selected) = match choice {
                    Choice::Vehicle(id) => (*id, Selected::Owned(*id)),
                    Choice::Loaner => {
                        let loaner = self.refresh()?.ok_or(GarageError::LoanerNotOffered)?;
                        (loaner, Selected::Loaner)
                    }
                };
                self.call(Call::SelectVehicle { req, vehicle })?;
                Receipt::Selected(selected)
            }
            GarageOp::Release => {
                self.call(Call::ReleaseVehicle { req })?;
                predicted
            }
        };
        self.refresh()?;
        Ok(receipt)
    }
}
