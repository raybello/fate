//! The garage roster's link to the game (FATE-98): builds the
//! [`RosterView`] from the [`Garage`] and carries out the roster's events
//! through the garage ops ([`fate_game::garage::roster::apply`] behind
//! [`SoloGarage`]) and [`garage::swap_in`] (the vehicle on the pad).
//!
//! The garage pad holds one live vehicle: the focused garage vehicle is
//! swapped in where the player's vehicle stands, so the parts screen
//! ([`super::garage_view`]) works on it unchanged, and each swap writes the
//! outgoing vehicle back to its garage record.

use bevy_ecs::prelude::*;
use fate_game::garage::roster::{self, Context};
use fate_game::garage::store::{self, Keys, MetaCall, StoreGarage, StoreMode};
use fate_game::garage::{
    self, Choice, Garage, GarageError, GarageOp, GarageRules, GarageStore, GarageVehicle, Loadout,
    Receipt, Selected, SoloGarage, VehicleState,
};
use fate_game::items::{Inventory, ItemInstance, MaterialDefs};
use fate_sim::vehicle::{PartKind, VehicleDef};
use fate_ui::roster::{
    BreakdownPreview, CardId, CardState, RepairPreview, RosterEvent, RosterMode, RosterView,
    VehicleCard,
};

/// The stats a card shows, by name in [`super::stats::rows`].
const CARD_STATS: [&str; 4] = ["Top speed", "Handling", "Traction", "Durability"];

/// The settlement tier (capacity). Solo play has one camp at tier 0 until
/// settlement tiers land (spec 07a §13).
pub const SOLO_TIER: u8 = 0;

fn class_name(def: &VehicleDef) -> String {
    format!("{:?}", def.class)
        .replace("Pickup4x4", "4×4 pickup")
        .replace("SemiTractor", "Semi tractor")
}

/// One roster card: the vehicle's class, stats, mounts and condition from
/// its loadout (also the online picker's, FATE-60).
pub fn card(id: CardId, name: &str, state: CardState, l: &Loadout) -> VehicleCard {
    let lib = garage::library();
    let base = fate_game::content::vehicle(&l.vehicle).ok();
    let condition = if l.fitted.is_empty() {
        0.0
    } else {
        l.fitted.values().map(|i| i.health).sum::<f32>() / l.fitted.len() as f32
    };
    let (class, stats, mounts) = match &base {
        Some(b) => {
            let def = l.def(b);
            let stats = super::stats::preview(&def, lib)
                .map(|s| {
                    super::stats::rows(&s)
                        .into_iter()
                        .filter(|(n, _, _)| CARD_STATS.contains(n))
                        .map(|(n, v, _)| (n.to_string(), v))
                        .collect()
                })
                .unwrap_or_default();
            let mounts = b
                .weapon_mounts
                .iter()
                .map(|m| {
                    (
                        m.label.clone(),
                        l.part_at(&m.anchor).map(fate_ui::garage::part_name),
                    )
                })
                .collect();
            (class_name(b), stats, mounts)
        }
        None => (l.vehicle.clone(), Vec::new(), Vec::new()),
    };
    VehicleCard {
        id,
        name: name.to_string(),
        class,
        state,
        condition,
        stats,
        mounts,
        breakdown: None,
        repair: None,
    }
}

/// Below this a part counts as damaged: full health after rounding to the
/// store's per mille.
const WHOLE: f32 = 0.9995;

/// A fitted part's repair bill by the rule the repair goes through: the
/// store's ([`store::repair_bill`]) in store mode, else the workbench's
/// ([`fate_game::craft::repair_cost`]). `None` when it cannot be repaired.
fn part_bill(through_store: bool, item: &ItemInstance) -> Option<Bill> {
    part_bill_or_why(through_store, item).ok()
}

/// [`part_bill`], or why the part has none, for the card (FATE-53 QA): it
/// has no repair bill or recipe in the data, or it is not in the catalogue.
fn part_bill_or_why(through_store: bool, item: &ItemInstance) -> Result<Bill, &'static str> {
    if through_store {
        store::repair_bill(item).map_err(|e| match e {
            fate_meta::MetaError::NotFound => "not in the parts catalogue",
            _ => "no repair bill",
        })
    } else {
        fate_game::craft::repair_cost(&item.archetype, item.health).map_err(|_| "no repair bill")
    }
}

/// A bill: material key and grams.
type Bill = Vec<(String, u32)>;

/// The damaged fitted parts of `v` that can be repaired, with their mount
/// anchors, and the summed bill.
fn repairable(through_store: bool, v: &GarageVehicle) -> (Vec<(String, ItemInstance)>, Bill) {
    let mut parts = Vec::new();
    let mut bill: std::collections::BTreeMap<String, u32> = Default::default();
    for (anchor, item) in v.loadout.fitted.iter().filter(|(_, i)| i.health < WHOLE) {
        if let Some(cost) = part_bill(through_store, item) {
            for (m, g) in cost {
                *bill.entry(m).or_default() += g;
            }
            parts.push((anchor.clone(), item.clone()));
        }
    }
    (parts, bill.into_iter().collect())
}

/// Identical lines as one, counted: four tyres at 45% read
/// `Street tyres ×4`.
fn grouped(lines: impl Iterator<Item = (String, f32)>) -> Vec<(String, f32)> {
    let mut out: Vec<(String, f32, usize)> = Vec::new();
    for (name, c) in lines {
        match out
            .iter_mut()
            .find(|(n, k, _)| *n == name && (k - c).abs() < 0.005)
        {
            Some(e) => e.2 += 1,
            None => out.push((name, c, 1)),
        }
    }
    out.into_iter()
        .map(|(n, c, k)| (if k > 1 { format!("{n} ×{k}") } else { n }, c))
        .collect()
}

