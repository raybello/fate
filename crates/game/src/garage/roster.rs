//! The player's garage (FATE-98, spec 07a §9): the vehicles they own, each
//! with its state and [`Loadout`], and the run lock of pre-activity
//! selection.
//!
//! [`Garage`] is plain serialisable data. Every change goes through
//! [`apply`] with a [`GarageOp`], shaped like the FATE-43 reducers
//! (`equip`, `unequip`, `rename_vehicle`, plus `assemble` and the run
//! selection): it checks everything first and changes nothing on an error.
//! [`GarageStore`] is the seam between the game and where the garage lives:
//! [`SoloGarage`] keeps it in the solo save today; a fate-meta adapter takes
//! its place without the callers changing.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use fate_sim::vehicle::{PartLibrary, VehicleDef};
use serde::{Deserialize, Serialize};

use super::fitting::{FitError, GarageRules, Loadout, validate_fit};
use crate::items::{Inventory, ItemInstance, item_flags};

/// A garage vehicle's state.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VehicleState {
    /// Drivable.
    #[default]
    Ok,
    /// Wrecked for good: it can only be broken down (FATE-46).
    Wrecked,
    /// Broken down into parts: an empty row kept for the record.
    BrokenDown,
}

/// One vehicle in the garage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GarageVehicle {
    /// Unique within the garage, never reused.
    pub id: u64,
    /// The player's name for it.
    pub name: String,
    /// Its state.
    pub state: VehicleState,
    /// What is on it.
    pub loadout: Loadout,
    /// Once wrecked: the condition each part lost in the wreck, by mount
    /// anchor, 0 to 1000 (FATE-46). Break down takes at least
    /// [`WreckRules::min_wreck_damage`] from each.
    #[serde(default)]
    pub wreck_damage: BTreeMap<String, u16>,
    /// Its power cell's charge, share of capacity (FATE-97; saves without it
    /// load full).
    #[serde(default = "full")]
    pub charge: f32,
}

fn full() -> f32 {
    1.0
}

impl GarageVehicle {
    /// Its vehicle file.
    pub fn base(&self) -> Result<VehicleDef, GarageError> {
        crate::content::vehicle(&self.loadout.vehicle)
            .map_err(|e| GarageError::Unknown(e.to_string()))
    }

    /// The definition to assemble it from.
    pub fn def(&self) -> Result<VehicleDef, GarageError> {
        Ok(self.loadout.def(&self.base()?))
    }
}

/// What a run goes out in.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Selected {
    /// A garage vehicle, by id.
    Owned(u64),
    /// The loaner ([`GarageRules::loaner`]).
    Loaner,
}

/// The player's garage.
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Garage {
    /// Owned vehicles, oldest first. Broken-down rows stay (they do not
    /// count towards the capacity).
    pub vehicles: Vec<GarageVehicle>,
    /// The next vehicle id.
    pub next_id: u64,
    /// The vehicle locked for the current run, from [`GarageOp::Select`]
    /// until [`GarageOp::Release`].
    #[serde(default)]
    pub locked: Option<Selected>,
}

impl Garage {
    /// Vehicle `id`.
    pub fn get(&self, id: u64) -> Option<&GarageVehicle> {
        self.vehicles.iter().find(|v| v.id == id)
    }

    /// Vehicles that take a place: every one not broken down.
    pub fn held(&self) -> usize {
        self.vehicles
            .iter()
            .filter(|v| v.state != VehicleState::BrokenDown)
            .count()
    }

    /// Vehicles that can go on a run.
    pub fn ready(&self) -> impl Iterator<Item = &GarageVehicle> {
        self.vehicles.iter().filter(|v| v.state == VehicleState::Ok)
    }

    /// Whether the loaner is offered: no garage vehicle can go.
    pub fn loaner_offered(&self) -> bool {
        self.ready().next().is_none()
    }

