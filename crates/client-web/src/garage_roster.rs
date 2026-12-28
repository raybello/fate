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
use fate_game::garage::store::{Keys, MetaCall, StoreGarage, StoreMode};
use fate_game::garage::{
    self, Choice, Garage, GarageError, GarageOp, GarageRules, GarageStore, Loadout, Receipt,
    Selected, SoloGarage, VehicleState,
};
use fate_game::items::Inventory;
use fate_sim::vehicle::{PartKind, VehicleDef};
use fate_ui::roster::{
    BreakdownPreview, CardId, CardState, RosterEvent, RosterMode, RosterView, VehicleCard,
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

fn card(id: CardId, name: &str, state: CardState, l: &Loadout) -> VehicleCard {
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
            if state == CardState::Wrecked {
                c.breakdown = preview(g, v.id);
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
    }
}

/// The store the roster's ops go to, when the garage goes through it
/// (FATE-136, [`StoreMode`]).
pub type Store<'a> = Option<&'a mut dyn MetaCall>;

/// Runs a garage op on the world's [`Garage`] and [`Inventory`]: through
/// the solo store when `store` is given and [`StoreMode`] is on (the two
/// are then the store's projection), else on the save's own copy.
fn run(world: &mut World, store: Store<'_>, op: &GarageOp) -> Result<Receipt, GarageError> {
    world.init_resource::<Garage>();
    world.init_resource::<Inventory>();
    let through_store = world.get_resource::<StoreMode>().is_some_and(|m| m.0);
    let local = fate_game::inventory_store::local(world);
    world.resource_scope(|world, mut g: Mut<Garage>| {
        let mut inv = world.resource_mut::<Inventory>();
        let cx = Context {
            rules: GarageRules::builtin(),
            lib: garage::library(),
            tier: SOLO_TIER,
        };
        match store.filter(|_| through_store) {
            Some(store) => StoreGarage {
                garage: &mut g,
                inventory: &mut inv,
                cx,
                store,
                keys: Keys::solo(),
                local,
            }
            .apply(op),
            None => SoloGarage {
                garage: &mut g,
                inventory: &mut inv,
                cx,
            }
            .apply(op),
        }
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
