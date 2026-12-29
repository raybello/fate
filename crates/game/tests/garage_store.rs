//! FATE-136: the garage through the store. A pre-store save imports once
//! into the solo store and passes the dupe scan; the garage ops and repair
//! go to the store, and the garage and inventory are its projection.

use std::sync::Arc;

use fate_core::App;
use fate_game::garage::roster::{Context, GarageOp, GarageStore, Receipt};
use fate_game::garage::store::{Keys, MetaCall, StoreGarage, project, solo_import};
use fate_game::garage::{Garage, GarageRules, VehicleState};
use fate_game::items::{Inventory, item_flags};
use fate_game::meta_bridge::{self, request_id};
use fate_game::save::SaveFile;
use fate_game::scenarios;
use fate_meta::wire::{Call, Reply};
use fate_meta::{AuditKind, MetaAdmin, MetaError, RequestId};
use fate_meta_memory::persist::{MemoryStorage, SoloStorage, SoloStore};
use fate_meta_memory::{ManualClock, MemoryConfig, TestVerifier};

/// A save the pre-store build wrote (see `write_the_fate98_fixture`).
const FATE98: &str = include_str!("data/save_fate98.ron");

/// The material cap the items rules give (5 t).
const CAP_G: u32 = 5_000_000;

fn cfg() -> MemoryConfig {
    let (rules, catalog, roller) = meta_bridge::solo_parts();
    MemoryConfig {
        rules,
        catalog,
        roller,
        verifier: Arc::new(TestVerifier::default()),
        clock: Arc::new(ManualClock::new(1_798_416_000_000)),
        seed: 7,
        allow_sandbox: false,
    }
}

/// Storage the test can read after the store has it.
#[derive(Clone, Default)]
struct Shared(std::rc::Rc<std::cell::RefCell<MemoryStorage>>);

impl SoloStorage for Shared {
    fn load(&mut self) -> Result<fate_meta_memory::persist::Saved, MetaError> {
        self.0.borrow_mut().load()
    }
    fn append(&mut self, entry: &[u8]) -> Result<(), MetaError> {
        self.0.borrow_mut().append(entry)
    }
    fn compact(&mut self, snapshot: &[u8]) -> Result<(), MetaError> {
        self.0.borrow_mut().compact(snapshot)
    }
}

struct Solo {
    store: SoloStore,
    seq: u32,
}

impl Solo {
    fn open(storage: &Shared) -> Self {
        let store = pollster::block_on(SoloStore::open(
            cfg(),
            Box::new(storage.clone()),
            "profile-0",
            "profile-0",
        ))
        .expect("open");
        Self { store, seq: 0 }
    }

    fn scan(&self) -> Vec<String> {
        pollster::block_on(self.store.store().dupe_scan()).expect("scan")
    }
}

impl MetaCall for Solo {
    fn next_req(&mut self) -> RequestId {
        self.seq += 1;
        request_id(9, 0, 0, self.seq)
    }
    fn call(&mut self, call: Call) -> Result<Reply, MetaError> {
        pollster::block_on(self.store.call(call))
    }
}

fn cx() -> Context<'static> {
    Context {
        rules: GarageRules::builtin(),
        lib: fate_game::garage::library(),
        tier: 0,
    }
}

/// The store's garage and inventory as the game's types.
fn projection(solo: &mut Solo, keys: &Keys) -> (Garage, Inventory) {
    let (mut g, mut inv) = (Garage::default(), Inventory::default());
    StoreGarage {
        garage: &mut g,
        inventory: &mut inv,
        cx: cx(),
        store: solo,
        keys,
        local: Default::default(),
    }
    .refresh()
    .expect("refresh");
    (g, inv)
}

fn imported() -> (Shared, Solo, &'static Keys, SaveFile) {
    let save = SaveFile::from_text(FATE98).expect("the pre-store save loads");
    let keys = Keys::solo();
    let storage = Shared::default();
    let mut solo = Solo::open(&storage);
    let imp = solo_import(keys, &save.garage, &save.inventory, CAP_G);
    let r = solo.store.import(&imp).expect("import");
    assert!(r.imported);
    assert!(r.dropped.is_empty(), "dropped: {:?}", r.dropped);
    (storage, solo, keys, save)
}

