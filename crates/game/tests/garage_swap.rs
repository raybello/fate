//! The garage screen's swap, headless (FATE-111 acceptance): fitting mud
//! tyres in place of street tyres changes the stat block and the actual
//! driving; a fitted part keeps its rarity when it comes off again; and the
//! exotic limit holds.
//!
//! The scene is `test.craft.fit` (a street-tyred pickup beside a
//! workbench on asphalt). Its own script starts crafting at tick 30 and
//! fits tyres at tick 520; these runs end well before 520.

use fate_core::{App, CurrentInputs, InputFrame, Tick, Transform};
use fate_game::garage::{self, Fitted};
use fate_game::items::{Inventory, ItemInstance, Rarity};
use fate_game::scenarios;
use fate_game::vehicle::Vehicles;

const WHEELS: [&str; 4] = [
    "ANCHOR_wheel_fl",
    "ANCHOR_wheel_fr",
    "ANCHOR_wheel_rl",
    "ANCHOR_wheel_rr",
];

fn scene() -> App {
    let (_, _, make) = scenarios::registry()
        .into_iter()
        .find(|(id, _, _)| *id == "test.craft.fit")
        .expect("test.craft.fit");
    let mut app = App::new();
    make().build(&mut app, 1);
    app
}

fn give(app: &mut App, archetype: &str, rarity: Rarity, n: usize) -> Vec<u64> {
    let mut inv = app.world.resource_mut::<Inventory>();
    (0..n)
        .map(|_| {
            inv.add_item(ItemInstance {
                instance_id: 0,
                archetype: archetype.into(),
                rarity,
                perks: Vec::new(),
                health: 1.0,
                flags: 0,
            })
        })
        .collect()
}

/// Steps `n` ticks with `f` as the driver's input.
fn drive(app: &mut App, n: u32, f: InputFrame) {
    for _ in 0..n {
        app.world.insert_resource(CurrentInputs(vec![f]));
        app.step_ticks(1);
    }
}

fn root_pos(app: &App) -> fate_core::Vec3 {
    let root = app.world.resource::<Vehicles>().0[0].parts[0];
    app.world
        .get::<Transform>(root)
        .expect("frame transform")
        .pos
}

/// Settles, optionally fits `swap` at all four wheels, then drives at half
/// throttle for 4 s and returns the distance covered.
fn run(
    swap: Option<(&str, Rarity)>,
) -> (
    f32,
    Option<fate_game::stats::VehicleStats>,
    Option<fate_game::stats::VehicleStats>,
) {
    let mut app = scene();
    let hold = InputFrame {
        brake: 255,
        buttons: fate_game::vehicle::BUTTON_HANDBRAKE,
        ..Default::default()
    };
    drive(&mut app, 20, hold);
    let before = garage::stats_of(&app.world, 0);
    let mut after = None;
    if let Some((part, rarity)) = swap {
        let ids = give(&mut app, part, rarity, 4);
        let swaps: Vec<(&str, u64)> = WHEELS.iter().copied().zip(ids).collect();
        garage::fit(&mut app.world, 0, &swaps).expect("fit at the workbench");
        after = garage::stats_of(&app.world, 0);
        drive(&mut app, 20, hold);
    }
    assert!(
        app.world.resource::<Tick>().0 < 500,
        "before the scene's own fit"
    );
    let start = root_pos(&app);
    drive(
        &mut app,
        240,
        InputFrame {
            throttle: InputFrame::axis(0.5),
            ..Default::default()
        },
    );
    ((root_pos(&app) - start).length(), before, after)
}

#[test]
fn mud_tyres_change_the_stats_and_the_driving() {
    let (street_m, before, _) = run(None);
    let (mud_m, before_mud, after) = run(Some(("tire.mud", Rarity::Rare)));
    let (before, after) = (before.expect("stats"), after.expect("stats"));
    assert_eq!(Some(before), before_mud, "the same start");
    // Stat block: mud tyres trade asphalt grip for off-road traction.
    assert!(
        after.grip.score < before.grip.score,
        "grip {} -> {}",
        before.grip.score,
        after.grip.score
    );
    assert!(
        after.traction.score > before.traction.score,
        "traction {} -> {}",
        before.traction.score,
        after.traction.score
    );
    eprintln!(
        "street {street_m:.2} m, mud {mud_m:.2} m; grip {:.0} -> {:.0}, traction {:.0} -> {:.0}",
        before.grip.score, after.grip.score, before.traction.score, after.traction.score
    );
    // Driving: on asphalt, street tyres get further in the same 4 s.
    assert!(
        street_m > 1.0 && mud_m > 1.0,
        "both drove: {street_m} m, {mud_m} m"
    );
    assert!(
        street_m > mud_m * 1.02,
        "street tyres get further on asphalt: street {street_m:.2} m, mud {mud_m:.2} m"
    );
}

#[test]
fn a_fitted_part_keeps_its_rarity_when_it_comes_off() {
    let mut app = scene();
    drive(&mut app, 10, InputFrame::default());
    let mud = give(&mut app, "tire.mud", Rarity::Rare, 4);
    let swaps: Vec<(&str, u64)> = WHEELS.iter().copied().zip(mud).collect();
    let rep = garage::fit(&mut app.world, 0, &swaps).expect("fit");
    // The street tyres came back as Common items.
    assert!(
        rep.removed
            .iter()
            .all(|i| i.archetype == "tire.street" && i.rarity == Rarity::Common)
    );
    let v = app.world.resource::<Vehicles>().0[0].entity;
    let fitted = app.world.get::<Fitted>(v).expect("fitted map");
    assert_eq!(fitted.0.len(), 4);
    assert!(fitted.0.values().all(|i| i.rarity == Rarity::Rare));
    // Put the street tyres back: the mud tyres return as Rare.
    let street: Vec<u64> = rep.removed.iter().map(|i| i.instance_id).collect();
    let swaps: Vec<(&str, u64)> = WHEELS.iter().copied().zip(street).collect();
    let rep = garage::fit(&mut app.world, 0, &swaps).expect("fit back");
    assert_eq!(rep.removed.len(), 4);
    assert!(
        rep.removed
            .iter()
            .all(|i| i.archetype == "tire.mud" && i.rarity == Rarity::Rare),
        "{:?}",
        rep.removed
    );
    let parts = garage::fitted_parts(&app.world, 0);
    assert!(
        parts
            .iter()
            .filter(|p| p.part_id == "tire.street")
            .all(|p| p.item.as_ref().is_some_and(|i| i.rarity == Rarity::Common))
    );
}

#[test]
fn one_exotic_part_per_vehicle() {
    let mut app = scene();
    drive(&mut app, 10, InputFrame::default());
    let ids = give(&mut app, "tire.mud", Rarity::Exotic, 2);
    // One exotic tyre is fine.
    garage::fit(&mut app.world, 0, &[(WHEELS[0], ids[0])]).expect("one exotic");
    // A second exotic part is refused, and nothing changes.
    let err = garage::fit(&mut app.world, 0, &[(WHEELS[1], ids[1])]).expect_err("second exotic");
    assert!(err.to_string().contains("exotic"), "{err}");
    let inv = app.world.resource::<Inventory>();
    assert!(
        inv.items.iter().any(|i| i.instance_id == ids[1]),
        "the refused item stays in the inventory"
    );
}