/// What repairing garage vehicle `v` takes, for its card (FATE-98): the
/// parts, the ones the rule refuses, the bill and what the inventory is
/// short of. Built from the same rule the repair uses, so when the store
/// learns to repair more parts the locked list shrinks by itself.
fn repair_preview(world: &World, v: &GarageVehicle) -> RepairPreview {
    let through_store = world.get_resource::<StoreMode>().is_some_and(|m| m.0);
    let mats = MaterialDefs::builtin();
    let name = |k: &str| {
        mats.get(k)
            .map_or_else(|| k.to_string(), |d| d.name.clone())
    };
    let (parts, bill) = repairable(through_store, v);
    let locked: Vec<(String, &str)> = v
        .loadout
        .fitted
        .values()
        .filter(|i| i.health < WHOLE)
        .filter_map(|i| {
            let why = part_bill_or_why(through_store, i).err()?;
            Some((fate_ui::garage::part_name(&i.archetype), why))
        })
        .collect();
    let inv = world.get_resource::<Inventory>();
    let short = bill
        .iter()
        .filter_map(|(m, g)| {
            let have = inv.map_or(0, |i| i.grams(m));
            (have < *g).then(|| (name(m), g - have))
        })
        .collect();
    RepairPreview {
        parts: grouped(
            parts
                .iter()
                .map(|(_, i)| (fate_ui::garage::part_name(&i.archetype), i.health)),
        ),
        // Identical parts with the same reason as one line, counted.
        locked: {
            let mut out: Vec<(String, &str, usize)> = Vec::new();
            for (n, w) in locked {
                match out.iter_mut().find(|(m, v, _)| *m == n && *v == w) {
                    Some(e) => e.2 += 1,
                    None => out.push((n, w, 1)),
                }
            }
            out.into_iter()
                .map(|(n, w, k)| {
                    let n = if k > 1 { format!("{n} ×{k}") } else { n };
                    (n, w.to_string())
                })
                .collect()
        },
        bill: bill.iter().map(|(m, g)| (name(m), *g)).collect(),
        short,
    }
}

/// What breaking down wreck `id` gives back, for its card (FATE-46).
fn preview(g: &Garage, id: u64) -> Option<BreakdownPreview> {
    let cx = Context {
        rules: GarageRules::builtin(),
        lib: garage::library(),
        tier: SOLO_TIER,
    };
    let r = garage::breakdown_preview(g, cx, id).ok()?;
    let v = g.get(id)?;
    // The preview lists the fitted parts in the loadout's order.
    let parts = v
        .loadout
        .fitted
        .values()
        .zip(&r.parts)
        .map(|(now, after)| {
            (
                fate_ui::garage::part_name(&now.archetype),
                now.health,
                after.health,
            )
        })
        .collect();
    Some(BreakdownPreview {
        parts,
        steel_kg: r.steel as f32 / 1000.0,
    })
}

/// Whether the inventory holds a frame a garageable vehicle is built on.
fn frame_item(inv: &Inventory, rules: &GarageRules) -> Option<u64> {
    inv.items
        .iter()
        .find(|i| roster::vehicle_for_frame(rules, &i.archetype).is_some())
        .map(|i| i.instance_id)
}

/// What a roster view was built from: the [`Garage`]'s change tick, a
/// fingerprint of the [`Inventory`], store mode, the screen's mode and its
/// message.
#[derive(Clone, Debug, PartialEq)]
struct ViewKey {
    garage: Option<u32>,
    inventory: (usize, u64, u64),
    store_mode: bool,
    mode: RosterMode,
    message: Option<String>,
}

/// The roster's last view (FATE-98): the client draws the roster every
/// frame, and building it (each card's stats and repair bill) costs more
/// than a frame with 20 vehicles, so it is rebuilt only when what it reads
/// changed.
#[derive(Default)]
pub struct ViewCache(Option<(ViewKey, RosterView)>);

/// What the roster view could read from `inv`, hashed: the item count,
/// the next instance id, the materials, and each item's own state (its
/// archetype, rarity, perks, condition and flags), so a spare part changed
/// in place (a repair, a re-roll) is seen too (FATE-98 review). About 30 µs
/// for 500 items.
fn fingerprint(inv: &Inventory) -> (usize, u64, u64) {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    inv.materials.hash(&mut h);
    for i in &inv.items {
        i.instance_id.hash(&mut h);
        i.archetype.hash(&mut h);
        i.rarity.hash(&mut h);
        for p in &i.perks {
            p.column.hash(&mut h);
            p.perk_id.hash(&mut h);
        }
        i.health.to_bits().hash(&mut h);
        i.flags.hash(&mut h);
    }
    (inv.items.len(), inv.next_instance, h.finish())
}

/// [`build`], reusing the last view while the garage, the inventory, store
/// mode, `mode` and `message` are unchanged.
///
/// The garage is seen through its change tick (a garage op, a swap or a
/// refresh from the store marks it); after a rebuild the world's change
/// tick moves on, so a change later in the same frame has a newer tick. The
/// inventory is marked changed every tick (scavenging takes it mutably), so
/// its key is a [`fingerprint`] of its contents instead.
pub fn build_cached(
    world: &mut World,
    cache: &mut ViewCache,
    mode: RosterMode,
    message: Option<String>,
) -> RosterView {
    let changed =
        |t: Option<bevy_ecs::change_detection::ComponentTicks>| t.map(|t| t.changed.get());
    let key = ViewKey {
        garage: changed(world.get_resource_change_ticks::<Garage>()),
        inventory: world
            .get_resource::<Inventory>()
            .map_or((0, 0, 0), fingerprint),
        store_mode: world.get_resource::<StoreMode>().is_some_and(|m| m.0),
        mode,
        message,
    };
    if let Some((k, view)) = &cache.0
        && *k == key
    {
        return view.clone();
    }
    let view = build(world, key.mode.clone(), key.message.clone());
    world.increment_change_tick();
    cache.0 = Some((key, view.clone()));
    view
}