    /// Records that vehicle `id` was wrecked, with what each part lost
    /// ([`crate::damage::WreckEvent`]; fate-meta's `record_wreck` takes the
    /// same list, signed by the server in multiplayer). Damage only lowers
    /// state: a wrecked or broken-down vehicle is left as it is, and only
    /// fitted anchors count, each at most 1000.
    pub fn record_wreck(&mut self, id: u64, damage: &[(String, u16)]) {
        if let Some(v) = self.vehicles.iter_mut().find(|v| v.id == id)
            && v.state == VehicleState::Ok
        {
            v.state = VehicleState::Wrecked;
            v.wreck_damage = damage
                .iter()
                .filter(|(a, _)| v.loadout.fitted.contains_key(a))
                .map(|(a, d)| (a.clone(), (*d).min(1000)))
                .collect();
        }
    }

    fn get_mut(&mut self, id: u64) -> Result<&mut GarageVehicle, GarageError> {
        self.vehicles
            .iter_mut()
            .find(|v| v.id == id)
            .ok_or(GarageError::NoVehicle(id))
    }

    fn push(&mut self, name: String, loadout: Loadout) -> u64 {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        self.vehicles.push(GarageVehicle {
            id,
            name,
            state: VehicleState::Ok,
            loadout,
            wreck_damage: BTreeMap::new(),
            charge: 1.0,
        });
        id
    }
}

/// How a run is chosen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Choice {
    /// A garage vehicle.
    Vehicle(u64),
    /// The loaner, when it is offered.
    Loaner,
}

/// A change to the garage. Each is one reducer call in FATE-43.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GarageOp {
    /// Fit inventory item `item` at `anchor` on vehicle `vehicle`; what was
    /// there goes to the inventory.
    Equip {
        /// Garage vehicle id.
        vehicle: u64,
        /// Mount anchor.
        anchor: String,
        /// Inventory item instance id.
        item: u64,
    },
    /// Take the part at `anchor` off into the inventory. Parts of a
    /// [`GarageRules::needs`] kind can only be swapped.
    Unequip {
        /// Garage vehicle id.
        vehicle: u64,
        /// Mount anchor.
        anchor: String,
    },
    /// Rename a vehicle.
    Rename {
        /// Garage vehicle id.
        vehicle: u64,
        /// New name.
        name: String,
    },
    /// Build a new vehicle from a frame item and parts from the inventory.
    Assemble {
        /// The frame's inventory item id.
        frame: u64,
        /// `(anchor, item)` for each part to fit. Every mount of a
        /// [`GarageRules::needs`] kind must be here; the other mounts start
        /// empty.
        parts: Vec<(String, u64)>,
        /// Its name.
        name: String,
    },
    /// Break a wrecked vehicle down into its parts (FATE-46): each fitted
    /// part comes back with its archetype, rarity and perks, less
    /// `max(wreck damage, min_wreck_damage)` condition; the frame becomes
    /// scrap steel; the row stays, broken down.
    BreakDown {
        /// Garage vehicle id.
        vehicle: u64,
    },
    /// Pick exactly one vehicle for a run and lock it.
    Select(Choice),
    /// The run is over: unlock.
    Release,
}

/// What an op did.
#[derive(Clone, Debug, PartialEq)]
pub enum Receipt {
    /// Done; nothing came back.
    Done,
    /// Items that went back to the inventory.
    Returned(Vec<ItemInstance>),
    /// The new vehicle's id.
    Assembled(u64),
    /// The vehicle the run goes out in.
    Selected(Selected),
    /// What a breakdown gave back.
    BrokenDown(BreakdownReceipt),
}

/// What [`GarageOp::BreakDown`] gave back (FATE-46).
#[derive(Clone, Debug, PartialEq)]
pub struct BreakdownReceipt {
    /// The parts, now in the inventory, with their new condition.
    pub parts: Vec<ItemInstance>,
    /// The frame as scrap material, grams ([`WreckRules::scrap_material`]).
    pub steel: u32,
}

