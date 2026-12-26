//! `test.dig.drive` acceptance (FATE-29, spec 06b §8): a pickup drives over
//! terrain being dug, with no tunnelling or fall-through, within the collider
//! budget, and the soil clumps settle and re-voxelise.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios::{self, DigProbe};
use fate_game::terrain::Terrain;

fn run(ticks: u32) -> App {
    let mut s = scenarios::make("test.dig.drive").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    app
}

#[test]
fn the_pickup_drives_over_fresh_digs_without_falling_through() {
    let app = run(720);
    let p = app.world.resource::<DigProbe>().clone();
    let t = app.world.resource::<Terrain>();
    // It got across the trench and along the whole groove (60 digs).
    assert!(p.frame_z < -60.0, "stopped at z = {}", p.frame_z);
    // The trench (9), the groove (60) and the explosion (1), at least.
    assert!(t.stats.edits >= 70, "{:?}", t.stats);
    // No wheel centre ever inside the ground, and the frame never sank.
    assert!(p.min_wheel_clearance > 0.0, "{p:?}");
    assert!(p.min_frame_height > 0.5, "{p:?}");
    // The count budget is never exceeded.
    assert!(p.max_rebuilds <= 2, "{p:?}");
    assert!(t.colliders.history.iter().all(|h| h.rebuilds <= 2));
}

#[test]
fn clumps_settle_and_revoxelise() {
    let app = run(720);
    let t = app.world.resource::<Terrain>();
    assert_eq!(
        t.stats.clumps_spawned, 12,
        "the explosion throws the most clumps"
    );
    assert_eq!(t.stats.clumps_settled, 12, "{:?}", t.stats);
    assert!(t.clumps.is_empty());
}

#[test]
fn runs_are_deterministic() {
    let a = run(360);
    let b = run(360);
    assert_eq!(
        fate_game::physics::state_hash(&a),
        fate_game::physics::state_hash(&b)
    );
    let (ta, tb) = (a.world.resource::<Terrain>(), b.world.resource::<Terrain>());
    assert_eq!(ta.world.hash(), tb.world.hash());
    assert_eq!(ta.colliders.log, tb.colliders.log);
}