#[test]
fn a_pre_store_save_imports_and_passes_the_dupe_scan() {
    let (_, mut solo, keys, save) = imported();
    assert_eq!(solo.scan(), Vec::<String>::new());
    // Every created row is the import's: the starter kit made way.
    let audit = pollster::block_on(solo.store.store().audit(None, 0)).expect("audit");
    assert!(
        audit
            .iter()
            .filter(|r| r.kind == AuditKind::ItemCreated && r.note == "import")
            .count()
            > 0
    );
    let (g, inv) = projection(&mut solo, keys);
    // The same vehicles, names, states and fitted parts.
    let shape = |g: &Garage| {
        g.vehicles
            .iter()
            .filter(|v| v.state != VehicleState::BrokenDown)
            .map(|v| {
                let parts: Vec<(String, String, u16)> = v
                    .loadout
                    .fitted
                    .iter()
                    .map(|(a, i)| {
                        (
                            a.clone(),
                            i.archetype.clone(),
                            (i.health * 1000.0).round() as u16,
                        )
                    })
                    .collect();
                (v.name.clone(), v.state, v.loadout.vehicle.clone(), parts)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(shape(&g), shape(&save.garage));
    // The wreck keeps what each part lost.
    let wreck = |g: &Garage| {
        g.vehicles
            .iter()
            .find(|v| v.state == VehicleState::Wrecked)
            .map(|v| v.wreck_damage.clone())
    };
    assert_eq!(wreck(&g), wreck(&save.garage));
    // The same unfitted items (cargo stays local) and materials.
    let items = |inv: &Inventory| {
        let mut v: Vec<(String, String)> = inv
            .items
            .iter()
            .filter(|i| i.flags & item_flags::CARGO == 0)
            .map(|i| (i.archetype.clone(), format!("{:?} {:?}", i.rarity, i.perks)))
            .collect();
        v.sort();
        v
    };
    assert_eq!(items(&inv), items(&save.inventory));
    assert_eq!(inv.materials, save.inventory.materials);
}

#[test]
fn the_import_runs_once_even_after_a_crash() {
    let (storage, mut solo, keys, save) = imported();
    let rows = |s: &Solo| {
        pollster::block_on(s.store.store().audit(None, 0))
            .unwrap()
            .len()
    };
    let before = (rows(&solo), projection(&mut solo, keys));
    drop(solo);
    // The client crashed before it marked the save migrated: the next start
    // imports again, and nothing changes.
    let mut again = Solo::open(&storage);
    let imp = solo_import(keys, &save.garage, &save.inventory, CAP_G);
    let r = again.store.import(&imp).expect("second import");
    assert!(!r.imported);
    assert_eq!((rows(&again), projection(&mut again, keys)), before);
    assert_eq!(again.scan(), Vec::<String>::new());
    let (g, _) = projection(&mut again, keys);
    assert_eq!(
        g.vehicles
            .iter()
            .filter(|v| v.state != VehicleState::BrokenDown)
            .count(),
        save.garage.vehicles.len()
    );
}

#[test]
fn garage_ops_go_through_the_store() {
    let (storage, mut solo, keys, save) = imported();
    let (mut g, mut inv) = projection(&mut solo, keys);
    let ok = g
        .vehicles
        .iter()
        .find(|v| v.state == VehicleState::Ok)
        .expect("a drivable vehicle")
        .id;
    let mut garage = StoreGarage {
        garage: &mut g,
        inventory: &mut inv,
        cx: cx(),
        store: &mut solo,
        keys,
        local: Default::default(),
    };
    garage
        .apply(&GarageOp::Rename {
            vehicle: ok,
            name: "  Blue ".into(),
        })
        .expect("rename");
    assert_eq!(garage.garage().get(ok).unwrap().name, "Blue");
    // Fit a mud tyre where a tyre is: the old one comes back.
    let (anchor, old) = garage
        .garage()
        .get(ok)
        .unwrap()
        .loadout
        .fitted
        .iter()
        .find(|(_, i)| i.archetype.starts_with("tire."))
        .map(|(a, i)| (a.clone(), i.instance_id))
        .expect("a tyre");
    let mud = garage
        .inventory()
        .items
        .iter()
        .find(|i| i.archetype == "tire.mud")
        .expect("a mud tyre")
        .instance_id;
    let r = garage
        .apply(&GarageOp::Equip {
            vehicle: ok,
            anchor: anchor.clone(),
            item: mud,
        })
        .expect("equip");
    assert!(matches!(&r, Receipt::Returned(v) if v.iter().any(|i| i.instance_id == old)));
    let fitted = &garage.garage().get(ok).unwrap().loadout.fitted[&anchor];
    assert_eq!(fitted.instance_id, mud);
    assert!(
        garage
            .inventory()
            .items
            .iter()
            .any(|i| i.instance_id == old)
    );
    // Break the wreck down: its parts come back, the frame as scrap.
    let wreck = garage
        .garage()
        .vehicles
        .iter()
        .find(|v| v.state == VehicleState::Wrecked)
        .map(|v| v.id)
        .expect("the wreck");
    let r = garage
        .apply(&GarageOp::BreakDown { vehicle: wreck })
        .expect("break down");
    assert!(matches!(&r, Receipt::BrokenDown(b) if !b.parts.is_empty() && b.steel > 0));
    assert_eq!(
        garage.garage().get(wreck).unwrap().state,
        VehicleState::BrokenDown
    );
    // Select and release.
    garage
        .apply(&GarageOp::Select(fate_game::garage::Choice::Vehicle(ok)))
        .expect("select");
    assert!(garage.garage().locked.is_some());
    garage.apply(&GarageOp::Release).expect("release");
    assert!(garage.garage().locked.is_none());

    assert_eq!(solo.scan(), Vec::<String>::new());
    // Everything is still there after a restart.
    let projected = (g.clone(), inv.clone());
    drop(solo);
    let mut reopened = Solo::open(&storage);
    let (g2, inv2) = projection(&mut reopened, keys);
    assert_eq!(
        (g2, inv2.items, inv2.materials),
        (projected.0, projected.1.items, projected.1.materials)
    );
    let _ = save;
}

#[test]
fn repair_pays_the_store_bill_by_item_id() {
    let save = SaveFile::from_text(FATE98).expect("the pre-store save loads");
    let keys = Keys::solo();
    let mut solo = Solo::open(&Shared::default());
    let mut imp = solo_import(keys, &save.garage, &save.inventory, CAP_G);
    // A worn street tyre: a part with a recipe, so it can be repaired.
    imp.items.push(fate_meta::ImportItem {
        archetype: fate_meta::ArchetypeId::of("tire.street"),
        rarity: fate_game::items::Rarity::Common,
        perks: vec![],
        condition: 400,
    });
    assert!(solo.store.import(&imp).expect("import").imported);
    let (mut g, mut inv) = projection(&mut solo, keys);
    let mut garage = StoreGarage {
        garage: &mut g,
        inventory: &mut inv,
        cx: cx(),
        store: &mut solo,
        keys,
        local: Default::default(),
    };
    let tyre = garage
        .inventory()
        .items
        .iter()
        .find(|i| i.archetype == "tire.street" && i.health < 1.0)
        .map(|i| i.instance_id)
        .expect("the worn tyre");
    let before = garage.inventory().materials.clone();
    assert_eq!(garage.repair(tyre).expect("repair"), 1000);
    assert_ne!(garage.inventory().materials, before, "the bill was paid");
    let health = |g: &StoreGarage, id| {
        g.inventory()
            .items
            .iter()
            .find(|i| i.instance_id == id)
            .map(|i| i.health)
    };
    assert_eq!(health(&garage, tyre), Some(1.0));
    // A part with no recipe cannot be repaired: the store refuses.
    let van_part = garage
        .garage()
        .vehicles
        .iter()
        .flat_map(|v| v.loadout.fitted.values())
        .find(|i| i.archetype == "engine.panel_van")
        .map(|i| i.instance_id)
        .expect("the van's engine");
    assert!(matches!(
        garage.repair(van_part),
        Err(fate_game::garage::GarageError::Store(_))
    ));

    assert_eq!(solo.scan(), Vec::<String>::new());
}

/// FATE-98: the garage card's bill (`store::repair_bill`) is exactly what
/// the store charges, and a part the store refuses is `Locked` there too, so
/// the card's "not repairable" list is the store's.
#[test]
fn the_card_bill_is_what_the_store_charges() {
    let save = SaveFile::from_text(FATE98).expect("the pre-store save loads");
    let keys = Keys::solo();
    let mut solo = Solo::open(&Shared::default());
    let mut imp = solo_import(keys, &save.garage, &save.inventory, CAP_G);
    imp.items.push(fate_meta::ImportItem {
        archetype: fate_meta::ArchetypeId::of("tire.street"),
        rarity: fate_game::items::Rarity::Common,
        perks: vec![],
        condition: 450,
    });
    assert!(solo.store.import(&imp).expect("import").imported);
    let (mut g, mut inv) = projection(&mut solo, keys);
    let mut garage = StoreGarage {
        garage: &mut g,
        inventory: &mut inv,
        cx: cx(),
        store: &mut solo,
        keys,
        local: Default::default(),
    };
    let tyre = garage
        .inventory()
        .items
        .iter()
        .find(|i| i.archetype == "tire.street" && i.health < 1.0)
        .cloned()
        .expect("the worn tyre");
    let bill = fate_game::garage::store::repair_bill(&tyre).expect("a tyre has a bill");
    assert!(!bill.is_empty());
    let before = garage.inventory().materials.clone();
    garage.repair(tyre.instance_id).expect("repair");
    let after = &garage.inventory().materials;
    for (m, g) in &bill {
        let was = before.get(m).copied().unwrap_or(0);
        let now = after.get(m).copied().unwrap_or(0);
        assert_eq!(was - now, *g, "{m}: the card said {g} g");
    }
    let charged: u32 = before
        .iter()
        .map(|(m, g)| g - after.get(m).copied().unwrap_or(0).min(*g))
        .sum();
    assert_eq!(
        charged,
        bill.iter().map(|(_, g)| g).sum::<u32>(),
        "nothing else"
    );
    // The van's engine has no recipe, but it has a material bill (FATE-136:
    // FATE-31's bill for its kind and mass), so the card prices it.
    let engine = garage
        .garage()
        .vehicles
        .iter()
        .flat_map(|v| v.loadout.fitted.values())
        .find(|i| i.archetype == "engine.panel_van")
        .cloned()
        .expect("the van's engine");
    let mut worn = engine.clone();
    worn.health = 0.5;
    let bill = fate_game::garage::store::repair_bill(&worn).expect("the engine has a bill");
    assert!(
        bill.iter().any(|(m, g)| m == "mat.scrap_steel" && *g > 0),
        "{bill:?}"
    );
    // An archetype with neither a recipe nor a bill (a core chip) stays
    // Locked.
    let mut chip = worn.clone();
    chip.archetype = "chip.cortex".into();
    assert_eq!(
        fate_game::garage::store::repair_bill(&chip),
        Err(MetaError::Locked)
    );
}

#[test]
fn a_vehicle_keeps_its_charge_across_an_op_and_a_reload() {
    let mut save = SaveFile::from_text(FATE98).expect("the pre-store save loads");
    // The cell's charge per vehicle (FATE-97), as the pre-store save keeps it.
    for (k, v) in save.garage.vehicles.iter_mut().enumerate() {
        v.charge = [0.62, 0.35, 0.9][k % 3];
    }
    let charges = |g: &Garage| {
        g.vehicles
            .iter()
            .filter(|v| v.state != VehicleState::BrokenDown)
            .map(|v| (v.name.clone(), v.charge))
            .collect::<Vec<_>>()
    };
    let want = charges(&save.garage);
    let keys = Keys::solo();
    let storage = Shared::default();
    let mut solo = Solo::open(&storage);
    let r = solo
        .store
        .import(&solo_import(keys, &save.garage, &save.inventory, CAP_G))
        .expect("import");
    // What the client does at attach: the save's vehicles take their store
    // ids, then the projection replaces the garage.
    let mut g = save.garage.clone();
    fate_game::garage::store::renumber(&mut g, &r);
    let mut inv = save.inventory.clone();
    let mut garage = StoreGarage {
        garage: &mut g,
        inventory: &mut inv,
        cx: cx(),
        store: &mut solo,
        keys,
        local: Default::default(),
    };
    garage.refresh().expect("refresh");
    assert_eq!(charges(garage.garage()), want);
    // An op refreshes the projection: the charge stays.
    let ok = garage.garage().vehicles[0].id;
    garage
        .apply(&GarageOp::Rename {
            vehicle: ok,
            name: "Sparky".into(),
        })
        .expect("rename");
    let after_op: Vec<f32> = charges(garage.garage()).iter().map(|c| c.1).collect();
    assert_eq!(after_op, want.iter().map(|c| c.1).collect::<Vec<_>>());
    // Driving drains it (`sync_to_garage` writes the record).
    garage.garage.vehicles[0].charge = 0.2;
    // Quit and restart: the save keeps the projected garage and the flag.
    let mut file = SaveFile::new(inv.clone());
    file.garage = g.clone();
    file.meta_imported = true;
    let reloaded = SaveFile::from_text(&file.to_text().expect("text")).expect("reload");
    drop(solo);
    let mut solo = Solo::open(&storage);
    let (mut g2, mut inv2) = (reloaded.garage.clone(), reloaded.inventory.clone());
    StoreGarage {
        garage: &mut g2,
        inventory: &mut inv2,
        cx: cx(),
        store: &mut solo,
        keys,
        local: Default::default(),
    }
    .refresh()
    .expect("refresh after the reload");
    let got = charges(&g2);
    assert_eq!(got[0], ("Sparky".to_string(), 0.2));
    assert_eq!(got[1..], want[1..]);
}

#[test]
fn the_projection_keeps_local_cargo() {
    let (_, mut solo, keys, _) = imported();
    let mut local = Inventory::default();
    local.add_item(fate_game::items::ItemInstance {
        instance_id: 0,
        archetype: "cargo.crate".into(),
        rarity: fate_game::items::Rarity::Common,
        perks: vec![],
        health: 1.0,
        flags: item_flags::CARGO,
    });
    let Reply::Account(a) = solo.call(Call::Account).unwrap() else {
        panic!()
    };
    let Reply::Inventory(i) = solo.call(Call::Inventory).unwrap() else {
        panic!()
    };
    let Reply::Garage(v) = solo.call(Call::Garage).unwrap() else {
        panic!()
    };
    let p = project(
        keys,
        &a,
        &i,
        &v,
        &local,
        &Garage::default(),
        &Default::default(),
    )
    .expect("project");
    assert_eq!(
        p.inventory
            .items
            .iter()
            .filter(|i| i.flags & item_flags::CARGO != 0)
            .count(),
        1
    );
}

/// Writes `tests/data/save_fate98.ron` with the pre-store build's own save
/// code: the `test.garage` camp (Mission 1's pickup, a sedan, a wrecked
/// panel van, four Rare mud tyres), one more op a player makes there (a
/// rename), and scrap steel, saved through `mission::save_file`. Run it
/// with `--ignored` on the build before FATE-136 part 2 to refresh it.
#[test]
#[ignore]
fn write_the_fate98_fixture() {
    let mut app = App::new();
    let mut s = scenarios::make("test.garage").expect("registered");
    s.build(&mut app, 1);
    *app.world
        .resource_mut::<Inventory>()
        .materials
        .entry("mat.scrap_steel".into())
        .or_default() += 4200;
    let save = fate_game::mission::save_file(&app.world);
    let text = format!(
        "// A camp save as the pre-store build wrote it (FATE-98, main at c963bfb,\n\
         // 2026-12-28): the garage and inventory before the solo store held\n\
         // them. FATE-136 imports it once into the store.\n{}\n",
        save.to_text().expect("text")
    );
    std::fs::write(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/save_fate98.ron"),
        text,
    )
    .expect("write");
}

#[test]
fn the_granted_mission_1_pickup_takes_the_starter_row() {
    let save = SaveFile::from_text(FATE98).expect("the pre-store save loads");
    let keys = Keys::solo();
    let mut solo = Solo::open(&Shared::default());
    let Reply::Garage(before) = solo.call(Call::Garage).unwrap() else {
        panic!()
    };
    let starter = before
        .iter()
        .find(|v| !v.loaner)
        .expect("the starter pickup");
    // The save lists its sedan before its pickup: the pickup still takes
    // the starter's row.
    let mut g = save.garage.clone();
    g.vehicles.rotate_left(1);
    let pickup_at = g
        .vehicles
        .iter()
        .position(|v| v.loadout.vehicle == "vehicle.pickup_4x4_art")
        .expect("the save's pickup");
    assert_ne!(pickup_at, 0);
    let r = solo
        .store
        .import(&solo_import(keys, &g, &save.inventory, CAP_G))
        .expect("import");
    assert_eq!(r.vehicles[pickup_at], Some(starter.id));
    let (garage, _) = projection(&mut solo, keys);
    let pickups = garage
        .vehicles
        .iter()
        .filter(|v| {
            v.loadout.vehicle == "vehicle.pickup_4x4_art" && v.state != VehicleState::BrokenDown
        })
        .count();
    assert_eq!(pickups, 1, "no second pickup");
    assert_eq!(solo.scan(), Vec::<String>::new());
}

#[test]
fn a_save_from_mid_mission_1_keeps_the_starter_pickup() {
    // FATE-37's save: materials, no garage (the pickup was not granted yet).
    let save = SaveFile::from_text(include_str!("data/save_fate37.ron")).expect("loads");
    assert!(save.garage.vehicles.is_empty());
    let keys = Keys::solo();
    let mut solo = Solo::open(&Shared::default());
    let (before, _) = projection(&mut solo, keys);
    let r = solo
        .store
        .import(&solo_import(keys, &save.garage, &save.inventory, CAP_G))
        .expect("import");
    assert!(r.imported);
    let (after, inv) = projection(&mut solo, keys);
    // The starter pickup and its worn street tyres are still there.
    assert_eq!(after.vehicles, before.vehicles);
    // Its one material uses an id no build ever had (`mat.steel_scrap`, the
    // fixture's): dropped and listed, not imported.
    assert!(inv.materials.is_empty(), "{:?}", inv.materials);
    assert_eq!(r.dropped.len(), 1, "{:?}", r.dropped);
    assert_eq!(solo.scan(), Vec::<String>::new());
}

/// FATE-136: once the store holds the inventory and garage, the save
/// writes neither. A pre-store save still imports once (above); after the
/// import the text carries only what the store does not hold: the cargo,
/// materials the store does not know, and each vehicle's charge. Reloaded,
/// those come back, and the store's projection completes the rest.
#[test]
fn an_imported_save_carries_no_inventory_or_garage() {
    use fate_game::items::{ItemInstance, Rarity};
    // Before the import the text is the whole save, as it was.
    let old = SaveFile::from_text(FATE98).expect("the pre-store save loads");
    assert!(!old.meta_imported);
    let text = old.to_text().expect("text");
    assert!(text.contains("inventory:") && text.contains("garage:"));
    let (_, mut solo, keys, _) = imported();
    let (mut g, mut inv) = projection(&mut solo, keys);
    assert!(!inv.items.is_empty() && !g.vehicles.is_empty());
    // A cargo crate in the bed and a half-charged cell: local state.
    inv.items.push(ItemInstance {
        instance_id: 9_000,
        archetype: "cargo.crate_small".into(),
        rarity: Rarity::Common,
        perks: vec![],
        health: 1.0,
        flags: item_flags::CARGO,
    });
    inv.materials.insert("mat.not_in_the_store".into(), 500);
    let car = g.vehicles[0].id;
    g.vehicles[0].charge = 0.5;
    let mut save = SaveFile::new(inv.clone());
    save.garage = g.clone();
    save.meta_imported = true;
    let text = save.to_text().expect("text");
    assert!(!text.contains("inventory:"), "no inventory:\n{text}");
    assert!(!text.contains("garage:"), "no garage:\n{text}");
    for i in inv
        .items
        .iter()
        .filter(|i| i.flags & item_flags::CARGO == 0)
    {
        assert!(
            !text.contains(&i.archetype),
            "{} is the store's",
            i.archetype
        );
    }
    assert!(!text.contains("mat.scrap_steel"), "the store's materials");
    // Reloaded: the cargo, the unknown material and the charge.
    let back = SaveFile::from_text(&text).expect("loads");
    assert!(back.meta_imported);
    assert_eq!(
        back.inventory
            .items
            .iter()
            .map(|i| i.archetype.as_str())
            .collect::<Vec<_>>(),
        vec!["cargo.crate_small"]
    );
    assert_eq!(back.inventory.grams("mat.not_in_the_store"), 500);
    assert_eq!(back.garage.get(car).map(|v| v.charge), Some(0.5));
    // The projection on top keeps them, with the store's vehicles and items.
    let (mut g2, mut inv2) = (back.garage.clone(), back.inventory.clone());
    StoreGarage {
        garage: &mut g2,
        inventory: &mut inv2,
        cx: cx(),
        store: &mut solo,
        keys,
        local: Default::default(),
    }
    .refresh()
    .expect("refresh");
    assert_eq!(g2.get(car).map(|v| v.charge), Some(0.5));
    assert_eq!(g2.vehicles.len(), g.vehicles.len());
    assert!(
        inv2.items
            .iter()
            .any(|i| i.archetype == "cargo.crate_small")
    );
    assert_eq!(inv2.grams("mat.not_in_the_store"), 500);
    assert_eq!(
        inv2.items.len(),
        inv.items.len(),
        "the store's items back with the cargo"
    );
}