/// The wreck rules the garage shares with fate-meta: the `data/meta.ron`
/// fields `min_wreck_damage`, `frame_scrap_fraction` and `scrap_material`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct WreckRules {
    /// The least condition a part loses in a breakdown, of 1000.
    pub min_wreck_damage: u16,
    /// The share of the frame's craft cost that comes back.
    pub frame_scrap_fraction: f32,
    /// The material the frame comes back as.
    pub scrap_material: String,
}

impl WreckRules {
    /// The compiled-in rules.
    pub fn builtin() -> &'static Self {
        static R: std::sync::OnceLock<WreckRules> = std::sync::OnceLock::new();
        R.get_or_init(|| {
            ron::from_str(include_str!("../../../../data/meta.ron")).expect("data/meta.ron")
        })
    }

    /// A frame's craft cost in the scrap material, grams: its
    /// `data/damage.ron` bill for frames times its mass (FATE-46; fate-meta
    /// computes the same).
    pub fn frame_cost_g(&self, frame_mass_kg: f32) -> u32 {
        crate::damage::DamageRules::builtin()
            .bills
            .get(&fate_sim::vehicle::PartKind::Frame)
            .into_iter()
            .flatten()
            .filter(|(m, _)| *m == self.scrap_material)
            .map(|(_, g_per_kg)| (g_per_kg * frame_mass_kg).round() as u32)
            .sum()
    }

    /// What a breakdown gives for a frame of this mass, grams.
    pub fn frame_scrap_g(&self, frame_mass_kg: f32) -> u32 {
        (f64::from(self.frame_cost_g(frame_mass_kg)) * f64::from(self.frame_scrap_fraction)).floor()
            as u32
    }

    /// The condition a part keeps after a breakdown, 0 to 1, from its
    /// condition before and the damage it took in the wreck (of 1000).
    pub fn after_breakdown(&self, health: f32, wreck_damage: u16) -> f32 {
        let lost = f32::from(wreck_damage.max(self.min_wreck_damage).min(1000)) / 1000.0;
        (health - lost).max(0.0)
    }
}

/// Why an op was refused. Nothing changed.
#[derive(Clone, Debug, PartialEq)]
pub enum GarageError {
    /// A fitting rule.
    Fit(FitError),
    /// No such garage vehicle.
    NoVehicle(u64),
    /// No such inventory item, or it is already fitted.
    NoItem(u64),
    /// The vehicle is not drivable (wrecked or broken down).
    NotOk(u64, VehicleState),
    /// The vehicle is locked for a run.
    Locked(u64),
    /// A run is already selected; release it first.
    AlreadySelected,
    /// The garage is full.
    Full(u32),
    /// The name is empty, too long or has control characters.
    Name(String),
    /// The item is not the frame of a vehicle that can be garaged.
    NotAFrame(String),
    /// Assemble is missing these needed mounts.
    Missing(Vec<String>),
    /// That part cannot be taken off, only swapped.
    Needed(String),
    /// Nothing at that anchor to take off.
    NothingThere(String),
    /// The loaner is only offered when no garage vehicle can go.
    LoanerNotOffered,
    /// Data that does not load.
    Unknown(String),
    /// The store refused or failed (FATE-136, [`super::store::StoreGarage`]).
    Store(String),
}

impl From<FitError> for GarageError {
    fn from(e: FitError) -> Self {
        Self::Fit(e)
    }
}

impl std::fmt::Display for GarageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fit(e) => write!(f, "can't fit: {e}"),
            Self::NoVehicle(id) => write!(f, "no vehicle {id} in the garage"),
            Self::NoItem(id) => write!(f, "no item {id} in the inventory"),
            Self::NotOk(_, s) => write!(f, "the vehicle is {s:?}"),
            Self::Locked(_) => write!(f, "the vehicle is out on a run"),
            Self::AlreadySelected => write!(f, "a vehicle is already chosen for this run"),
            Self::Full(n) => write!(f, "the garage is full ({n} vehicles)"),
            Self::Name(why) => write!(f, "bad name: {why}"),
            Self::NotAFrame(a) => write!(f, "{a} is not a vehicle frame"),
            Self::Missing(a) => write!(f, "missing parts at {}", a.join(", ")),
            Self::Needed(a) => write!(f, "{a} can be swapped but not taken off"),
            Self::NothingThere(a) => write!(f, "nothing at {a}"),
            Self::LoanerNotOffered => write!(f, "the loaner is for when no vehicle can go"),
            Self::Unknown(e) => write!(f, "{e}"),
            Self::Store(e) => write!(f, "the store says: {e}"),
        }
    }
}

