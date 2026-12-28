//! FATE-98: the garage model and the fitting rules. Every rule is checked
//! through the ops ([`garage::roster::apply`]), with no UI in the way: what
//! a client that skips the garage screen would send.

use bevy_ecs::system::RunSystemOnce;
use fate_core::{App, Vec3};
use fate_game::content;
use fate_game::garage::roster::{self, Context};
use fate_game::garage::{
    Choice, FitError, Garage, GarageError, GarageId, GarageOp, GarageRules, GarageStore, Loadout,
    Receipt, Selected, SoloGarage, VehicleState, fitting, validate_fit,
};
use fate_game::items::{Inventory, ItemInstance, Rarity, item_flags};
use fate_game::physics::{self, Physics};
use fate_game::save::SaveFile;
use fate_game::vehicle::{self, Vehicles};
use fate_sim::vehicle::{PartKind, PartLibrary, VehicleDef, WeaponMountDef};
use fate_sim::{
    BodyDesc, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape, groups,
};

/// A light weapon for the tests: FATE-49 adds the real ones.
const TEST_MG: &str = r#"(
    version: 1,
    id: "weapon.test_mg_light",
    kind: WeaponMount,
    mesh: "prim:box(0.1,0.1,0.3)",
    mass: 18.0,
    inertia_scale: 1.0,
    health: 400.0,
    anchors: [],
    attach: (0.0, -0.1, 0.0),
    perk_slots: 1,
)"#;

fn lib() -> PartLibrary {
    let mut lib = content::library().expect("parts");
    lib.add_parts([("test/weapon_test_mg_light.ron", TEST_MG)])
        .expect("test weapon");
    lib
}

fn rules() -> &'static GarageRules {
    GarageRules::builtin()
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

fn base(id: &str) -> VehicleDef {
    content::vehicle(id).expect("vehicle")
}

/// A garage with one stock vehicle `id`, and an empty inventory.
fn one(id: &str) -> (Garage, Inventory, u64) {
    let lib = lib();
    let mut g = Garage::default();
    let mut inv = Inventory::default();
    let v = roster::grant_stock(
        &mut g,
        &mut inv,
        Context {
            rules: rules(),
            lib: &lib,
            tier: 0,
        },
        "Old Faithful",
        id,
    )
    .expect("grant");
    (g, inv, v)
}

fn stock(id: &str) -> Loadout {
    Loadout::stock(&base(id), None)
}

fn op(
    g: &mut Garage,
    inv: &mut Inventory,
    lib: &PartLibrary,
    o: GarageOp,
) -> Result<Receipt, GarageError> {
    let mut store = SoloGarage {
        garage: g,
        inventory: inv,
        cx: Context {
            rules: rules(),
            lib,
            tier: 0,
        },
    };
    store.apply(&o)
}

fn equip(anchor: &str, vehicle: u64, item: u64) -> GarageOp {
    GarageOp::Equip {
        vehicle,
        anchor: anchor.into(),
        item,
    }
}

#[test]
fn the_rules_load_and_capacity_grows_with_tier() {
    let r = rules();
    assert_eq!(r.capacity(0), 6);
    assert_eq!(r.capacity(1), 8);
    assert_eq!(r.capacity(3), 12);
    assert!(
        content::vehicle(&r.loaner.vehicle).is_ok(),
        "loaner vehicle"
    );
    for c in &r.construction {
        assert!(
            base(c).weapon_mounts.is_empty(),
            "{c} is construction but has weapon mounts"
        );
    }
}

#[test]
fn every_stock_vehicle_is_within_its_frame_rating() {
    let lib = lib();
    for (p, t) in content::VEHICLES {
        let d = VehicleDef::parse(t, p).expect("vehicle");
        let kg = Loadout::stock(&d, None).carried_kg(&lib);
        let rating = fitting::rating_kg(rules(), &lib, &d);
        assert!(kg <= rating, "{}: {kg} kg over {rating} kg", d.id);
    }
}

