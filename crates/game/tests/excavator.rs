//! FATE-52 excavator acceptance: an autopilot digs the 60 m channel to its
//! 70 % in the time Mission 2 allows, and slewing the arm into a parked
//! pickup stalls the arm instead of launching the pickup.
//!
//! `cargo test --release -p fate-game --test excavator`
//! (`EXC_TRACE=1` prints the run every second).

use fate_core::{App, CurrentInputs, Tick};
use fate_game::excavator::Excavator;
use fate_game::scenarios::{self, ExcavatorProbe, Scenario};

fn run(id: &str) -> (App, Box<dyn Scenario>) {
    let mut scenario = scenarios::make(id).expect("registered");
    let mut app = App::new();
    scenario.build(&mut app, 7);
    let ticks = scenario.default_ticks();
    for t in 0..ticks {
        let inputs = scenario.inputs(Tick(t));
        app.world.insert_resource(CurrentInputs(inputs));
        app.step_ticks(1);
        if std::env::var("EXC_TRACE").is_ok() && t % 60 == 0 {
            let p = app.world.resource::<ExcavatorProbe>();
            let x = app.world.get::<Excavator>(p.excavator).expect("excavator");
            eprintln!(
                "t {t} boom {:.2} stroke {:.2} slew {:.2} digs {} stalls {} progress {:.2} pickup peak {:.2}",
                x.boom, x.stroke, x.slew, x.digs, x.stalls, p.progress, p.peak_pickup_mps
            );
        }
        if app.world.resource::<ExcavatorProbe>().done_tick.is_some() {
            break;
        }
    }
    (app, scenario)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_autopilot_digs_the_channel_to_70_percent() {
    let (app, _) = run("test.excavator");
    let p = app.world.resource::<ExcavatorProbe>();
    let x = app.world.get::<Excavator>(p.excavator).expect("excavator");
    let done = p
        .done_tick
        .unwrap_or_else(|| panic!("not dug: {:.2} after {} digs", p.progress, x.digs));
    eprintln!(
        "dug to {:.2} at tick {done} ({:.0} s) in {} digs",
        p.progress,
        done as f32 / 60.0,
        x.digs
    );
    assert!(p.progress >= 0.7);
    // Within three minutes.
    assert!(done < 10_800, "{done}");
    // The pickup, parked away from the dig, never moved.
    assert!(p.peak_pickup_mps < 0.2, "{}", p.peak_pickup_mps);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn slewing_into_a_parked_pickup_stalls_instead_of_launching_it() {
    let (app, _) = run("test.excavator.swing");
    let p = app.world.resource::<ExcavatorProbe>();
    let x = app.world.get::<Excavator>(p.excavator).expect("excavator");
    eprintln!(
        "slew {:.2} rad, {} stall ticks, pickup peak {:.3} m/s",
        x.slew, x.stalls, p.peak_pickup_mps
    );
    // The arm reached the pickup and the stall held it there for the rest
    // of the run.
    assert!(x.stalls > 300, "{}", x.stalls);
    assert!(x.slew < -0.3, "{}", x.slew);
    // The pickup was nudged at most, never launched.
    assert!(p.peak_pickup_mps < 0.5, "{}", p.peak_pickup_mps);
}

/// The glb (posed at rest) and `data/excavator.ron` agree: every part's
/// pivot and turn, the teeth, and each part's `COL_*` box.
#[test]
fn the_model_matches_the_rig_data() {
    use fate_core::{Quat, Vec3};
    use fate_game::excavator::{ExcavatorRules, PARTS};
    use fate_sim::Isometry;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let r = ExcavatorRules::builtin();
    let bytes = std::fs::read(root.join(&r.model)).expect("excavator glb");
    let m = fate_sim::vehicle::Model::from_glb(&bytes, &r.model).expect("parse");
    let base = Isometry {
        pos: Vec3::ZERO,
        rot: Quat::IDENTITY,
    };
    let poses = r.poses(base, 0.0, r.rest_boom_deg.to_radians(), 0.0);
    for (i, name) in PARTS.iter().enumerate() {
        let n = m.node(name).unwrap_or_else(|| panic!("node {name}"));
        assert!(
            n.world.pos.distance(poses[i].pos) < 0.01,
            "{name}: {} vs {}",
            n.world.pos,
            poses[i].pos
        );
        assert!(n.world.rot.dot(poses[i].rot).abs() > 0.9999, "{name}: turn");
        // The part's box in data is its COL_ box, in the part's frame.
        let hull = r.hulls.all()[i];
        let pts = m
            .points_in(&format!("COL_{name}"), &n.world)
            .unwrap_or_else(|| panic!("COL_{name}"));
        let lo = pts.iter().fold(Vec3::splat(f32::MAX), |a, p| a.min(*p));
        let hi = pts.iter().fold(Vec3::splat(f32::MIN), |a, p| a.max(*p));
        let (half, centre) = (Vec3::from(hull.half), Vec3::from(hull.centre));
        assert!(
            ((hi - lo) * 0.5 - half).abs().max_element() < 0.02,
            "COL_{name} size"
        );
        assert!(
            ((hi + lo) * 0.5 - centre).abs().max_element() < 0.02,
            "COL_{name} centre"
        );
    }
    let teeth = m.node("ANCHOR_teeth").expect("ANCHOR_teeth").world.pos;
    assert!(teeth.distance(r.teeth(&poses[4])) < 0.01, "teeth {teeth}");
    for t in ["track_l", "track_r"] {
        assert!(m.node(t).is_some(), "{t}");
    }
}

/// The running gear (FATE-135 follow-up): every wheel node data names is in
/// the glb, a child of the undercarriage, its own mesh turning about its
/// origin (its axle: the mesh's bounds are centred on it), and level with
/// its tread's x so it sits inside the loop.
#[test]
fn the_running_gear_turns_about_its_axles_inside_the_loops() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let r = fate_game::excavator::ExcavatorRules::builtin();
    let bytes = std::fs::read(root.join(&r.model)).expect("excavator glb");
    let m = fate_sim::vehicle::Model::from_glb(&bytes, &r.model).expect("parse");
    assert_eq!(r.treads.wheels.len(), r.treads.nodes.len());
    for (tread, wheels) in r.treads.nodes.iter().zip(&r.treads.wheels) {
        let t = m.node(tread).expect("tread node");
        assert!(wheels.len() >= 9, "{tread}: {} wheels", wheels.len());
        for name in wheels {
            let n = m.node(name).unwrap_or_else(|| panic!("node {name}"));
            assert_eq!(n.parent.as_deref(), Some("excavator"), "{name}");
            let (lo, hi) = n.bounds().unwrap_or_else(|| panic!("{name} has no mesh"));
            let centre = (lo + hi) * 0.5;
            assert!(
                centre.length() < 0.01,
                "{name}: centre {centre} off its axle"
            );
            assert!(
                (n.world.pos.x - t.world.pos.x).abs() < 0.01,
                "{name} at x {} vs {tread} at {}",
                n.world.pos.x,
                t.world.pos.x
            );
        }
    }
}