impl std::error::Error for GarageError {}

/// What [`apply`] works with besides the garage and the inventory.
#[derive(Copy, Clone, Debug)]
pub struct Context<'a> {
    /// `data/garage.ron`.
    pub rules: &'a GarageRules,
    /// The part library.
    pub lib: &'a PartLibrary,
    /// The settlement's tier (capacity).
    pub tier: u8,
}

fn check_name(rules: &GarageRules, name: &str) -> Result<String, GarageError> {
    let n = name.trim();
    if n.is_empty() {
        return Err(GarageError::Name("empty".into()));
    }
    if n.chars().count() > rules.name_max_chars as usize {
        return Err(GarageError::Name(format!(
            "longer than {} characters",
            rules.name_max_chars
        )));
    }
    if n.chars().any(char::is_control) {
        return Err(GarageError::Name("control characters".into()));
    }
    Ok(n.to_string())
}

fn take_item(inv: &Inventory, id: u64) -> Result<ItemInstance, GarageError> {
    inv.items
        .iter()
        .find(|i| i.instance_id == id && i.flags & item_flags::EQUIPPED == 0)
        .cloned()
        .ok_or(GarageError::NoItem(id))
}

/// What comes off `anchor`: the item there, no longer fitted.
fn coming_off(loadout: &Loadout, anchor: &str) -> Option<ItemInstance> {
    loadout.fitted.get(anchor).map(|i| ItemInstance {
        flags: i.flags & !item_flags::EQUIPPED,
        ..i.clone()
    })
}

fn unlocked(g: &Garage, id: u64) -> Result<(), GarageError> {
    if g.locked == Some(Selected::Owned(id)) {
        return Err(GarageError::Locked(id));
    }
    Ok(())
}

/// The vehicle file whose frame is part `frame`, if it can be garaged.
pub fn vehicle_for_frame(rules: &GarageRules, frame: &str) -> Option<VehicleDef> {
    vehicle_defs()
        .iter()
        .find(|d| d.frame == frame && rules.garageable(d))
        .cloned()
}

/// Every vehicle file, parsed once (FATE-98: the roster asks
/// [`vehicle_for_frame`] for each inventory item every frame, and parsing
/// the 17 files each time took 426 ms with 500 items). It cannot go stale:
/// the files are compiled into the binary ([`crate::content::VEHICLES`] is
/// `include_str!`), so they cannot change while the game runs, and there is
/// no content hot-reload. One that came would have to rebuild this.
fn vehicle_defs() -> &'static [VehicleDef] {
    static DEFS: std::sync::OnceLock<Vec<VehicleDef>> = std::sync::OnceLock::new();
    DEFS.get_or_init(|| {
        crate::content::VEHICLES
            .iter()
            .filter_map(|(p, t)| VehicleDef::parse(t, p).ok())
            .collect()
    })
}