#[test]
fn equip_swaps_a_part_and_returns_the_stock_one() {
    let lib = lib();
    let (mut g, mut inv, v) = one("vehicle.pickup_4x4_art");
    let mud = inv.add_item(item("tire.mud", Rarity::Rare));
    let r = op(&mut g, &mut inv, &lib, equip("ANCHOR_wheel_fl", v, mud)).expect("fits");
    let Receipt::Returned(back) = r else {
        panic!("{r:?}")
    };
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].archetype, "tire.all_terrain");
    assert_eq!(back[0].rarity, Rarity::Common);
    let fitted = &g.get(v).unwrap().loadout.fitted["ANCHOR_wheel_fl"];
    assert_eq!(fitted.archetype, "tire.mud");
    assert_eq!(fitted.rarity, Rarity::Rare, "keeps its rarity");
    assert_ne!(fitted.flags & item_flags::EQUIPPED, 0);
    assert!(
        inv.items.iter().all(|i| i.instance_id != mud),
        "left the inventory"
    );
    let def = g.get(v).unwrap().def().expect("def");
    let m = def
        .mounts
        .iter()
        .find(|m| m.anchor == "ANCHOR_wheel_fl")
        .unwrap();
    assert_eq!(m.part, "tire.mud", "the def assembles with it");
}

#[test]
fn a_bypassed_ui_meets_every_fitting_rule() {
    let lib = lib();
    let (mut g, mut inv, v) = one("vehicle.pickup_4x4_art");
    // Kind: a tyre item on the engine mount.
    let t = inv.add_item(item("tire.mud", Rarity::Common));
    let e = op(&mut g, &mut inv, &lib, equip("ANCHOR_engine", v, t)).unwrap_err();
    assert!(
        matches!(
            e,
            GarageError::Fit(FitError::WrongKind {
                wants: PartKind::Engine,
                ..
            })
        ),
        "{e:?}"
    );
    // Mount size: a heavy weapon on the light hood mount.
    let h = inv.add_item(item("mount.heavy_bed", Rarity::Common));
    let e = op(&mut g, &mut inv, &lib, equip("ANCHOR_mount_hood", v, h)).unwrap_err();
    assert!(
        matches!(e, GarageError::Fit(FitError::WrongSize { .. })),
        "{e:?}"
    );
    // A part on a weapon mount.
    let e = op(&mut g, &mut inv, &lib, equip("ANCHOR_mount_hood", v, t)).unwrap_err();
    assert!(
        matches!(
            e,
            GarageError::Fit(FitError::WrongKind {
                wants: PartKind::WeaponMount,
                ..
            })
        ),
        "{e:?}"
    );
    // No such mount.
    let e = op(&mut g, &mut inv, &lib, equip("ANCHOR_mount_roof", v, h)).unwrap_err();
    assert!(matches!(e, GarageError::Fit(FitError::NoMount(_))), "{e:?}");
    // Exotic limits: one exotic part, then a second is refused.
    let x1 = inv.add_item(item("tire.mud", Rarity::Exotic));
    let x2 = inv.add_item(item("tire.mud", Rarity::Exotic));
    op(&mut g, &mut inv, &lib, equip("ANCHOR_wheel_fl", v, x1)).expect("first exotic");
    let e = op(&mut g, &mut inv, &lib, equip("ANCHOR_wheel_fr", v, x2)).unwrap_err();
    assert_eq!(e, GarageError::Fit(FitError::ExoticParts(1)));
    // One exotic weapon besides the exotic part is fine; a second is not.
    let w1 = inv.add_item(item("weapon.test_mg_light", Rarity::Exotic));
    let w2 = inv.add_item(item("mount.heavy_bed", Rarity::Exotic));
    op(&mut g, &mut inv, &lib, equip("ANCHOR_mount_hood", v, w1)).expect("exotic weapon");
    let e = op(&mut g, &mut inv, &lib, equip("ANCHOR_mount_bed", v, w2)).unwrap_err();
    assert_eq!(e, GarageError::Fit(FitError::ExoticWeapons(1)));
    // Frame rating: a semi's engine in the pickup.
    let big = inv.add_item(item("engine.semi_tractor", Rarity::Common));
    let e = op(&mut g, &mut inv, &lib, equip("ANCHOR_engine", v, big)).unwrap_err();
    assert!(
        matches!(e, GarageError::Fit(FitError::OverRating { .. })),
        "{e:?}"
    );
    // Nothing that was refused changed anything.
    for id in [t, h, x2, w2, big] {
        assert!(
            inv.items.iter().any(|i| i.instance_id == id),
            "item {id} kept"
        );
    }
}

