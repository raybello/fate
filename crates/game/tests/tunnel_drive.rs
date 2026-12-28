//! FATE-133 acceptance: a tunnel dug through a hill lets the pickup drive
//! through with no collider gaps: no wheel centre inside the ground, the
//! frame never below the floor, no wheel on a stale collider, and it comes
//! out the far side.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios::{self, HILL_Z, TunnelProbe};
use fate_game::terrain::Terrain;

fn run(ticks: u32) -> App {
    let mut s = scenarios::make("test.tunnel.drive").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    app
}

#[test]
fn the_pickup_drives_through_a_freshly_dug_tunnel() {
    let app = run(840);
    let p = app.world.resource::<TunnelProbe>().clone();
    let t = app.world.resource::<Terrain>();
    // The tunnel was dug (14 segments, a box and a roof stroke each)
    // before the pickup set off.
    assert!(t.stats.edits >= 28, "{:?}", t.stats);
    assert!(p.dug_tick < scenarios::DRIVE_FROM, "{p:?}");
    // Through the hill and out the other side.
    assert!(
        p.frame_z < HILL_Z - 20.0,
        "stopped at z = {} ({p:?})",
        p.frame_z
    );
    // No wheel centre ever inside the ground, the frame never sank below
    // the floor, and no wheel stood on a stale collider.
    assert!(p.min_wheel_clearance > 0.0, "{p:?}");
    assert!(p.min_frame_height > 0.2, "{p:?}");
    assert_eq!(p.stale_wheel_ticks, 0, "{p:?}");
}