/// The roster for `mode` from the world's [`Garage`] and [`Inventory`].
pub fn build(world: &World, mode: RosterMode, message: Option<String>) -> RosterView {
    let rules = GarageRules::builtin();
    let default_garage = Garage::default();
    let g = world.get_resource::<Garage>().unwrap_or(&default_garage);
    let mut cards: Vec<VehicleCard> = g
        .vehicles
        .iter()
        .filter(|v| v.state != VehicleState::BrokenDown)
        .map(|v| {
            let state = match v.state {
                VehicleState::Ok if g.locked == Some(Selected::Owned(v.id)) => CardState::Locked,
                VehicleState::Ok => CardState::Ready,
                VehicleState::Wrecked => CardState::Wrecked,
                VehicleState::BrokenDown => CardState::BrokenDown,
            };
            let mut c = card(CardId::Owned(v.id), &v.name, state, &v.loadout);
            match state {
                CardState::Wrecked => c.breakdown = preview(g, v.id),
                CardState::Ready => c.repair = Some(repair_preview(world, v)),
                _ => {}
            }
            c
        })
        .collect();
    // Wrecks after the vehicles that can go, under their own heading.
    cards.sort_by_key(|c| c.state == CardState::Wrecked);
    if matches!(mode, RosterMode::Pick { .. })
        && g.loaner_offered()
        && let Ok(l) = rules.loaner.loadout(garage::library())
    {
        cards.push(card(
            CardId::Loaner,
            &rules.loaner.name,
            CardState::Loaner,
            &l,
        ));
    }
    let can_assemble = world
        .get_resource::<Inventory>()
        .is_some_and(|inv| frame_item(inv, rules).is_some());
    RosterView {
        mode,
        cards,
        held: (g.held(), rules.capacity(SOLO_TIER)),
        can_assemble,
        message,
        // Filled in by GameUi from the player's bindings.
        repair_key: String::new(),
    }
}

/// The store the roster's ops go to, when the garage goes through it
/// (FATE-136, [`StoreMode`]).
pub type Store<'a> = Option<&'a mut dyn MetaCall>;

/// Runs a garage op on the world's [`Garage`] and [`Inventory`]: through
/// the solo store when `store` is given and [`StoreMode`] is on (the two
/// are then the store's projection), else on the save's own copy.
fn run(world: &mut World, store: Store<'_>, op: &GarageOp) -> Result<Receipt, GarageError> {
    let through_store = world.get_resource::<StoreMode>().is_some_and(|m| m.0);
    if let Some(store) = store.filter(|_| through_store) {
        return through(world, store, |g| g.apply(op));
    }
    world.init_resource::<Garage>();
    world.init_resource::<Inventory>();
    world.resource_scope(|world, mut g: Mut<Garage>| {
        let mut inv = world.resource_mut::<Inventory>();
        SoloGarage {
            garage: &mut g,
            inventory: &mut inv,
            cx: context(),
        }
        .apply(op)
    })
}

fn context() -> Context<'static> {
    Context {
        rules: GarageRules::builtin(),
        lib: garage::library(),
        tier: SOLO_TIER,
    }
}