#[test]
fn construction_machines_take_no_weapons_even_with_a_mount_in_their_file() {
    let lib = lib();
    let mut crane = base("vehicle.crane_k51");
    crane.weapon_mounts.push(WeaponMountDef {
        anchor: "ANCHOR_mount_roof".into(),
        size: fate_sim::vehicle::MountSize::Light,
        label: "ROOF L".into(),
        pos: None,
    });
    let e = validate_fit(
        rules(),
        &lib,
        &crane,
        &Loadout::stock(&crane, None),
        "ANCHOR_mount_roof",
        &item("weapon.test_mg_light", Rarity::Common),
    )
    .unwrap_err();
    assert!(matches!(e, FitError::NoWeapons(_)), "{e:?}");
    assert!(!rules().garageable(&crane), "never in a garage");
}

#[test]
fn weapons_go_on_and_off_the_mounts_the_vehicle_has() {
    let lib = lib();
    let (mut g, mut inv, v) = one("vehicle.sedan");
    let mg = inv.add_item(item("weapon.test_mg_light", Rarity::Rare));
    op(&mut g, &mut inv, &lib, equip("ANCHOR_mount_hood", v, mg)).expect("light on HOOD L");
    let def = g.get(v).unwrap().def().unwrap();
    assert!(
        def.mounts
            .iter()
            .any(|m| m.anchor == "ANCHOR_mount_hood" && m.part == "weapon.test_mg_light")
    );
    let r = op(
        &mut g,
        &mut inv,
        &lib,
        GarageOp::Unequip {
            vehicle: v,
            anchor: "ANCHOR_mount_hood".into(),
        },
    )
    .expect("off");
    let Receipt::Returned(back) = r else {
        panic!("{r:?}")
    };
    assert_eq!(back[0].archetype, "weapon.test_mg_light");
    assert_eq!(back[0].rarity, Rarity::Rare);
    assert_eq!(back[0].flags & item_flags::EQUIPPED, 0);
    let e = op(
        &mut g,
        &mut inv,
        &lib,
        GarageOp::Unequip {
            vehicle: v,
            anchor: "ANCHOR_mount_hood".into(),
        },
    )
    .unwrap_err();
    assert!(matches!(e, GarageError::NothingThere(_)), "{e:?}");
}

#[test]
fn needed_parts_swap_but_do_not_come_off_and_panels_do() {
    let lib = lib();
    let (mut g, mut inv, v) = one("vehicle.sedan");
    let un = |a: &str| GarageOp::Unequip {
        vehicle: v,
        anchor: a.into(),
    };
    let e = op(&mut g, &mut inv, &lib, un("ANCHOR_engine")).unwrap_err();
    assert_eq!(e, GarageError::Needed("ANCHOR_engine".into()));
    op(&mut g, &mut inv, &lib, un("ANCHOR_hood")).expect("a panel comes off");
    let def = g.get(v).unwrap().def().unwrap();
    assert!(def.mounts.iter().all(|m| m.anchor != "ANCHOR_hood"));
    assert_eq!(inv.items[0].archetype, "sedan.panel_hood");
}

