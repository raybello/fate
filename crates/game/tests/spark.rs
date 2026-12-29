//! The spark (FATE-46, spec 07a §5; the owner's rule of 2026-12-27): when the
//! player's vehicle is wrecked the alien escapes as a spark. It flies along
//! the aim at 12 m/s for up to 15 s and highlights what it can possess
//! within 40 m; holding Possess takes the nearest over. The scrap loaner
//! comes only once the spark ends: it times out, is given up, or a machine
//! it possessed lets go.

use fate_core::{App, CurrentInputs, InputFrame, Quat, Vec3};
use fate_game::damage::{self, WreckMode, WreckRespawn, Wrecked};
use fate_game::possess::{self, BUTTON_POSSESS};
use fate_game::scavenge::BUTTON_INTERACT;
use fate_game::spark::{SparkEnd, SparkState};
use fate_game::vehicle::{self, DriverInput, PartHealth, Vehicles};
use fate_game::{garage, physics};
use fate_sim::Isometry;
use fate_sim::vehicle::{PartKind, Surface};

/// A pickup on flat ground with possession and permanent wrecks, and a
/// pump 20 m away. Returns the app, the pickup and the pump.
fn scene() -> (App, bevy_ecs::entity::Entity, bevy_ecs::entity::Entity) {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    damage::install(&mut app);
    let _ = fate_game::scenarios::fixed_box(
        &mut app,
        Vec3::new(100.0, 0.5, 100.0),
        Vec3::new(0.0, -0.5, 0.0),
        Quat::IDENTITY,
        Surface::Asphalt,
    );
    let def = fate_game::content::vehicle("vehicle.pickup_4x4_art").unwrap();
    let e = vehicle::spawn_vehicle(
        &mut app,
        &def,
        garage::library(),
        Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
    )
    .unwrap();
    app.world.entity_mut(e).insert(DriverInput(0));
    possess::install(&mut app, e);
    let pump = possess::spawn_machine_stub(&mut app, Vec3::new(20.0, 0.0, 0.0), false);
    app.world.insert_resource(WreckRespawn {
        camp: Isometry::from_pos(Vec3::new(-20.0, 0.05, 0.0)),
        vehicle: "vehicle.pickup_4x4_art".into(),
        mode: WreckMode::Permanent,
    });
    app.world.init_resource::<CurrentInputs>();
    // Settle.
    for _ in 0..30 {
        app.step_ticks(1);
    }
    (app, e, pump)
}

/// Destroys the frame: the vehicle is wrecked this tick.
fn wreck(app: &mut App, e: bevy_ecs::entity::Entity) {
    let frame = {
        let v = app
            .world
            .resource::<Vehicles>()
            .0
            .iter()
            .find(|v| v.entity == e)
            .unwrap();
        let i = v
            .assembly
            .parts
            .iter()
            .position(|p| p.kind == PartKind::Frame)
            .unwrap();
        v.parts[i]
    };
    app.world.get_mut::<PartHealth>(frame).unwrap().current = 0.0;
    app.step_ticks(1);
    assert!(app.world.get::<Wrecked>(e).is_some());
}

fn run(app: &mut App, ticks: u32, f: InputFrame) {
    for _ in 0..ticks {
        app.world.insert_resource(CurrentInputs(vec![f]));
        app.step_ticks(1);
    }
}

fn loaners(app: &App) -> usize {
    app.world.resource::<Vehicles>().0.len() - 1
}

#[test]
fn the_spark_flies_12_m_s_and_the_loaner_waits_for_its_timeout() {
    let (mut app, e, _) = scene();
    wreck(&mut app, e);
    run(&mut app, 1, InputFrame::default());
    let s = app
        .world
        .resource::<SparkState>()
        .flying
        .clone()
        .expect("a spark");
    assert_eq!(s.wreck, e);
    let start = s.pos;
    // Full throttle along the aim (yaw 0, level: towards -z) for 1 s.
    let fwd = InputFrame {
        throttle: InputFrame::axis(1.0),
        ..Default::default()
    };
    run(&mut app, 60, fwd);
    let s = app
        .world
        .resource::<SparkState>()
        .flying
        .clone()
        .expect("still flying");
    let moved = s.pos - start;
    assert!((moved.length() - 12.0).abs() < 0.3, "moved {moved}");
    assert!(moved.z < -11.5, "not along the aim: {moved}");
    // No loaner before the spark ends, well past the old 5 s.
    run(&mut app, 600, InputFrame::default());
    assert_eq!(loaners(&app), 0, "the loaner came while the spark flew");
    assert!(app.world.resource::<SparkState>().flying.is_some());
    // 15 s after it appeared it times out; the loaner follows.
    run(&mut app, 15 * 60, InputFrame::default());
    let st = app.world.resource::<SparkState>();
    assert!(st.flying.is_none());
    assert_eq!(st.ended_from(e).map(|x| x.1), Some(SparkEnd::TimedOut));
    assert_eq!(loaners(&app), 1, "no loaner after the timeout");
}

