//! FATE-52 pump hold: both pump stations are possessed and switched on, the
//! 90 s hold counts while they run, its three waves spawn Hollow drones,
//! and the mission completes on time.
//!
//! `cargo test --release -p fate-game --test pumps` (`PUMP_TRACE=1`).

use fate_core::{App, CurrentInputs, Tick};
use fate_game::mission::MissionRun;
use fate_game::possess::Machine;
use fate_game::scenarios;
use fate_game::waves::HoldState;

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn both_pumps_on_and_the_hold_completes_with_its_waves() {
    let mut s = scenarios::make("test.pumps").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    let mut done_tick = None;
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        if std::env::var("POSS_TRACE").is_ok() && (50..400).contains(&t) && t % 10 == 0 {
            let p = app.world.resource::<fate_game::possess::Possession>();
            eprintln!(
                "t {t} host {:?} home {:?} target {:?} hold {}",
                p.host, p.home, p.target, p.hold_ticks
            );
        }
        if std::env::var("PUMP_TRACE").is_ok() && t % 120 == 0 {
            let on = app
                .world
                .query::<&Machine>()
                .iter(&app.world)
                .filter(|m| matches!(m, Machine::Pump { on: true }))
                .count();
            let h = app
                .world
                .get_resource::<HoldState>()
                .cloned()
                .unwrap_or_default();
            eprintln!(
                "t {t} pumps on {on} hold {:.1} s waves {} alive {} killed {}",
                h.elapsed_s,
                h.waves_spawned,
                h.alive.len(),
                h.killed
            );
        }
        if done_tick.is_none() && app.world.resource::<MissionRun>().complete {
            done_tick = Some(t);
        }
    }
    let h = app.world.resource::<HoldState>().clone();
    eprintln!(
        "complete at {done_tick:?}; spawned {}, killed {}",
        h.spawned, h.killed
    );
    let on = app
        .world
        .query::<&Machine>()
        .iter(&app.world)
        .filter(|m| matches!(m, Machine::Pump { on: true }))
        .count();
    assert_eq!(on, 2, "both pumps run");
    assert_eq!(h.waves_spawned, 3);
    assert_eq!(h.spawned, 16, "4 + 5 + 7 drones");
    let t = done_tick.expect("the hold completes");
    // Switched on by about 6 s, so the 90 s hold ends near 96 s.
    assert!((5700..6000).contains(&t), "{t}");
}

/// The glb and `data/pump_station.ron` agree: the wheel's and the lever's
/// pivots, and the housing's `COL_` box.
#[test]
fn the_model_matches_the_pump_data() {
    use fate_core::Vec3;
    use fate_game::pump::PumpRules;
    let r = PumpRules::builtin();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bytes = std::fs::read(root.join(&r.model)).expect("pump glb");
    let m = fate_sim::vehicle::Model::from_glb(&bytes, &r.model).expect("parse");
    for (node, at) in [
        ("wheel", r.wheel_at),
        ("lever", r.lever_at),
        ("ANCHOR_wheel", r.wheel_at),
        ("ANCHOR_lever", r.lever_at),
    ] {
        let n = m.node(node).unwrap_or_else(|| panic!("node {node}"));
        assert!(
            n.world.pos.distance(Vec3::from(at)) < 0.02,
            "{node}: {} vs {:?}",
            n.world.pos,
            at
        );
    }
    let body = m.node("pump_station").expect("pump_station");
    let pts = m
        .points_in("COL_pump_station", &body.world)
        .expect("COL_pump_station");
    let lo = pts.iter().fold(Vec3::splat(f32::MAX), |a, p| a.min(*p));
    let hi = pts.iter().fold(Vec3::splat(f32::MIN), |a, p| a.max(*p));
    // The data box bounds the housing's hull.
    let (half, centre) = (Vec3::from(r.body.half), Vec3::from(r.body.centre));
    assert!(
        ((hi - lo) * 0.5 - half).abs().max_element() < 0.05,
        "box size {} vs {half}",
        (hi - lo) * 0.5
    );
    assert!(
        ((hi + lo) * 0.5 - centre).abs().max_element() < 0.05,
        "box centre"
    );
}
