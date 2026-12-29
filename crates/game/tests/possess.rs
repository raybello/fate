//! FATE-36 acceptance (spec 06b §16): possess an abandoned pickup and drive
//! it 50 m while the old one stays parked; possess the forklift and lift a
//! crate onto the bed. Since the FATE-37 playtest the forklift is a tool: no
//! time limit and no cooldown (the pump and turret keep theirs).

use fate_core::{App, CurrentInputs, InputFrame, Tick};
use fate_game::possess::{BUTTON_POSSESS, PossessKind, Possession, PossessionEvent};
use fate_game::scenarios::{self, PossessProbe};
use fate_game::vehicle::{DriverInput, Vehicles};

fn run(id: &str, ticks: u32) -> App {
    let mut s = scenarios::make(id).expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    app
}

#[test]
fn possess_a_pickup_drive_50_m_and_the_old_one_stays_parked() {
    let app = run("test.possess", 1200);
    let p = app.world.resource::<PossessProbe>().clone();
    let possessed: Vec<_> = p
        .events
        .iter()
        .filter(|(_, e)| {
            matches!(
                e,
                PossessionEvent::Possessed {
                    kind: PossessKind::Vehicle,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(possessed.len(), 1, "{:?}", p.events);
    let t = possessed[0].0 as usize;
    // One second of holding: from tick 30, the jump lands on tick 89.
    assert_eq!(t, 89, "{:?}", p.events);
    let [old0, new0] = p.frames[t];
    let [old1, new1] = *p.frames.last().expect("frames");
    let driven = new1 - new0;
    let drift = (old1 - old0).length();
    eprintln!(
        "new pickup drove {:.1} m; old pickup moved {drift:.3} m",
        driven.length()
    );
    assert!(driven.length() >= 50.0, "drove {:.1} m", driven.length());
    assert!(drift < 0.3, "the parked pickup moved {drift} m");
    // Control and the driver input moved to the new pickup.
    let st = app.world.resource::<Possession>();
    let v = app.world.resource::<Vehicles>();
    assert_eq!(st.home, v.0[1].entity);
    assert!(app.world.get::<DriverInput>(v.0[1].entity).is_some());
    assert!(app.world.get::<DriverInput>(v.0[0].entity).is_none());
}

/// The scene's script in player slot `slot`, with the slots before it full
/// throttle and holding Possess: only the possessing player's input counts.
fn run_in_slot(slot: usize) -> App {
    let mut s = scenarios::make("test.possess").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    let home = app.world.resource::<Possession>().home;
    app.world.resource_mut::<Possession>().slot = slot;
    app.world.entity_mut(home).insert(DriverInput(slot));
    let other = InputFrame {
        throttle: 127,
        buttons: BUTTON_POSSESS,
        ..Default::default()
    };
    for t in 0..240 {
        let mut inputs = vec![other; slot];
        inputs.extend(s.inputs(Tick(t)));
        app.world.insert_resource(CurrentInputs(inputs));
        app.step_ticks(1);
    }
    app
}

#[test]
fn possession_follows_its_own_players_input() {
    let (first, third) = (run_in_slot(0), run_in_slot(2));
    assert_eq!(
        fate_game::physics::state_hash(&first),
        fate_game::physics::state_hash(&third)
    );
    let st = third.world.resource::<Possession>();
    assert_eq!(st.home, third.world.resource::<Vehicles>().0[1].entity);
    assert_eq!(
        third.world.get::<DriverInput>(st.home),
        Some(&DriverInput(2)),
        "the new vehicle keeps the player's slot"
    );
}

#[test]
fn the_forklift_lifts_a_crate_onto_the_bed_and_swaps_freely() {
    let app = run("test.possess.forklift", 2700);
    let p = app.world.resource::<PossessProbe>().clone();
    eprintln!("{:?}", p.events);
    // The crate, at rest on the bed at tick 690. The pickup is parked at the
    // origin, so world space is its vehicle space: bed floor 0.88 m up, bed
    // from z 0.4 to 2.9 m (the tailgate), 0.715 m either side.
    let c = p.crate_pos[690];
    eprintln!("crate at {c:?}, speed {}", p.crate_speed[690]);
    assert!(
        (p.frames[690][0] - p.frames[0][0]).length() < 0.05,
        "the pickup moved"
    );
    assert!(c.x.abs() < 0.4, "{c:?}");
    assert!((0.7..2.6).contains(&c.z), "{c:?}");
    assert!((1.0..1.4).contains(&c.y), "crate height {}", c.y);
    assert!(p.crate_speed[690] < 0.05);
    // Possessed the forklift, went home at 700+, back in at 900+ (a tool: no
    // cooldown), and home again at 2600+.
    let kinds: Vec<(u32, String)> = p
        .events
        .iter()
        .map(|(t, e)| {
            (
                *t,
                match e {
                    PossessionEvent::Possessed { kind, .. } => format!("possessed {kind:?}"),
                    PossessionEvent::Released { .. } => "released".into(),
                    PossessionEvent::Refused { why, .. } => format!("refused {why:?}"),
                },
            )
        })
        .collect();
    let has =
        |lo: u32, hi: u32, what: &str| kinds.iter().any(|(t, k)| (lo..hi).contains(t) && k == what);
    assert!(has(80, 100, "possessed Machine"), "{kinds:?}");
    assert!(
        has(750, 770, "possessed Vehicle") && has(750, 770, "released"),
        "{kinds:?}"
    );
    assert!(has(950, 970, "possessed Machine"), "{kinds:?}");
    assert!(
        !kinds.iter().any(|(_, k)| k.starts_with("refused")),
        "{kinds:?}"
    );
    assert!(has(2650, 2670, "possessed Vehicle"), "{kinds:?}");
}

#[test]
fn the_forklift_has_no_time_limit() {
    let mut s = scenarios::make("test.possess.forklift").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    // Possess, then sit still: the forklift is a tool, so control stays.
    for t in 0..1400 {
        let input = if t < 95 {
            s.inputs(Tick(t))
        } else {
            s.inputs(Tick(2000))
        };
        app.world.insert_resource(CurrentInputs(input));
        app.step_ticks(1);
    }
    let p = app.world.resource::<PossessProbe>().clone();
    let released: Vec<u32> = p
        .events
        .iter()
        .filter(|(_, e)| matches!(e, PossessionEvent::Released { .. }))
        .map(|(t, _)| *t)
        .collect();
    assert!(released.is_empty(), "{:?}", p.events);
    let st = app.world.resource::<Possession>();
    assert_ne!(st.host, st.home);
    assert_eq!(st.machine_until, None);
}

#[test]
fn targeting_costs_under_a_tenth_of_a_millisecond() {
    use fate_game::physics::Physics;
    use fate_game::possess::{Possessable, best_target};
    use fate_sim::PhysicsWorld;
    let mut s = scenarios::make("test.possess.forklift").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    app.step_ticks(1);
    let host = app.world.resource::<Possession>().host;
    let mut q = app
        .world
        .query::<(bevy_ecs::entity::Entity, &Possessable)>();
    let items: Vec<_> = q
        .iter(&app.world)
        .map(|(e, p)| (e, p.body, p.radius))
        .collect();
    let p = app.world.resource::<Physics>();
    let cands: Vec<_> = items
        .iter()
        .map(|(e, b, r)| (*e, p.world.body_state(*b).pos, *r, *b))
        .collect();
    // Twenty candidates: the scene's, repeated.
    let many: Vec<_> = cands.iter().cycle().take(20).copied().collect();
    let host_body = cands
        .iter()
        .find(|c| c.0 == host)
        .map(|c| c.3)
        .expect("host");
    let s0 = p.world.body_state(host_body);
    let n = 500;
    let t0 = std::time::Instant::now();
    let mut found = None;
    for _ in 0..n {
        found = std::hint::black_box(best_target(
            &p.world,
            host,
            s0.pos,
            s0.rot * fate_core::Vec3::NEG_Z,
            &many,
        ));
    }
    let ms = t0.elapsed().as_secs_f64() * 1e3 / f64::from(n);
    eprintln!("targeting over 20 candidates: {ms:.4} ms");
    assert!(found.is_some());
    if !cfg!(debug_assertions) {
        assert!(ms <= 0.1, "{ms} ms");
    }
}
