//! FATE-46 acceptance (spec 07a §5): a garage pickup hits a wall at
//! 120 km/h until it is wrecked (`test.wreck.wall`). The wreck fires, the
//! pickup can't be driven, the wrecked state and its part damage survive a
//! save and load (a restart), breakdown returns every fitted part (N − 1:
//! the frame does not come back) with the same archetype, rarity and perks
//! and lower condition, the frame becomes scrap steel, and the loaner is
//! offered once nothing in the garage can go.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::garage::{
    self, BreakdownReceipt, Garage, GarageOp, GarageStore, Receipt, SoloGarage, VehicleState,
    WreckRules,
};
use fate_game::items::Inventory;
use fate_game::save::SaveFile;
use fate_game::scenarios::{self, WRECK_VEHICLE, WreckProbe};

fn run() -> App {
    let mut s = scenarios::make("test.wreck.wall").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        let p = app.world.resource::<WreckProbe>();
        if p.loaner.is_some() && p.speed_after.is_some() {
            break;
        }
    }
    app
}

#[test]
fn a_wall_at_120_wrecks_for_good_and_breaks_down_into_parts() {
    let app = run();
    let p = app.world.resource::<WreckProbe>().clone();
    eprintln!(
        "laps {}, wrecked {:?}, speed after {:?}, loaner {:?}",
        p.laps, p.wrecked, p.speed_after, p.loaner
    );
    let (tick, cause) = p.wrecked.expect("wrecked within the laps");
    eprintln!(
        "wreck at tick {tick}: {cause:?}; damage {:?}",
        p.part_damage
    );
    assert!(!p.part_damage.is_empty());
    // Can't be driven: throttle held, it rolls to a stop against the wall.
    let speed = p.speed_after.expect("speed sampled");
    assert!(
        speed < 1.0,
        "a wreck moves at {speed} m/s with the throttle held"
    );
    assert!(p.loaner.is_some(), "no loaner after the wreck");

    // The garage recorded it, with each part's damage.
    let g = app.world.resource::<Garage>().clone();
    let v = g.vehicles[0].clone();
    assert_eq!(v.state, VehicleState::Wrecked);
    assert!(!v.wreck_damage.is_empty());
    assert!(
        g.loaner_offered(),
        "the loaner is offered with only a wreck"
    );

    // A restart: the save keeps the wrecked state and the damage.
    let inv = app.world.resource::<Inventory>().clone();
    let mut save = SaveFile::new(inv);
    save.garage = g;
    let text = save.to_text().expect("save");
    let mut loaded = SaveFile::from_text(&text).expect("load");
    assert_eq!(loaded.garage.vehicles[0].state, VehicleState::Wrecked);
    assert_eq!(loaded.garage.vehicles[0].wreck_damage, v.wreck_damage);

    // Break it down.
    let before: Vec<_> = v.loadout.fitted.values().cloned().collect();
    let base = fate_game::content::vehicle(WRECK_VEHICLE).expect("vehicle");
    let lib = garage::library();
    let frame_mass = lib.part(&base.frame).expect("frame").mass;
    let rules = WreckRules::builtin();
    let cx = garage::roster::Context {
        rules: garage::GarageRules::builtin(),
        lib,
        tier: 0,
    };
    let steel_before = loaded.inventory.grams(&rules.scrap_material);
    let mut store = SoloGarage {
        garage: &mut loaded.garage,
        inventory: &mut loaded.inventory,
        cx,
    };
    let receipt = store
        .apply(&GarageOp::BreakDown { vehicle: v.id })
        .expect("break down");
    let Receipt::BrokenDown(BreakdownReceipt { parts, steel }) = receipt else {
        panic!("not a breakdown receipt");
    };
    // N − 1: every fitted part, not the frame (it is not an item here; it
    // becomes the steel).
    assert_eq!(parts.len(), before.len());
    assert_eq!(parts.len(), base.mounts.len());
    for (b, a) in before.iter().zip(&parts) {
        assert_eq!(
            (&a.archetype, a.rarity, &a.perks),
            (&b.archetype, b.rarity, &b.perks)
        );
        assert!(
            a.health < b.health || b.health == 0.0,
            "{} kept its condition",
            a.archetype
        );
        assert!(
            b.health - a.health >= f32::from(rules.min_wreck_damage) / 1000.0 - 1e-4
                || a.health == 0.0,
            "{} lost less than the minimum",
            a.archetype
        );
    }
    // The frame is steel: half its craft cost (its scrap bill × mass).
    assert_eq!(steel, rules.frame_scrap_g(frame_mass));
    assert!(steel > 0);
    assert_eq!(
        store.inventory().grams(&rules.scrap_material) - steel_before,
        steel
    );
    assert_eq!(store.garage().vehicles[0].state, VehicleState::BrokenDown);
    // A second breakdown is refused; the loaner is still offered.
    assert!(store.apply(&GarageOp::BreakDown { vehicle: v.id }).is_err());
    assert!(store.garage().loaner_offered());
}

/// The frame's steel follows the rule: half of 1,000 g per kg of frame.
#[test]
fn frame_scrap_is_half_its_bill() {
    let r = WreckRules::builtin();
    assert_eq!(r.frame_cost_g(900.0), 900_000);
    assert_eq!(r.frame_scrap_g(900.0), 450_000);
    assert_eq!(r.after_breakdown(1.0, 100), 0.7);
    assert_eq!(r.after_breakdown(1.0, 500), 0.5);
    assert_eq!(r.after_breakdown(0.2, 500), 0.0);
}