/// Runs `f` on the world's [`Garage`] and [`Inventory`] through the solo
/// store, as the store's projection (FATE-136).
fn through<R>(
    world: &mut World,
    store: &mut dyn MetaCall,
    f: impl FnOnce(&mut StoreGarage<'_>) -> R,
) -> R {
    world.init_resource::<Garage>();
    world.init_resource::<Inventory>();
    let local = fate_game::inventory_store::local(world);
    world.resource_scope(|world, mut g: Mut<Garage>| {
        let mut inv = world.resource_mut::<Inventory>();
        f(&mut StoreGarage {
            garage: &mut g,
            inventory: &mut inv,
            cx: context(),
            store,
            keys: Keys::solo(),
            local,
        })
    })
}

/// Picks parts for an Assemble from the inventory: for each mount of the
/// frame's vehicle, an item of the stock part's kind (the stock part
/// itself first), each item at most once. Mounts with nothing that fits
/// stay empty; Assemble refuses a needed one.
fn assemble_parts(inv: &Inventory, def: &VehicleDef) -> Vec<(String, u64)> {
    let lib = garage::library();
    let kind = |id: &str| lib.part(id).map(|p| p.kind);
    let mut used = Vec::new();
    let mut out = Vec::new();
    for m in &def.mounts {
        let want = kind(&m.part);
        if want == Some(PartKind::WeaponMount) {
            continue;
        }
        let pick = inv
            .items
            .iter()
            .filter(|i| !used.contains(&i.instance_id))
            .filter(|i| kind(&i.archetype) == want)
            .min_by_key(|i| i.archetype != m.part);
        if let Some(i) = pick {
            used.push(i.instance_id);
            out.push((m.anchor.clone(), i.instance_id));
        }
    }
    out
}

/// Carries out `event` on the world; `v` is the vehicle on the pad (the
/// player's). Returns the message to show, or why it was refused.
pub fn apply(
    world: &mut World,
    v: usize,
    event: &RosterEvent,
    store: Store<'_>,
) -> Result<String, String> {
    let err = |e: GarageError| e.to_string();
    match event {
        RosterEvent::Focus(CardId::Owned(id)) => {
            if world
                .get_resource::<Garage>()
                .and_then(|g| g.get(*id))
                .is_some_and(|r| r.state != VehicleState::Ok)
            {
                // A wreck stays where it is in the list; the pad keeps the
                // last drivable vehicle.
                return Ok(String::new());
            }
            garage::swap_in(world, v, Selected::Owned(*id)).map_err(|e| e.to_string())?;
            Ok(String::new())
        }
        RosterEvent::Focus(CardId::Loaner) => {
            garage::swap_in(world, v, Selected::Loaner).map_err(|e| e.to_string())?;
            Ok(String::new())
        }
        RosterEvent::Parts(_) => Ok(String::new()),
        RosterEvent::Rename(id, name) => {
            run(
                world,
                store,
                &GarageOp::Rename {
                    vehicle: *id,
                    name: name.clone(),
                },
            )
            .map_err(err)?;
            Ok(format!("Renamed to {}", name.trim()))
        }
        RosterEvent::Assemble => {
            let rules = GarageRules::builtin();
            let (frame, parts, vehicle) = {
                let inv = world.get_resource::<Inventory>().ok_or("no inventory")?;
                let frame = frame_item(inv, rules).ok_or("no frame in the inventory")?;
                let archetype = inv
                    .items
                    .iter()
                    .find(|i| i.instance_id == frame)
                    .map(|i| i.archetype.clone())
                    .unwrap_or_default();
                let def = roster::vehicle_for_frame(rules, &archetype).ok_or("not a frame")?;
                let mut parts = assemble_parts(inv, &def);
                parts.retain(|(_, id)| *id != frame);
                (frame, parts, class_name(&def))
            };
            let name = format!("New {vehicle}");
            let r = run(world, store, &GarageOp::Assemble { frame, parts, name }).map_err(err)?;
            Ok(match r {
                Receipt::Assembled(id) => format!("Assembled vehicle {id}"),
                _ => "Assembled".into(),
            })
        }
        RosterEvent::Pick(id) => {
            let (choice, selected) = match id {
                CardId::Owned(i) => (Choice::Vehicle(*i), Selected::Owned(*i)),
                CardId::Loaner => (Choice::Loaner, Selected::Loaner),
            };
            run(world, store, &GarageOp::Select(choice)).map_err(err)?;
            garage::swap_in(world, v, selected).map_err(|e| e.to_string())?;
            let name = match selected {
                Selected::Owned(i) => world
                    .resource::<Garage>()
                    .get(i)
                    .map(|r| r.name.clone())
                    .unwrap_or_default(),
                Selected::Loaner => GarageRules::builtin().loaner.name.clone(),
            };
            Ok(format!("{name} is locked for this run"))
        }
        RosterEvent::BreakDown(id) => {
            let name = world
                .get_resource::<Garage>()
                .and_then(|g| g.get(*id))
                .map(|r| r.name.clone())
                .unwrap_or_default();
            let r = run(world, store, &GarageOp::BreakDown { vehicle: *id }).map_err(err)?;
            Ok(match r {
                Receipt::BrokenDown(b) => format!(
                    "Broke down {name}: {} parts and {:.1} kg of scrap steel",
                    b.parts.len(),
                    b.steel as f32 / 1000.0
                ),
                _ => format!("Broke down {name}"),
            })
        }
        RosterEvent::Repair(id) => {
            let through_store = world.get_resource::<StoreMode>().is_some_and(|m| m.0);
            // The pad's latest damage into the record first (the vehicle
            // on the pad is the focused one).
            garage::sync_to_garage(world, v);
            let (name, parts, bill) = {
                let rec = world
                    .get_resource::<Garage>()
                    .and_then(|g| g.get(*id))
                    .ok_or("no such vehicle")?;
                let (parts, bill) = repairable(through_store, rec);
                (rec.name.clone(), parts, bill)
            };
            if parts.is_empty() {
                return Err("nothing to repair".into());
            }
            // A part the store refuses stops the run, but the parts before
            // it are repaired and paid: the pad and the record take them
            // either way, so a later sync cannot write the old wear back.
            let mut done = 0usize;
            let result = match store.filter(|_| through_store) {
                Some(store) => {
                    let r = through(world, store, |g| {
                        for (_, i) in &parts {
                            g.repair(i.instance_id)?;
                            done += 1;
                        }
                        Ok(())
                    });
                    // The store's record is the truth: the pad follows it.
                    garage::load_condition(world, v);
                    r.map_err(err)
                }
                None => {
                    let mut r = Ok(());
                    for (anchor, _) in &parts {
                        if let Err(e) = garage::repair_part(world, v, anchor) {
                            r = Err(e.to_string());
                            break;
                        }
                        done += 1;
                    }
                    garage::sync_to_garage(world, v);
                    r
                }
            };
            let n = parts.len();
            if let Err(e) = result {
                return Err(format!(
                    "Repaired {done} of {n} parts on {name}, then refused: {e}"
                ));
            }
            let mats = MaterialDefs::builtin();
            let paid = RepairPreview {
                bill: bill
                    .iter()
                    .map(|(m, g)| {
                        (
                            mats.get(m).map_or_else(|| m.clone(), |d| d.name.clone()),
                            *g,
                        )
                    })
                    .collect(),
                ..Default::default()
            };
            Ok(format!(
                "Repaired {n} part{} on {name} for {}",
                if n == 1 { "" } else { "s" },
                paid.bill_line()
            ))
        }
        RosterEvent::Turn(..) | RosterEvent::Zoom(_) | RosterEvent::Close => Ok(String::new()),
    }
}

#[cfg(test)]
mod tests {
    //! The FATE-98 UI flow, driven headless through the real screens with
    //! scripted input: fit tyres on the parts screen and see the stats
    //! change, then pick a vehicle for a mission on the roster.

    use super::*;
    use fate_game::garage::GarageId;
    use fate_game::items::{ItemInstance, Rarity};
    use fate_game::scenarios::{self, Scenario};
    use fate_game::vehicle::Vehicles;
    use fate_ui::garage::{GarageEvent, GarageScreen};
    use fate_ui::input::ActionState;
    use fate_ui::roster::RosterScreen;
    use fate_ui::settings::Action;

    fn press(a: Action) -> ActionState {
        let mut s = ActionState::default();
        s.pressed.insert(a);
        s
    }

    fn item(archetype: &str, rarity: Rarity) -> ItemInstance {
        ItemInstance {
            instance_id: 0,
            archetype: archetype.into(),
            rarity,
            perks: Vec::new(),
            health: 1.0,
            flags: 0,
        }
    }

    /// `test.garage`: the pickup at the workbench, a garage of the pickup
    /// (1), a sedan (2) and a wrecked van (3), and mud tyres to fit.
    fn scene() -> fate_core::App {
        let mut app = fate_core::App::new();
        scenarios::GaragePad(false).build(&mut app, 1);
        app.step_ticks(30);
        app
    }

    #[test]
    fn fit_tyres_see_the_stats_change_then_pick_a_vehicle_for_a_mission() {
        let mut app = scene();
        let w = &mut app.world;

        // 1. The parts screen: reach the Tyres slot and fit mud tyres.
        let view = super::super::garage_view::build(w, 0, None, &mut Default::default())
            .expect("garage view");
        let grip_before = view
            .stats
            .iter()
            .find(|r| r.name == "Traction")
            .map(|r| r.score)
            .expect("traction");
        let mut parts = GarageScreen::default();
        parts.focus_slot(&view, "tire");
        let mut events = parts.handle(&press(Action::MenuAccept), &view);
        // The fan opens on the first card; take the mud tyres.
        let slot = view.slots.iter().find(|s| s.key == "tire").unwrap();
        let mud = slot
            .options
            .iter()
            .position(|c| c.archetype == "tire.mud")
            .expect("mud tyres offered");
        // In the fan, the next card is towards the vehicle: left from the
        // right column.
        let inward = if slot.column == fate_ui::garage::Column::Right {
            Action::MenuLeft
        } else {
            Action::MenuRight
        };
        for _ in 0..mud {
            events.extend(parts.handle(&press(inward), &view));
        }
        events.extend(parts.handle(&press(Action::MenuAccept), &view));
        let (key, card) = events
            .iter()
            .find_map(|e| match e {
                GarageEvent::Equip { slot, card } => Some((slot.clone(), card.clone())),
                _ => None,
            })
            .expect("an equip from the screen");
        super::super::garage_view::equip(w, 0, &key, &card).expect("fits");
        let after = super::super::garage_view::build(w, 0, None, &mut Default::default()).unwrap();
        let grip_after = after
            .stats
            .iter()
            .find(|r| r.name == "Traction")
            .map(|r| r.score)
            .unwrap();
        assert!(
            grip_after > grip_before,
            "traction {grip_before} -> {grip_after}"
        );

        // 2. The roster in pick mode: the wreck can't go; take the pickup.
        let mode = RosterMode::Pick {
            activity: "Running Water".into(),
        };
        let mut roster = RosterScreen::default();
        let view = build(w, mode.clone(), None);
        assert_eq!(view.cards.len(), 3, "no loaner while a vehicle can go");
        let wreck = view
            .cards
            .iter()
            .position(|c| c.state == CardState::Wrecked)
            .unwrap();
        roster.focus = wreck;
        for e in roster.handle(&press(Action::MenuAccept), &view) {
            assert!(!matches!(e, RosterEvent::Pick(_)), "picked a wreck");
            apply(w, 0, &e, None).unwrap();
        }
        roster.focus = 0;
        let mut picked = None;
        for e in roster.handle(&press(Action::MenuAccept), &view) {
            let msg = apply(w, 0, &e, None).unwrap();
            if let RosterEvent::Pick(id) = e {
                picked = Some((id, msg));
            }
        }
        let (id, msg) = picked.expect("picked");
        assert_eq!(id, CardId::Owned(1));
        assert!(msg.contains("locked"), "{msg}");
        let g = w.resource::<Garage>();
        assert_eq!(g.locked, Some(Selected::Owned(1)));
        // The mud tyres went with it: the garage record has them.
        let rec = g.get(1).unwrap();
        assert_eq!(rec.loadout.part_at("ANCHOR_wheel_fl"), Some("tire.mud"));
        // And the pad holds the picked vehicle.
        let e = w.resource::<Vehicles>().0[0].entity;
        assert_eq!(w.get::<GarageId>(e), Some(&GarageId(1)));
    }

    /// FATE-46: a wreck's card shows what breaking it down gives back, sits
    /// after the vehicles that can go, and breaks down on the second press.
    /// Wears the pad vehicle's parts whose id starts with `prefix` to
    /// `frac` of their health.
    fn wear(w: &mut World, prefix: &str, frac: f32) {
        let parts: Vec<Entity> = {
            let e = &w.resource::<Vehicles>().0[0];
            e.assembly
                .parts
                .iter()
                .zip(&e.parts)
                .filter(|(p, _)| p.part_id.starts_with(prefix))
                .map(|(_, pe)| *pe)
                .collect()
        };
        assert!(!parts.is_empty(), "no {prefix} parts");
        for pe in parts {
            let mut h = w.get_mut::<fate_game::vehicle::PartHealth>(pe).unwrap();
            h.current = h.max * frac;
        }
    }

    /// FATE-98: Repair on the roster card. With an empty inventory the card
    /// says what it needs; with the materials, R once shows the bill and R
    /// again repairs every repairable part (here at the workbench, the
    /// headless path), pays the bill and leaves the rest listed as not
    /// repairable.
    #[test]
    fn repair_shows_the_bill_then_repairs_on_the_second_press() {
        let mut app = scene();
        let w = &mut app.world;
        wear(w, "tire.", 0.45);
        wear(w, "engine.", 0.5);
        let mut roster = RosterScreen::default();
        let view = build(w, RosterMode::Manage, None);
        // The focus event puts the pad's wear into its record.
        for e in roster.handle(&ActionState::default(), &view) {
            apply(w, 0, &e, None).unwrap();
        }
        let id = match roster.focused(&view).unwrap().id {
            CardId::Owned(id) => id,
            CardId::Loaner => panic!("the loaner"),
        };
        w.resource_mut::<Inventory>().materials.clear();
        let view = build(w, RosterMode::Manage, None);
        let r = roster
            .focused(&view)
            .unwrap()
            .repair
            .clone()
            .expect("a preview");
        assert!(!r.parts.is_empty(), "the tyres can be repaired");
        assert!(
            r.parts.iter().all(|(_, c)| (*c - 0.45).abs() < 1e-3),
            "{r:?}"
        );
        let engine_locked = fate_game::craft::repair_cost(
            &w.resource::<Garage>()
                .get(id)
                .unwrap()
                .loadout
                .fitted
                .values()
                .find(|i| i.archetype.starts_with("engine."))
                .unwrap()
                .archetype,
            0.5,
        )
        .is_err();
        assert_eq!(!r.locked.is_empty(), engine_locked, "{r:?}");
        // Each locked part says why (FATE-53 QA).
        assert!(r.locked.iter().all(|(_, why)| !why.is_empty()), "{r:?}");
        assert!(
            r.blocked().is_some_and(|b| b.starts_with("needs ")),
            "{:?}",
            r.blocked()
        );
        // Nothing happens while it is short.
        assert!(
            roster
                .handle(&press(Action::AbilitySurge), &view)
                .is_empty()
        );
        assert_eq!(roster.confirm_repair, None);
        // With the materials: once to see the bill, again to repair.
        let bill: Vec<(String, u32)> = {
            let rec = w.resource::<Garage>().get(id).unwrap();
            super::repairable(false, rec).1
        };
        for (m, g) in &bill {
            w.resource_mut::<Inventory>()
                .materials
                .insert(m.clone(), g + 100);
        }
        let view = build(w, RosterMode::Manage, None);
        assert_eq!(
            roster
                .focused(&view)
                .unwrap()
                .repair
                .as_ref()
                .unwrap()
                .blocked(),
            None
        );
        assert!(
            roster
                .handle(&press(Action::AbilitySurge), &view)
                .is_empty()
        );
        assert_eq!(roster.confirm_repair, Some(id));
        let events = roster.handle(&press(Action::AbilitySurge), &view);
        assert_eq!(events, vec![RosterEvent::Repair(id)]);
        let msg = apply(w, 0, &events[0], None).unwrap();
        assert!(msg.starts_with("Repaired "), "{msg}");
        // Every bill line paid, the tyres whole on the pad and in the record.
        for (m, _) in &bill {
            assert_eq!(w.resource::<Inventory>().grams(m), 100, "{m}");
        }
        let rec = w.resource::<Garage>().get(id).unwrap();
        for i in rec.loadout.fitted.values() {
            if i.archetype.starts_with("tire.") {
                assert!(i.health > 0.999, "{}: {}", i.archetype, i.health);
            }
        }
        let view = build(w, RosterMode::Manage, None);
        let r = roster.focused(&view).unwrap().repair.clone().unwrap();
        assert!(r.parts.is_empty(), "{r:?}");
        assert_eq!(
            r.blocked().as_deref(),
            Some(if engine_locked {
                "not repairable: no repair bill"
            } else {
                "nothing to repair"
            })
        );
    }

    /// The solo store, refusing the `nth` Repair call (1-based).
    struct RefuseRepair {
        inner: super::super::solo_meta::SoloMeta,
        nth: u32,
        seen: u32,
    }

    impl MetaCall for RefuseRepair {
        fn next_req(&mut self) -> fate_meta::RequestId {
            self.inner.next_req()
        }

        fn call(
            &mut self,
            call: fate_meta::wire::Call,
        ) -> Result<fate_meta::wire::Reply, fate_meta::MetaError> {
            if matches!(call, fate_meta::wire::Call::Repair { .. }) {
                self.seen += 1;
                if self.seen == self.nth {
                    return Err(fate_meta::MetaError::InsufficientMaterials);
                }
            }
            self.inner.call(call)
        }
    }

    /// FATE-98 review: in store mode, a part the store refuses partway
    /// through keeps the repairs before it. The first part stays repaired
    /// and charged once, on the pad and in the record, and a later sync
    /// does not write its old wear back.
    #[test]
    fn a_refused_part_keeps_the_repairs_before_it() {
        let mut app = scene();
        let w = &mut app.world;
        let mut meta = RefuseRepair {
            inner: super::super::solo_meta::SoloMeta::open(
                Box::new(fate_meta_memory::persist::MemoryStorage::default()),
                "fate98-repair",
            )
            .expect("the solo store"),
            nth: 2,
            seen: 0,
        };
        // Import the scene's garage, its tyres worn to 45%, and enough
        // materials for every bill.
        for v in &mut w.resource_mut::<Garage>().vehicles {
            for i in v.loadout.fitted.values_mut() {
                if i.archetype.starts_with("tire.") {
                    i.health = 0.45;
                }
            }
        }
        let mut inv = w.resource::<Inventory>().clone();
        for m in &MaterialDefs::builtin().materials {
            inv.materials.insert(m.id.clone(), 20_000);
        }
        let imp = store::solo_import(Keys::solo(), w.resource::<Garage>(), &inv, 5_000_000);
        meta.inner.import(&imp).expect("import");
        w.insert_resource(StoreMode(true));
        fate_game::inventory_store::refresh_world(w, &mut meta).expect("refresh");
        // The store's starter pickup, with its worn street tyres.
        let id = w
            .resource::<Garage>()
            .vehicles
            .iter()
            .find(|v| super::repairable(true, v).0.len() >= 2)
            .map(|v| v.id)
            .expect("a store vehicle with two parts to repair");
        apply(
            w,
            0,
            &RosterEvent::Focus(CardId::Owned(id)),
            Some(&mut meta),
        )
        .unwrap();
        let (parts, _) = super::repairable(true, w.resource::<Garage>().get(id).unwrap());
        let first = store::repair_bill(&parts[0].1).expect("a bill");
        let before = w.resource::<Inventory>().materials.clone();
        let e = apply(w, 0, &RosterEvent::Repair(id), Some(&mut meta)).unwrap_err();
        assert!(e.starts_with("Repaired 1 of "), "{e}");
        let health = |w: &World, anchor: &str| {
            w.resource::<Garage>().get(id).unwrap().loadout.fitted[anchor].health
        };
        assert!(health(w, &parts[0].0) > 0.999, "the first part is repaired");
        assert!(health(w, &parts[1].0) < WHOLE, "the refused part is not");
        // Charged once: exactly the first part's bill.
        let inv = w.resource::<Inventory>();
        for (m, g) in &first {
            assert_eq!(
                before.get(m).copied().unwrap_or(0) - inv.grams(m),
                *g,
                "{m}"
            );
        }
        // The pad took the repair, so a sync keeps it.
        let pad = garage::loadout_from_world(w, 0).unwrap();
        assert!(pad.fitted[&parts[0].0].health > 0.999, "the pad");
        garage::sync_to_garage(w, 0);
        assert!(health(w, &parts[0].0) > 0.999, "kept after a sync");
    }

    /// FATE-98: the roster's cached view is the built one, is reused while
    /// nothing it reads changed (the sim stepping included: scavenging marks
    /// the inventory changed every tick), and is rebuilt after a garage op,
    /// a material change, a store mode change or a new message.
    #[test]
    fn the_cached_view_follows_every_change() {
        let mut app = scene();
        // Past the scene's opening craft (it spends materials).
        app.step_ticks(300);
        let mut cache = ViewCache::default();
        let m = RosterMode::Manage;
        let first = build_cached(&mut app.world, &mut cache, m.clone(), None);
        assert_eq!(first, build(&app.world, m.clone(), None));
        let key = |c: &ViewCache| c.0.as_ref().map(|(k, _)| k.clone());
        let k0 = key(&cache);
        app.step_ticks(5);
        build_cached(&mut app.world, &mut cache, m.clone(), None);
        assert_eq!(key(&cache), k0, "stepping the sim reuses the view");
        // A garage op.
        apply(
            &mut app.world,
            0,
            &RosterEvent::Rename(1, "Rusty".into()),
            None,
        )
        .unwrap();
        let v = build_cached(&mut app.world, &mut cache, m.clone(), None);
        assert!(v.cards.iter().any(|c| c.name == "Rusty"));
        assert_eq!(v, build(&app.world, m.clone(), None));
        // A material change (the repair bills' shortfall).
        app.world
            .resource_mut::<Inventory>()
            .materials
            .insert("mat.rubber".into(), 12_345);
        let k1 = key(&cache);
        let v = build_cached(&mut app.world, &mut cache, m.clone(), None);
        assert_ne!(key(&cache), k1);
        assert_eq!(v, build(&app.world, m.clone(), None));
        // A spare part changed in place: same count, same next id.
        let k2 = key(&cache);
        {
            let mut inv = app.world.resource_mut::<Inventory>();
            let spare = inv.items.first_mut().expect("a spare part in test.garage");
            spare.health = if spare.health > 0.5 { 0.25 } else { 0.75 };
        }
        build_cached(&mut app.world, &mut cache, m.clone(), None);
        assert_ne!(
            key(&cache),
            k2,
            "an in-place change to a spare refreshes the view"
        );
        // Store mode, and a message.
        app.world.insert_resource(StoreMode(true));
        let v = build_cached(&mut app.world, &mut cache, m.clone(), None);
        assert_eq!(v, build(&app.world, m.clone(), None));
        let v = build_cached(&mut app.world, &mut cache, m.clone(), Some("hi".into()));
        assert_eq!(v.message.as_deref(), Some("hi"));
    }

    #[test]
    fn a_wreck_previews_and_breaks_down_from_the_roster() {
        let mut app = scene();
        let w = &mut app.world;
        let anchor = {
            let mut g = w.resource_mut::<Garage>();
            let a = g
                .get(1)
                .unwrap()
                .loadout
                .fitted
                .keys()
                .next()
                .cloned()
                .unwrap();
            g.record_wreck(1, &[(a.clone(), 500)]);
            a
        };
        let view = build(w, RosterMode::Manage, None);
        // Wrecks come after every vehicle that can go.
        let first_wreck = view
            .cards
            .iter()
            .position(|c| c.state == CardState::Wrecked)
            .unwrap();
        assert!(
            view.cards[first_wreck..]
                .iter()
                .all(|c| c.state == CardState::Wrecked)
        );
        let at = view
            .cards
            .iter()
            .position(|c| c.id == CardId::Owned(1))
            .unwrap();
        let last = &view.cards[at];
        assert_eq!(last.state, CardState::Wrecked);
        let b = last.breakdown.as_ref().expect("a preview");
        assert!(b.steel_kg > 0.0);
        // The damaged part loses its 500; every other part the 300 minimum.
        let fitted = w
            .resource::<Garage>()
            .get(1)
            .unwrap()
            .loadout
            .fitted
            .clone();
        assert_eq!(b.parts.len(), fitted.len());
        let i = fitted.keys().position(|k| *k == anchor).unwrap();
        assert!((b.parts[i].1 - b.parts[i].2 - 0.5).abs() < 1e-4 || b.parts[i].2 == 0.0);
        // Enter twice on the wreck: broken down.
        let mut roster = RosterScreen {
            focus: at,
            ..Default::default()
        };
        let mut msg = String::new();
        for _ in 0..2 {
            for e in roster.handle(&press(Action::MenuAccept), &view) {
                let m = apply(w, 0, &e, None).unwrap();
                if matches!(e, RosterEvent::BreakDown(_)) {
                    msg = m;
                }
            }
        }
        assert!(msg.contains("scrap steel"), "{msg}");
        assert_eq!(
            w.resource::<Garage>().get(1).unwrap().state,
            VehicleState::BrokenDown
        );
        let view = build(w, RosterMode::Manage, None);
        assert!(view.cards.iter().all(|c| c.id != CardId::Owned(1)));
    }

    #[test]
    fn the_loaner_is_offered_only_when_nothing_can_go_and_comes_out_scrap() {
        let mut app = scene();
        let w = &mut app.world;
        {
            let mut g = w.resource_mut::<Garage>();
            for id in [1, 2] {
                g.record_wreck(id, &[]);
            }
        }
        let view = build(
            w,
            RosterMode::Pick {
                activity: "Running Water".into(),
            },
            None,
        );
        let loaner = view
            .cards
            .iter()
            .position(|c| c.id == CardId::Loaner)
            .expect("loaner offered");
        let c = &view.cards[loaner];
        assert!(c.condition < 0.5 && c.condition > 0.35, "{}", c.condition);
        assert!(c.mounts.iter().all(|(_, w)| w.is_none()), "unarmed");
        apply(w, 0, &RosterEvent::Pick(CardId::Loaner), None).expect("loaner");
        let e = w.resource::<Vehicles>().0[0].entity;
        assert!(w.get::<fate_game::garage::Finish>(e).is_some());
        assert!(w.get::<GarageId>(e).is_none());
    }

    #[test]
    fn focus_swaps_the_pad_and_writes_the_last_vehicle_back() {
        let mut app = scene();
        let w = &mut app.world;
        apply(w, 0, &RosterEvent::Focus(CardId::Owned(2)), None).unwrap();
        let e = w.resource::<Vehicles>().0[0].entity;
        assert_eq!(w.get::<GarageId>(e), Some(&GarageId(2)));
        assert_eq!(
            w.get::<fate_game::vehicle::Vehicle>(e).unwrap().id,
            "vehicle.sedan"
        );
        // The wreck does not come onto the pad.
        apply(w, 0, &RosterEvent::Focus(CardId::Owned(3)), None).unwrap();
        let e = w.resource::<Vehicles>().0[0].entity;
        assert_eq!(w.get::<GarageId>(e), Some(&GarageId(2)));
        // Rename through the op.
        let msg = apply(w, 0, &RosterEvent::Rename(2, " Blue ".into()), None).unwrap();
        assert_eq!(msg, "Renamed to Blue");
        assert_eq!(w.resource::<Garage>().get(2).unwrap().name, "Blue");
        assert!(apply(w, 0, &RosterEvent::Rename(2, String::new()), None).is_err());
    }

    #[test]
    fn assemble_builds_from_a_frame_and_parts_in_the_inventory() {
        let mut app = scene();
        let w = &mut app.world;
        let def = fate_game::content::vehicle("vehicle.sedan").unwrap();
        {
            let mut inv = w.resource_mut::<Inventory>();
            inv.add_item(item("frame.sedan", Rarity::Common));
            for m in &def.mounts {
                inv.add_item(item(&m.part, Rarity::Common));
            }
        }
        let view = build(w, RosterMode::Manage, None);
        assert!(view.can_assemble);
        let msg = apply(w, 0, &RosterEvent::Assemble, None).expect("assembles");
        assert!(msg.starts_with("Assembled"), "{msg}");
        let g = w.resource::<Garage>();
        assert_eq!(g.vehicles.len(), 4);
        let new = g.vehicles.last().unwrap();
        assert_eq!(new.loadout.vehicle, "vehicle.sedan");
        assert_eq!(new.name, "New Car");
    }
}
