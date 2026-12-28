//! FATE-52 pipe sections: six collected at the depot by driving through
//! them fill the bed and are unloaded at the drop-off; a 60 km/h crash
//! with them loose breaks some, and each broken one comes back at the depot.
//!
//! `cargo test --release -p fate-game --test pipes` (`PIPE_TRACE=1` prints
//! the run every half second).

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scavenge::Pickup;
use fate_game::scenarios::{self, DEPOT_AT, PipeProbe};

fn run(id: &str) -> App {
    let mut s = scenarios::make(id).expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        if std::env::var("PIPE_TRACE").is_ok() && t % 30 == 0 {
            let p = app.world.resource::<PipeProbe>();
            let st = app
                .world
                .resource::<fate_game::physics::Physics>()
                .world
                .body_state(p.frame);
            use fate_sim::PhysicsWorld as _;
            eprintln!(
                "t {t} z {:.1} v {:.1} bed {} delivered {} broken {} respawned {}",
                st.pos.z,
                st.lin_vel.length(),
                fate_game::haul::bed_count(&app.world, 0, fate_game::scenarios::PIPE),
                p.delivered,
                p.broken,
                p.respawned
            );
        }
    }
    app
}

fn depot_pickups(app: &mut App) -> usize {
    let bodies: Vec<_> = {
        let mut pq = app.world.query::<&Pickup>();
        pq.iter(&app.world).map(|p| p.body).collect()
    };
    use fate_sim::PhysicsWorld as _;
    let phys = &app.world.resource::<fate_game::physics::Physics>().world;
    bodies
        .iter()
        .filter(|b| phys.body_exists(**b))
        .filter(|b| {
            let p = phys.body_state(**b).pos;
            libm::hypotf(p.x - DEPOT_AT.x, p.z - DEPOT_AT.z) < 5.0
        })
        .count()
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn six_pipes_collected_at_the_depot_are_unloaded_at_the_drop_off() {
    let mut app = run("test.pipes");
    let p = app.world.resource::<PipeProbe>().clone();
    eprintln!(
        "all six in the bed at tick {:?}; delivered {}; broken {}",
        p.all_loaded_tick, p.delivered, p.broken
    );
    assert_eq!(p.peak_in_bed, 6, "the bed held {}", p.peak_in_bed);
    assert!(p.all_loaded_tick.is_some());
    assert_eq!(p.delivered, 6);
    assert_eq!(p.broken, 0);
    assert_eq!(depot_pickups(&mut app), 0, "pipes left at the depot");
    let laid = app
        .world
        .query::<&fate_game::haul::Delivered>()
        .iter(&app.world)
        .count();
    assert_eq!(laid, 6);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_crash_breaks_pipes_and_they_come_back_at_the_depot() {
    let mut app = run("test.pipes.crash");
    let p = app.world.resource::<PipeProbe>().clone();
    let back = depot_pickups(&mut app);
    eprintln!(
        "peak {:.1} m/s; broken {}; respawned {}; at the depot {back}",
        p.peak_mps, p.broken, p.respawned
    );
    assert!(p.peak_mps > 15.0, "{}", p.peak_mps);
    assert!(p.broken >= 1, "nothing broke");
    assert_eq!(p.respawned, p.broken);
    assert_eq!(back as u32, p.broken);
}
