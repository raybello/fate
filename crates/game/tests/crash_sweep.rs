//! FATE-106 acceptance: the 80 km/h crash keeps every joint within 2 cm
//! across small tuning changes, thanks to the impact solver boost (ADR 0005).
//! Each variant is its own test so they run in parallel.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::content;
use fate_game::scenarios::{PickupProbe, PickupTest, PickupTestKind, Scenario};
use fate_sim::vehicle::{PartLibrary, PartStats};

/// The embedded parts with one tuning change.
fn variant(kind: &str, v: f32) -> PartLibrary {
    let mut lib = content::library().expect("parts");
    match kind {
        "final" => {
            if let Some(PartStats::Gearbox(g)) =
                lib.parts.get_mut("trans.manual5").map(|p| &mut p.stats)
            {
                g.final_drive = v;
            }
        }
        // Move mass between the art frame and its bed.
        "bed" => {
            lib.parts.get_mut("bed.pickup_utility").expect("bed").mass += v;
            lib.parts.get_mut("frame.pickup_art").expect("frame").mass -= v;
        }
        "arm" => {
            for id in ["arm.trailing_front", "arm.trailing_rear"] {
                lib.parts.get_mut(id).expect("arm").mass = v;
            }
        }
        _ => {}
    }
    lib
}

fn crash_error(kind: &str, v: f32) -> f32 {
    let mut s = PickupTest(PickupTestKind::Crash);
    let mut app = App::new();
    s.build_with_library(&mut app, 1, Some(variant(kind, v)));
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    let p = app.world.resource::<PickupProbe>();
    let impact = p.vel.iter().map(|u| u.length()).fold(0.0, f32::max);
    assert!(
        impact * 3.6 > 75.0,
        "{kind}={v}: hit at {} km/h",
        impact * 3.6
    );
    p.max_joint_error()
}

macro_rules! sweep {
    ($($name:ident: $kind:literal = $v:expr;)*) => {$(
        #[test]
        fn $name() {
            let e = crash_error($kind, $v);
            eprintln!("crash sweep {}={}: max joint error {:.2} mm", $kind, $v, e * 1e3);
            assert!(e <= 0.02, "{}={}: joint error {} m", $kind, $v, e);
        }
    )*};
}

sweep! {
    base: "base" = 0.0;
    final_3_9: "final" = 3.9;
    final_4_0: "final" = 4.0;
    final_4_2: "final" = 4.2;
    final_4_3: "final" = 4.3;
    bed_minus_25: "bed" = -25.0;
    bed_plus_25: "bed" = 25.0;
    bed_plus_50: "bed" = 50.0;
    arm_35: "arm" = 35.0;
    arm_45: "arm" = 45.0;
}
