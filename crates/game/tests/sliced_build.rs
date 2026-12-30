//! A scene built in slices (FATE-65, the web client's load behind its title
//! menu) is the scene built whole: the same simulation, tick after tick.

use fate_core::{App, Slice};
use fate_game::physics::state_hash;
use fate_game::scenarios::{self, BuildSteps};
use fate_game::terrain::Terrain;

/// Slices that are over at once: every call does the least it can.
fn sliced(app: &mut App, steps: &mut dyn BuildSteps) -> u32 {
    let slice = Slice::until(|| 1.0, 0.0);
    let mut calls = 1;
    while !steps.step(app, &slice) {
        calls += 1;
    }
    calls
}

fn chunks(app: &App) -> Vec<fate_world::ChunkCoord> {
    let t = app.world.resource::<Terrain>();
    t.world.chunks().map(|(c, _)| *c).collect()
}

fn same(id: &str, ticks: u32) {
    let make = || scenarios::make(id).expect("registered");
    let mut whole = App::new();
    scenarios::run_scripted(&mut whole, make(), 1);

    let mut cut = App::new();
    let mut scenario = make();
    let mut steps = scenario.steps(1).expect("builds in steps");
    let calls = sliced(&mut cut, &mut *steps);
    scenarios::script(&mut cut, scenario);

    assert!(calls > 50, "{id} built in {calls} slices");
    assert_eq!(chunks(&whole), chunks(&cut), "{id}: chunks loaded");
    assert_eq!(state_hash(&whole), state_hash(&cut), "{id}: as built");
    for tick in 1..=ticks {
        whole.step_ticks(1);
        cut.step_ticks(1);
        assert_eq!(state_hash(&whole), state_hash(&cut), "{id}: tick {tick}");
    }
}

#[test]
fn mission_1_is_the_same_in_slices() {
    same("test.m1.autoplay", 240);
}

#[test]
fn quarry_rush_is_the_same_in_slices() {
    same("activity.quarry_rush", 240);
}
