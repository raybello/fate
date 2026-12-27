//! `test.weapons.mg` acceptance (FATE-49, spec 07a §10): a Heavy light MG
//! fires at a pickup parked broadside until it is wrecked; the armour (the
//! near door) takes damage before the frame behind it, and the frame takes
//! none while the door holds.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios::{self, FIRE_FROM, MgProbe};

fn run(ticks: u32) -> App {
    let mut s = scenarios::make("test.weapons.mg").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        if app.world.resource::<MgProbe>().wrecked_tick.is_some() {
            break;
        }
    }
    app
}

#[test]
fn heavy_mg_wrecks_a_parked_pickup_armour_first() {
    let app = run(4800);
    let p = app.world.resource::<MgProbe>().clone();
    eprintln!(
        "wrecked {:?}, fired {}, stray {}, first {:?}, damage {:?}",
        p.wrecked_tick, p.rounds_fired, p.stray_hits, p.first_hit, p.damage_by_kind
    );
    for h in p.hits.iter().take(20) {
        eprintln!("{h:?}");
    }
    let wrecked = p.wrecked_tick.expect("the target is wrecked within 80 s");
    assert!(wrecked > FIRE_FROM);
    assert_eq!(p.stray_hits, 0);
    let first = |k: &str| p.first_hit.get(k).copied().unwrap_or(u32::MAX);
    let armour = first("Panel");
    assert!(armour < u32::MAX, "the panels were hit");
    // The frame, engine and battery behind the door: none before it.
    assert!(first("Frame") < u32::MAX, "the frame took no hits");
    for inner in ["Frame", "Engine", "Battery"] {
        assert!(
            armour < first(inner),
            "{inner} took damage (tick {}) before the armour (tick {armour})",
            first(inner)
        );
    }
    // The frame takes nothing while the door hit first (the armour in
    // front of it) is on: its last hit comes before the frame's first.
    let door = p.hits.first().map(|h| h.1).expect("hits");
    let door_last = p
        .hits
        .iter()
        .filter(|h| h.1 == door)
        .map(|h| h.0)
        .max()
        .unwrap_or(0);
    assert!(
        first("Frame") > door_last,
        "frame hit at tick {} while the door took hits until {door_last}",
        first("Frame")
    );
}