/// Items for every needed mount of `id`'s file, as `(anchor, item)`.
fn needed_parts(inv: &mut Inventory, lib: &PartLibrary, id: &str) -> Vec<(String, u64)> {
    base(id)
        .mounts
        .iter()
        .filter(|m| {
            lib.part(&m.part)
                .is_some_and(|p| rules().needs.contains(&p.kind))
        })
        .map(|m| {
            (
                m.anchor.clone(),
                inv.add_item(item(&m.part, Rarity::Common)),
            )
        })
        .collect()
}

#[test]
fn assemble_builds_a_vehicle_from_a_frame_and_its_needed_parts() {
    let lib = lib();
    let mut g = Garage::default();
    let mut inv = Inventory::default();
    let frame = inv.add_item(item("frame.sedan", Rarity::Common));
    let mut parts = needed_parts(&mut inv, &lib, "vehicle.sedan");
    // Missing a tyre.
    let tyre = parts
        .iter()
        .position(|(a, _)| a == "ANCHOR_wheel_rr")
        .unwrap();
    let kept = parts.remove(tyre);
    let e = op(
        &mut g,
        &mut inv,
        &lib,
        GarageOp::Assemble {
            frame,
            parts: parts.clone(),
            name: "Bucket".into(),
        },
    )
    .unwrap_err();
    assert_eq!(e, GarageError::Missing(vec!["ANCHOR_wheel_rr".into()]));
    assert!(g.vehicles.is_empty() && inv.items.len() == parts.len() + 2);
    parts.push(kept);
    let r = op(
        &mut g,
        &mut inv,
        &lib,
        GarageOp::Assemble {
            frame,
            parts: parts.clone(),
            name: "Bucket".into(),
        },
    )
    .expect("assembles");
    let Receipt::Assembled(id) = r else {
        panic!("{r:?}")
    };
    assert!(inv.items.is_empty(), "the frame and parts went into it");
    let v = g.get(id).unwrap();
    assert_eq!(v.loadout.vehicle, "vehicle.sedan");
    assert_eq!(v.state, VehicleState::Ok);
    assert!(
        !v.loadout.fitted.contains_key("ANCHOR_hood"),
        "panels start off"
    );
    // Not a frame.
    let t = inv.add_item(item("tire.mud", Rarity::Common));
    let e = op(
        &mut g,
        &mut inv,
        &lib,
        GarageOp::Assemble {
            frame: t,
            parts: Vec::new(),
            name: "No".into(),
        },
    )
    .unwrap_err();
    assert!(matches!(e, GarageError::NotAFrame(_)), "{e:?}");
}

#[test]
fn a_full_garage_refuses_another_vehicle() {
    let lib = lib();
    let cx = Context {
        rules: rules(),
        lib: &lib,
        tier: 0,
    };
    let mut g = Garage::default();
    for i in 0..6 {
        roster::grant(&mut g, cx, &format!("Truck {i}"), stock("vehicle.sedan")).expect("room");
    }
    let e = roster::grant(&mut g, cx, "Seventh", stock("vehicle.sedan")).unwrap_err();
    assert_eq!(e, GarageError::Full(6));
    // Tier 1 has room for two more; a broken-down row takes no place.
    let cx1 = Context { tier: 1, ..cx };
    roster::grant(&mut g, cx1, "Seventh", stock("vehicle.sedan")).expect("tier 1");
    g.vehicles[0].state = VehicleState::BrokenDown;
    roster::grant(&mut g, cx1, "Eighth", stock("vehicle.sedan")).expect("freed");
}

#[test]
fn rename_checks_the_name() {
    let lib = lib();
    let (mut g, mut inv, v) = one("vehicle.sedan");
    let ren = |n: &str| GarageOp::Rename {
        vehicle: v,
        name: n.into(),
    };
    op(&mut g, &mut inv, &lib, ren("  Rust Bucket ")).expect("rename");
    assert_eq!(g.get(v).unwrap().name, "Rust Bucket");
    for bad in ["", "   ", "a\nb", &"x".repeat(25)] {
        let e = op(&mut g, &mut inv, &lib, ren(bad)).unwrap_err();
        assert!(matches!(e, GarageError::Name(_)), "{bad:?}: {e:?}");
    }
}