#[test]
fn the_spark_possesses_a_machine_and_the_loaner_comes_when_it_lets_go() {
    let (mut app, e, pump) = scene();
    wreck(&mut app, e);
    run(&mut app, 2, InputFrame::default());
    // The pump is 20 m away: highlighted (within 40 m).
    let s = app
        .world
        .resource::<SparkState>()
        .flying
        .clone()
        .expect("a spark");
    assert_eq!(s.highlights.first(), Some(&pump));
    // Hold Possess for the hold time (1 s).
    let hold = InputFrame {
        buttons: BUTTON_POSSESS,
        ..Default::default()
    };
    run(&mut app, 65, hold);
    let st = app.world.resource::<SparkState>();
    assert!(st.flying.is_none(), "still a spark");
    assert_eq!(
        st.ended_from(e).map(|x| x.1),
        Some(SparkEnd::Possessed(pump))
    );
    assert_eq!(app.world.resource::<possess::Possession>().host, pump);
    // While the pump is possessed there is no loaner.
    run(&mut app, 10 * 60, InputFrame::default());
    assert_eq!(loaners(&app), 0, "the loaner came during the possession");
    // The pump lets go after its 20 s; then the loaner comes.
    run(&mut app, 11 * 60, InputFrame::default());
    assert_eq!(loaners(&app), 1, "no loaner after the possession ended");
}

#[test]
fn giving_up_brings_the_loaner_at_once() {
    let (mut app, e, _) = scene();
    wreck(&mut app, e);
    run(&mut app, 2, InputFrame::default());
    assert!(app.world.resource::<SparkState>().flying.is_some());
    run(
        &mut app,
        2,
        InputFrame {
            buttons: BUTTON_INTERACT,
            ..Default::default()
        },
    );
    let st = app.world.resource::<SparkState>();
    assert_eq!(st.ended_from(e).map(|x| x.1), Some(SparkEnd::GaveUp));
    assert_eq!(loaners(&app), 1);
}

#[test]
fn a_second_players_spark_is_their_own() {
    let (mut app, first, _) = scene();
    let def = fate_game::content::vehicle("vehicle.pickup_4x4_art").unwrap();
    let at = Isometry::from_pos(Vec3::new(0.0, 0.05, 30.0));
    let second = vehicle::spawn_vehicle(&mut app, &def, garage::library(), at).unwrap();
    app.world.entity_mut(second).insert(DriverInput(1));
    possess::install(&mut app, second);
    wreck(&mut app, second);
    let step = |app: &mut App, n: u32, inputs: [InputFrame; 2]| {
        for _ in 0..n {
            app.world.insert_resource(CurrentInputs(inputs.to_vec()));
            app.step_ticks(1);
        }
    };
    let idle = InputFrame::default();
    let fwd = InputFrame {
        throttle: InputFrame::axis(1.0),
        ..Default::default()
    };
    let give_up = InputFrame {
        buttons: BUTTON_INTERACT,
        ..Default::default()
    };
    let spark = |app: &App| app.world.resource::<SparkState>().of(1).flying.clone();
    step(&mut app, 1, [idle, idle]);
    assert!(app.world.resource::<SparkState>().of(0).flying.is_none());
    let start = spark(&app).expect("a spark").pos;
    // The first player can neither steer it nor end it.
    step(&mut app, 30, [give_up, idle]);
    assert_eq!(spark(&app).expect("still flying").pos, start);
    step(&mut app, 60, [idle, fwd]);
    let moved = spark(&app).expect("still flying").pos - start;
    assert!((moved.length() - 12.0).abs() < 0.3, "moved {moved}");
    // It gives up, and its loaner comes to it.
    step(&mut app, 2, [idle, give_up]);
    let loaner = app.world.resource::<Vehicles>().0.last().unwrap().entity;
    assert!(loaner != first && loaner != second);
    assert_eq!(app.world.get::<DriverInput>(loaner), Some(&DriverInput(1)));
    let p = app.world.resource::<possess::Possession>();
    assert_eq!([0, 1].map(|s| p.of(s).unwrap().home), [first, loaner]);
}
