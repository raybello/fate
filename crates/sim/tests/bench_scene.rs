//! Checks on the FATE-13 benchmark scene builder and the high-speed impact test.
#![cfg(feature = "rapier")]

use fate_sim::bench::{self, PickupParams, SceneParams, Stability};
use fate_sim::*;

#[test]
fn scene_has_the_spec_counts() {
    let mut w = RapierWorld::new();
    let s = bench::vehicles30(&mut w, &SceneParams::default());
    assert_eq!(s.vehicles.len(), 30);
    // FATE-101: intact fixed parts (panels, internals, bed, mount) are merged
    // as compound colliders on the frame, and rear hubs fold into rear arms
    // (11 dynamic bodies per pickup instead of 25).
    assert!(s.vehicles.iter().all(|v| v.bodies.len() == 11));
    assert_eq!(s.cargo.len(), 300);
    assert_eq!(s.straps.len(), 150);
    // 330 vehicle bodies + 300 cargo + terrain.
    assert_eq!(s.bodies, 631);
}

/// A small variant (2 pickups) runs stably and deterministically.
#[test]
fn small_scene_is_deterministic() {
    let run = || {
        let mut w = RapierWorld::new();
        let p = SceneParams {
            grid: (2, 1),
            ..SceneParams::default()
        };
        let mut s = bench::vehicles30(&mut w, &p);
        let cfg = StepConfig::default();
        let mut ev = Vec::new();
        let mut st = Stability::default();
        let mut hashes = Vec::new();
        for t in 0..180 {
            s.drive(&mut w, t);
            w.step(&cfg, &mut ev);
            s.probe(&w, &mut st);
            if t % 60 == 59 {
                hashes.push(w.state_hash());
            }
        }
        (hashes, st)
    };
    let (a, sa) = run();
    let (b, _) = run();
    assert_eq!(a, b);
    assert_eq!(sa.nan_bodies, 0);
    assert_eq!(sa.overspeed_bodies, 0);
    assert_eq!(sa.wheel_tunnelling, 0);
    assert!(sa.max_speed_ms > 1.0, "the pickups should drive");
}

#[test]
fn impact_at_160kmh_does_not_explode() {
    let mut w = RapierWorld::new();
    let r = bench::high_speed_impact(&mut w, &StepConfig::default(), &PickupParams::default());
    assert!(
        r.speed_before_ms > 40.0,
        "speed before impact {}",
        r.speed_before_ms
    );
    assert!(r.pass(), "{r:?}");
}

/// The same scene and impact test on Jolt (FATE-14).
#[cfg(feature = "jolt")]
mod jolt {
    use fate_sim::bench::{self, PickupParams, SceneParams, Stability};
    use fate_sim::*;

    #[test]
    fn small_scene_is_deterministic_on_jolt() {
        let run = || {
            let mut w = JoltWorld::new();
            let p = SceneParams {
                grid: (2, 1),
                ..SceneParams::default()
            };
            let mut s = bench::vehicles30(&mut w, &p);
            let cfg = StepConfig::default();
            let mut ev = Vec::new();
            let mut st = Stability::default();
            let mut hashes = Vec::new();
            for t in 0..180 {
                s.drive(&mut w, t);
                w.step(&cfg, &mut ev);
                s.probe(&w, &mut st);
                if t % 60 == 59 {
                    hashes.push(w.state_hash());
                }
            }
            (hashes, st)
        };
        let (a, sa) = run();
        let (b, _) = run();
        assert_eq!(a, b);
        assert_eq!(sa.nan_bodies, 0);
        assert_eq!(sa.overspeed_bodies, 0);
        assert!(sa.max_speed_ms > 1.0, "the pickups should drive");
    }

    #[test]
    fn impact_at_160kmh_does_not_explode_on_jolt() {
        let mut w = JoltWorld::new();
        let r = bench::high_speed_impact(&mut w, &StepConfig::default(), &PickupParams::default());
        assert!(
            r.speed_before_ms > 40.0,
            "speed before impact {}",
            r.speed_before_ms
        );
        assert!(r.pass(), "{r:?}");
    }
}