#[test]
fn selection_takes_exactly_one_ready_vehicle_and_locks_it() {
    let lib = lib();
    let (mut g, mut inv, v) = one("vehicle.sedan");
    let w = roster::grant(
        &mut g,
        Context {
            rules: rules(),
            lib: &lib,
            tier: 0,
        },
        "Wreck",
        stock("vehicle.panel_van"),
    )
    .unwrap();
    g.record_wreck(w, &[]);
    // A wreck cannot go.
    let e = op(&mut g, &mut inv, &lib, GarageOp::Select(Choice::Vehicle(w))).unwrap_err();
    assert_eq!(e, GarageError::NotOk(w, VehicleState::Wrecked));
    // The loaner is not offered while a vehicle can go.
    let e = op(&mut g, &mut inv, &lib, GarageOp::Select(Choice::Loaner)).unwrap_err();
    assert_eq!(e, GarageError::LoanerNotOffered);
    let r = op(&mut g, &mut inv, &lib, GarageOp::Select(Choice::Vehicle(v))).expect("select");
    assert_eq!(r, Receipt::Selected(Selected::Owned(v)));
    // Locked for the run: no second pick, no swaps on it.
    let e = op(&mut g, &mut inv, &lib, GarageOp::Select(Choice::Vehicle(v))).unwrap_err();
    assert_eq!(e, GarageError::AlreadySelected);
    let mud = inv.add_item(item("tire.street", Rarity::Common));
    let e = op(&mut g, &mut inv, &lib, equip("ANCHOR_wheel_fl", v, mud)).unwrap_err();
    assert_eq!(e, GarageError::Locked(v));
    op(&mut g, &mut inv, &lib, GarageOp::Release).expect("release");
    assert_eq!(g.locked, None);
    // Wreck the last ready one: now the loaner is offered.
    g.record_wreck(v, &[]);
    assert!(g.loaner_offered());
    let r = op(&mut g, &mut inv, &lib, GarageOp::Select(Choice::Loaner)).expect("loaner");
    assert_eq!(r, Receipt::Selected(Selected::Loaner));
    let l = roster::run_loadout(&g, rules(), Selected::Loaner).unwrap();
    assert_eq!(l, rules().loaner.loadout(&lib).unwrap());
    assert!(
        l.fitted
            .values()
            .all(|i| i.rarity == Rarity::Common && i.perks.is_empty())
    );
}

#[test]
fn an_empty_garage_offers_the_loaner() {
    let g = Garage::default();
    assert!(g.loaner_offered());
}

#[test]
fn a_wreck_in_the_sim_marks_the_garage_vehicle() {
    let mut app = App::new();
    let (g, _, v) = one("vehicle.sedan");
    app.world.insert_resource(g);
    let e = app.world.spawn(GarageId(v)).id();
    app.world
        .run_system_once(roster::note_wrecks)
        .expect("runs");
    assert_eq!(
        app.world.resource::<Garage>().get(v).unwrap().state,
        VehicleState::Ok
    );
    // FATE-46: the garage hears of a wreck through the sim's WreckEvent,
    // with what each part lost (unfitted anchors are dropped).
    app.world
        .init_resource::<bevy_ecs::message::Messages<fate_game::damage::WreckEvent>>();
    let fitted = app
        .world
        .resource::<Garage>()
        .get(v)
        .unwrap()
        .loadout
        .fitted
        .keys()
        .next()
        .cloned()
        .unwrap();
    app.world
        .resource_mut::<bevy_ecs::message::Messages<fate_game::damage::WreckEvent>>()
        .write(fate_game::damage::WreckEvent {
            vehicle: e,
            cause: fate_game::damage::WreckCause::Frame,
            part_damage: vec![(fitted.clone(), 640), ("ANCHOR_nope".into(), 1000)],
            tick: 1,
        });
    app.world
        .run_system_once(roster::note_wrecks)
        .expect("runs");
    let gv = app.world.resource::<Garage>().get(v).unwrap().clone();
    assert_eq!(gv.state, VehicleState::Wrecked);
    assert_eq!(
        gv.wreck_damage.into_iter().collect::<Vec<_>>(),
        vec![(fitted, 640)]
    );
}

