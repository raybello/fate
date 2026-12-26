//! FATE-19 acceptance: `test.longdrive` drives 20 km with the floating origin, keeps
//! wheel contact jitter and joint error under 1 mm in the last kilometre, and two
//! runs give the same state hashes.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::origin::LastShift;
use fate_game::physics;
use fate_game::scenarios::{LongDrive, LongDriveProbe, Scenario};

fn run(ticks: u32) -> (LongDriveProbe, Vec<u64>, u32) {
    let mut app = App::new();
    let mut s = LongDrive::default();
    s.build(&mut app, 1);
    let mut probe = LongDriveProbe::default();
    let mut hashes = Vec::new();
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        probe.sample(&app, 20_000.0);
        if (t + 1) % 600 == 0 {
            hashes.push(physics::state_hash(&app));
        }
    }
    let shifts = app.world.resource::<LastShift>().count;
    (probe, hashes, shifts)
}

#[test]
fn twenty_km_with_the_floating_origin() {
    let (p, hashes, shifts) = run(LongDrive::default().default_ticks());
    assert!(
        p.distance_m >= 20_000.0,
        "only {:.0} m driven",
        p.distance_m
    );
    assert!(shifts >= 19, "{shifts} origin shifts");
    assert!(
        p.max_local_distance_m <= 1024.5,
        "sim space reached {} m",
        p.max_local_distance_m
    );
    assert!(
        p.max_lateral_m < 2.0,
        "left the centre line by {} m",
        p.max_lateral_m
    );
    assert!(
        p.max_wheel_jitter_last_km_m < 1.0e-3,
        "wheel jitter {} mm in the last km",
        p.max_wheel_jitter_last_km_m * 1e3
    );
    assert!(
        p.max_joint_error_last_km_m < 1.0e-3,
        "joint error {} mm in the last km",
        p.max_joint_error_last_km_m * 1e3
    );
    // A second run over the first 6,000 ticks (two origin shifts) is bit-identical.
    let (_, again, _) = run(6_000);
    assert_eq!(&hashes[..again.len()], &again[..]);
}