/// Applies `op` to the garage and the inventory. Checks everything first:
/// on an error nothing changed.
pub fn apply(
    g: &mut Garage,
    inv: &mut Inventory,
    cx: Context<'_>,
    op: &GarageOp,
) -> Result<Receipt, GarageError> {
    match op {
        GarageOp::Equip {
            vehicle,
            anchor,
            item,
        } => {
            unlocked(g, *vehicle)?;
            let v = g.get(*vehicle).ok_or(GarageError::NoVehicle(*vehicle))?;
            if v.state != VehicleState::Ok {
                return Err(GarageError::NotOk(v.id, v.state));
            }
            let base = v.base()?;
            let new = take_item(inv, *item)?;
            validate_fit(cx.rules, cx.lib, &base, &v.loadout, anchor, &new)?;
            let back = coming_off(&v.loadout, anchor);
            // Apply.
            inv.items.retain(|i| i.instance_id != *item);
            let v = g.get_mut(*vehicle)?;
            let mut fitted = new;
            fitted.flags |= item_flags::EQUIPPED;
            v.loadout.fitted.insert(anchor.clone(), fitted);
            let mut returned = Vec::new();
            if let Some(b) = back {
                let id = inv.add_item(b);
                returned.extend(inv.items.iter().find(|i| i.instance_id == id).cloned());
            }
            Ok(Receipt::Returned(returned))
        }
        GarageOp::Unequip { vehicle, anchor } => {
            unlocked(g, *vehicle)?;
            let v = g.get(*vehicle).ok_or(GarageError::NoVehicle(*vehicle))?;
            if v.state != VehicleState::Ok {
                return Err(GarageError::NotOk(v.id, v.state));
            }
            let back = coming_off(&v.loadout, anchor)
                .ok_or_else(|| GarageError::NothingThere(anchor.clone()))?;
            let kind = cx
                .lib
                .part(&back.archetype)
                .map(|p| p.kind)
                .ok_or_else(|| GarageError::Unknown(back.archetype.clone()))?;
            if cx.rules.needs.contains(&kind) {
                return Err(GarageError::Needed(anchor.clone()));
            }
            let v = g.get_mut(*vehicle)?;
            v.loadout.fitted.remove(anchor);
            let id = inv.add_item(back);
            let returned = inv.items.iter().find(|i| i.instance_id == id).cloned();
            Ok(Receipt::Returned(returned.into_iter().collect()))
        }
        GarageOp::Rename { vehicle, name } => {
            let name = check_name(cx.rules, name)?;
            g.get_mut(*vehicle)?.name = name;
            Ok(Receipt::Done)
        }
        GarageOp::Assemble { frame, parts, name } => {
            let name = check_name(cx.rules, name)?;
            let cap = cx.rules.capacity(cx.tier);
            if g.held() as u32 >= cap {
                return Err(GarageError::Full(cap));
            }
            let frame_item = take_item(inv, *frame)?;
            let base = vehicle_for_frame(cx.rules, &frame_item.archetype)
                .ok_or_else(|| GarageError::NotAFrame(frame_item.archetype.clone()))?;
            // Every needed mount must be filled.
            let missing: Vec<String> = base
                .mounts
                .iter()
                .filter(|m| {
                    cx.lib
                        .part(&m.part)
                        .is_some_and(|p| cx.rules.needs.contains(&p.kind))
                })
                .filter(|m| !parts.iter().any(|(a, _)| a == &m.anchor))
                .map(|m| m.anchor.clone())
                .collect();
            if !missing.is_empty() {
                return Err(GarageError::Missing(missing));
            }
            // Start bare and fit each part in turn, each one checked.
            let mut loadout = Loadout {
                vehicle: base.id.clone(),
                fitted: Default::default(),
            };
            let mut used = vec![*frame];
            for (anchor, id) in parts {
                if used.contains(id) {
                    return Err(GarageError::NoItem(*id));
                }
                used.push(*id);
                let mut item = take_item(inv, *id)?;
                validate_fit(cx.rules, cx.lib, &base, &loadout, anchor, &item)?;
                item.flags |= item_flags::EQUIPPED;
                loadout.fitted.insert(anchor.clone(), item);
            }
            inv.items.retain(|i| !used.contains(&i.instance_id));
            Ok(Receipt::Assembled(g.push(name, loadout)))
        }
        GarageOp::BreakDown { vehicle } => {
            unlocked(g, *vehicle)?;
            let preview = breakdown_preview(g, cx, *vehicle)?;
            // Apply.
            let v = g.get_mut(*vehicle)?;
            v.state = VehicleState::BrokenDown;
            v.loadout.fitted.clear();
            v.wreck_damage.clear();
            let mut parts = Vec::with_capacity(preview.parts.len());
            for item in preview.parts {
                let id = inv.add_item(item);
                parts.extend(inv.items.iter().find(|i| i.instance_id == id).cloned());
            }
            let rules = WreckRules::builtin();
            inv.add_material(&rules.scrap_material, preview.steel, u32::MAX);
            Ok(Receipt::BrokenDown(BreakdownReceipt {
                parts,
                steel: preview.steel,
            }))
        }
        GarageOp::Select(choice) => {
            if g.locked.is_some() {
                return Err(GarageError::AlreadySelected);
            }
            let s = match choice {
                Choice::Vehicle(id) => {
                    let v = g.get(*id).ok_or(GarageError::NoVehicle(*id))?;
                    if v.state != VehicleState::Ok {
                        return Err(GarageError::NotOk(v.id, v.state));
                    }
                    Selected::Owned(*id)
                }
                Choice::Loaner => {
                    if !g.loaner_offered() {
                        return Err(GarageError::LoanerNotOffered);
                    }
                    Selected::Loaner
                }
            };
            g.locked = Some(s);
            Ok(Receipt::Selected(s))
        }
        GarageOp::Release => {
            g.locked = None;
            Ok(Receipt::Done)
        }
    }
}