#[test]
fn the_garage_rides_in_the_save_and_old_saves_load() {
    let (g, inv, _) = one("vehicle.sedan");
    let mut s = SaveFile::new(inv);
    s.garage = g.clone();
    let back = SaveFile::from_text(&s.to_text().unwrap()).unwrap();
    assert_eq!(back.garage, g);
    let old = "(version: 1, inventory: (materials: {}, items: [], next_instance: 0))";
    assert_eq!(SaveFile::from_text(old).unwrap().garage, Garage::default());
}

fn world() -> App {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    let mut p = app.world.resource_mut::<Physics>();
    let g = p.world.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        pos: Vec3::new(0.0, -0.5, 0.0),
        ..Default::default()
    });
    let mut c = ColliderDesc::new(Shape::Cuboid(Vec3::new(50.0, 0.5, 50.0)));
    c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
    p.world.add_collider(g, &c);
    app
}

#[test]
fn every_garageable_vehicle_assembles_bare_and_armed() {
    let lib = lib();
    for (p, t) in content::VEHICLES {
        let d = VehicleDef::parse(t, p).expect("vehicle");
        if !rules().garageable(&d) {
            continue;
        }
        // Bare: only the needed parts (what Assemble gives).
        let mut bare = Loadout::stock(&d, None);
        bare.fitted.retain(|_, i| {
            lib.part(&i.archetype)
                .is_some_and(|p| rules().needs.contains(&p.kind))
        });
        let mut app = world();
        vehicle::spawn_vehicle(
            &mut app,
            &bare.def(&d),
            &lib,
            Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
        )
        .unwrap_or_else(|e| panic!("{} bare: {e}", d.id));
        // Armed: a weapon of its size on every empty weapon mount.
        let mut armed = Loadout::stock(&d, None);
        for m in &d.weapon_mounts {
            if armed.part_at(&m.anchor).is_some() {
                continue;
            }
            let w = if m.size == fate_sim::vehicle::MountSize::Light {
                "weapon.test_mg_light"
            } else {
                "mount.heavy_bed"
            };
            if !m.size.fits(w) {
                continue;
            }
            let it = item(w, Rarity::Common);
            validate_fit(rules(), &lib, &d, &armed, &m.anchor, &it)
                .unwrap_or_else(|e| panic!("{} {}: {e}", d.id, m.label));
            armed.fitted.insert(m.anchor.clone(), it);
        }
        let mut app = world();
        vehicle::spawn_vehicle(
            &mut app,
            &armed.def(&d),
            &lib,
            Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
        )
        .unwrap_or_else(|e| panic!("{} armed: {e}", d.id));
        assert_eq!(app.world.resource::<Vehicles>().0.len(), 1);
    }
}

#[test]
fn a_granted_vehicle_has_every_stock_part_as_a_numbered_item() {
    let (g, inv, v) = one("vehicle.sedan");
    let l = &g.get(v).unwrap().loadout;
    let file = base("vehicle.sedan");
    assert_eq!(l.fitted.len(), file.mounts.len());
    let mut ids: Vec<u64> = l.fitted.values().map(|i| i.instance_id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), file.mounts.len(), "unique ids");
    assert!(ids.iter().all(|&i| i > 0 && i <= inv.next_instance));
    assert!(
        inv.items.is_empty(),
        "fitted parts are not in the inventory"
    );
    for m in &file.mounts {
        let i = &l.fitted[&m.anchor];
        assert_eq!(i.archetype, m.part);
        assert_eq!(i.rarity, Rarity::Common);
        assert_ne!(i.flags & item_flags::EQUIPPED, 0);
    }
}

#[test]
fn the_loaner_is_scrap_worn_lower_tier_and_unarmed() {
    let lib = lib();
    let r = &rules().loaner;
    let l = r.loadout(&lib).expect("loaner");
    let file = base(&r.vehicle);
    // No weapons: the file's bed mount weapon is gone, every mount empty.
    for m in &file.weapon_mounts {
        assert!(l.part_at(&m.anchor).is_none(), "{} armed", m.label);
    }
    assert!(l.fitted.values().all(|i| {
        lib.part(&i.archetype)
            .is_some_and(|p| p.kind != PartKind::WeaponMount)
    }));
    // Lower-tier swaps.
    for (a, p) in &r.parts {
        assert_eq!(l.part_at(a), Some(p.as_str()), "{a}");
    }
    // Worn: every part inside the range, and not all the same.
    let (lo, hi) = r.condition;
    for (a, i) in &l.fitted {
        assert!((lo..=hi).contains(&i.health), "{a}: {}", i.health);
        assert_eq!(i.rarity, Rarity::Common);
        assert!(i.perks.is_empty());
    }
    let mut hs: Vec<u32> = l
        .fitted
        .values()
        .map(|i| (i.health * 1000.0) as u32)
        .collect();
    hs.sort_unstable();
    hs.dedup();
    assert!(hs.len() > 5, "conditions vary by part");
    // The same every time.
    assert_eq!(l, r.loadout(&lib).unwrap());
    // A visible finish.
    assert!(r.look.amount > 0.3);
}

#[test]
fn a_spawned_loaner_carries_its_wear_and_finish() {
    use fate_game::garage::{self, Finish};
    use fate_game::vehicle::PartHealth;
    let mut app = world();
    let l = rules().loaner.loadout(garage::library()).unwrap();
    let e = garage::spawn_loadout(
        &mut app.world,
        &l,
        Selected::Loaner,
        Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
    )
    .expect("spawns");
    assert_eq!(app.world.get::<Finish>(e), Some(&rules().loaner.look));
    let parts: Vec<(String, bevy_ecs::entity::Entity)> = {
        let entry = &app.world.resource::<Vehicles>().0[0];
        entry
            .assembly
            .parts
            .iter()
            .zip(&entry.parts)
            .filter_map(|(p, pe)| Some((p.anchor.clone()?, *pe)))
            .collect()
    };
    let (lo, hi) = rules().loaner.condition;
    let mut checked = 0;
    for (a, pe) in &parts {
        let h = app.world.get::<PartHealth>(*pe).unwrap();
        let frac = h.current / h.max;
        assert!(frac >= lo - 1e-4 && frac <= hi + 1e-4, "{a}: {frac}");
        assert!((frac - l.fitted[a].health).abs() < 1e-4);
        checked += 1;
    }
    assert_eq!(checked, l.fitted.len());
    // A garage vehicle gets its id instead.
    let (g, _, v) = one("vehicle.sedan");
    let e = garage::spawn_loadout(
        &mut app.world,
        &g.get(v).unwrap().loadout,
        Selected::Owned(v),
        Isometry::from_pos(Vec3::new(8.0, 0.05, 0.0)),
    )
    .unwrap();
    assert_eq!(app.world.get::<GarageId>(e), Some(&GarageId(v)));
    assert!(app.world.get::<Finish>(e).is_none());
}

#[test]
fn mission_1_starts_in_its_story_pickup_not_a_pick() {
    let m1 = fate_game::mission::get("m1_first_host").expect("mission 1");
    assert!(!m1.start.choose_vehicle);
    // A mission file that asks for the pick parses with the flag on.
    let text = include_str!("../../../data/missions/m1_first_host.ron").replacen(
        "tires: \"tire.street\",",
        "tires: \"tire.street\", choose_vehicle: true,",
        1,
    );
    let m = fate_game::mission::MissionDef::parse(&text).expect("parses");
    assert!(m.start.choose_vehicle);
}