/// What breaking down wrecked vehicle `id` would give back, without doing
/// it (the garage screen's preview, FATE-46): each fitted part with the
/// condition it would keep, by mount order, and the frame's scrap. The
/// parts keep their inventory ids here; [`GarageOp::BreakDown`] gives them
/// new ones.
pub fn breakdown_preview(
    g: &Garage,
    cx: Context<'_>,
    id: u64,
) -> Result<BreakdownReceipt, GarageError> {
    let v = g.get(id).ok_or(GarageError::NoVehicle(id))?;
    if v.state != VehicleState::Wrecked {
        return Err(GarageError::NotOk(v.id, v.state));
    }
    let base = v.base()?;
    let frame_mass = cx
        .lib
        .part(&base.frame)
        .map(|p| p.mass)
        .ok_or_else(|| GarageError::Unknown(base.frame.clone()))?;
    let rules = WreckRules::builtin();
    let parts = v
        .loadout
        .fitted
        .iter()
        .map(|(anchor, item)| {
            let dmg = v.wreck_damage.get(anchor).copied().unwrap_or(0);
            ItemInstance {
                health: rules.after_breakdown(item.health, dmg),
                flags: item.flags & !item_flags::EQUIPPED,
                ..item.clone()
            }
        })
        .collect();
    Ok(BreakdownReceipt {
        parts,
        steel: rules.frame_scrap_g(frame_mass),
    })
}

/// Adds a vehicle as it stands (the story pickup after Mission 1, a starter
/// kit): not an op the player can call. Its items should have instance ids
/// from `inv` ([`Loadout::stock`] with `Some(inv)`).
pub fn grant(
    g: &mut Garage,
    cx: Context<'_>,
    name: &str,
    loadout: Loadout,
) -> Result<u64, GarageError> {
    let name = check_name(cx.rules, name)?;
    let cap = cx.rules.capacity(cx.tier);
    if g.held() as u32 >= cap {
        return Err(GarageError::Full(cap));
    }
    Ok(g.push(name, loadout))
}

/// Grants the stock vehicle `vehicle`, numbering its parts from `inv`.
pub fn grant_stock(
    g: &mut Garage,
    inv: &mut Inventory,
    cx: Context<'_>,
    name: &str,
    vehicle: &str,
) -> Result<u64, GarageError> {
    let base = crate::content::vehicle(vehicle).map_err(|e| GarageError::Unknown(e.to_string()))?;
    check_name(cx.rules, name)?;
    let cap = cx.rules.capacity(cx.tier);
    if g.held() as u32 >= cap {
        return Err(GarageError::Full(cap));
    }
    grant(g, cx, name, Loadout::stock(&base, Some(inv)))
}

/// The loadout a run goes out in.
pub fn run_loadout(g: &Garage, rules: &GarageRules, s: Selected) -> Option<Loadout> {
    match s {
        Selected::Owned(id) => g.get(id).map(|v| v.loadout.clone()),
        Selected::Loaner => rules.loaner.loadout(super::library()).ok(),
    }
}

/// Where the garage lives (FATE-98): the game reads it and changes it only
/// through this, so the solo save today and fate-meta (FATE-42, FATE-43)
/// later are one swap.
pub trait GarageStore {
    /// The garage.
    fn garage(&self) -> &Garage;
    /// The inventory.
    fn inventory(&self) -> &Inventory;
    /// Applies an op (one reducer call).
    fn apply(&mut self, op: &GarageOp) -> Result<Receipt, GarageError>;
}

/// The solo store: the garage and the inventory of the local save
/// ([`crate::save::SaveFile`]), changed in place.
pub struct SoloGarage<'a> {
    /// The garage.
    pub garage: &'a mut Garage,
    /// The inventory.
    pub inventory: &'a mut Inventory,
    /// Rules, parts and tier.
    pub cx: Context<'a>,
}

impl GarageStore for SoloGarage<'_> {
    fn garage(&self) -> &Garage {
        self.garage
    }

    fn inventory(&self) -> &Inventory {
        self.inventory
    }

    fn apply(&mut self, op: &GarageOp) -> Result<Receipt, GarageError> {
        apply(self.garage, self.inventory, self.cx, op)
    }
}

/// On a vehicle entity spawned from the garage: which garage vehicle it is.
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct GarageId(pub u64);

/// Marks garage vehicles wrecked, with each part's damage, when the sim
/// wrecks their entity ([`crate::damage::WreckEvent`]). Runs in
/// `FixedPostUpdate` after damage.
///
/// With [`super::store::StoreMode`] on, each wreck also goes to the store
/// as a `record_wreck` request (FATE-136): the garage's ids are the store's
/// there, and the fitted items' ids stand for their anchors.
pub fn note_wrecks(
    mut garage: ResMut<Garage>,
    events: Option<bevy_ecs::message::MessageReader<crate::damage::WreckEvent>>,
    q: Query<&GarageId>,
    store: Option<Res<super::store::StoreMode>>,
    requests: Option<ResMut<crate::meta_bridge::MetaRequests>>,
    tick: Option<Res<fate_core::Tick>>,
) {
    let Some(mut events) = events else { return };
    let mut requests = requests.filter(|_| store.is_some_and(|s| s.0));
    for ev in events.read() {
        let Ok(id) = q.get(ev.vehicle) else { continue };
        if let Some(reqs) = requests.as_mut()
            && let Some(v) = garage.get(id.0)
            && v.state == VehicleState::Ok
        {
            let damage: Vec<(u64, u16)> = ev
                .part_damage
                .iter()
                .filter_map(|(a, d)| Some((v.loadout.fitted.get(a)?.instance_id, (*d).min(1000))))
                .collect();
            let vehicle = id.0;
            reqs.push(tick.as_ref().map_or(0, |t| t.0), 0, |req| {
                fate_meta::wire::Call::RecordWreck {
                    req,
                    server: None,
                    vehicle,
                    damage,
                }
            });
        }
        garage.record_wreck(id.0, &ev.part_damage);
    }
}

/// Adds the [`Garage`] resource (empty unless a save fills it) and
/// [`note_wrecks`], after the damage systems when they are installed.
pub fn install(app: &mut fate_core::App) {
    app.world.init_resource::<Garage>();
    app.fixed.add_systems(
        note_wrecks
            .in_set(fate_core::FixedPostUpdate)
            .after(crate::damage::DamagePost),
    );
}
