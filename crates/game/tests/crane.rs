//! FATE-125 acceptance: the mobile crane's hook swings as a pendulum, the
//! boom slews and luffs, the magnet picks up a crate, carries it while the
//! crane drives, and drops it.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::crane::MagnetEvent;
use fate_game::scenarios::{self, CraneProbe};

fn run(ticks: u32) -> CraneProbe {
    let mut s = scenarios::make("test.crane").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    app.world.resource::<CraneProbe>().clone()
}

#[test]
fn the_crane_swings_lifts_carries_and_drops() {
    let p = run(2500);
    let n = p.hook.len();
    eprintln!(
        "ticks {n}, events {:?}, crate at 899 {:?}",
        p.events, p.crate_pos[899]
    );
    for t in [
        0, 170, 220, 400, 899, 950, 1259, 1659, 2219, 2299, 2400, 2499,
    ] {
        if t < n {
            eprintln!(
                "t {t}: hook {:?} tip {:?} crate {:?} frame {:?} up {:.3} angles {:?}",
                p.hook[t], p.tip[t], p.crate_pos[t], p.frame[t], p.frame_up[t], p.angles[t]
            );
        }
    }
    if std::env::var("CRANE_TRACE").is_ok() {
        for t in (150..960).step_by(20) {
            let d = p.hook_down[t];
            eprintln!(
                "{t} tilt ({:.2}, {:.2}) tip ({:.2},{:.2},{:.2}) angles ({:.3}, {:.3})",
                d.x, d.z, p.tip[t].x, p.tip[t].y, p.tip[t].z, p.angles[t].0, p.angles[t].1
            );
        }
    }
    // Upright the whole time.
    assert!(p.frame_up.iter().all(|&u| u > 0.95), "the crane tipped");

    // Pendulum: the hook's swing after the slew nudge, measured by sign
    // changes of its tilt (its down axis, sideways) along the swing.
    let flat = |t: usize| {
        let d = p.hook_down[t];
        fate_core::Vec3::new(d.x, 0.0, d.z)
    };
    // Along the swing's main axis (it swings in an ellipse): the major axis
    // of the offsets' covariance.
    let pts: Vec<fate_core::Vec3> = (430..900).map(flat).collect();
    let c = pts.iter().copied().sum::<fate_core::Vec3>() / pts.len() as f32;
    let (mut sxx, mut sxz, mut szz) = (0.0f32, 0.0f32, 0.0f32);
    for q in &pts {
        let d = *q - c;
        sxx += d.x * d.x;
        sxz += d.x * d.z;
        szz += d.z * d.z;
    }
    let ang = 0.5 * libm::atan2f(2.0 * sxz, sxx - szz);
    let axis = fate_core::Vec3::new(libm::cosf(ang), 0.0, libm::sinf(ang));
    let off: Vec<f32> = pts.iter().map(|q| q.dot(axis)).collect();
    let mean = off.iter().sum::<f32>() / off.len() as f32;
    let crossings: Vec<usize> = off
        .windows(2)
        .enumerate()
        .filter(|(_, w)| (w[0] - mean) * (w[1] - mean) < 0.0)
        .map(|(i, _)| i)
        .collect();
    assert!(crossings.len() >= 4, "no swing: {crossings:?}");
    let period_s = 2.0 * (crossings[crossings.len() - 1] - crossings[0]) as f32
        / (crossings.len() - 1) as f32
        / 60.0;
    let l = (p.hook[400] - p.tip[400]).length();
    eprintln!("pendulum period {period_s:.2} s, rope to hook origin {l:.2} m");
    assert!(period_s > 1.5 && period_s < 5.0, "period {period_s}");

    // Luff: raising lifted the boom; slew: turning moved it round.
    assert!(
        p.angles[1259].1 > p.angles[950].1 + 0.3,
        "{:?}",
        (p.angles[950], p.angles[1259])
    );
    assert!(
        (p.angles[1659].0 - p.angles[1300].0).abs() > 0.5,
        "{:?}",
        (p.angles[1300], p.angles[1659])
    );

    // Magnet: attached at the press, carried up and along, then dropped.
    assert!(
        matches!(p.events.first(), Some((900, MagnetEvent::Attached { .. }))),
        "{:?}",
        p.events
    );
    assert!(p.crate_pos[1259].y > p.crate_pos[899].y + 1.0, "not lifted");
    let moved = (p.frame[2219] - p.frame[1700]).length();
    let carried = (p.crate_pos[2219] - p.crate_pos[1700]).length();
    assert!(
        moved > 5.0 && carried > moved * 0.7,
        "drove {moved}, crate {carried}"
    );
    assert!(
        p.events
            .iter()
            .any(|(t, e)| (2300..2360).contains(t) && matches!(e, MagnetEvent::Dropped { .. })),
        "{:?}",
        p.events
    );
    assert!(
        p.crate_pos[2499].y < 0.5,
        "crate did not fall: {:?}",
        p.crate_pos[2499]
    );
}

/// Owner playtest: an item swung into a truck's bed stays pickable. The
/// crane slews its boom out to the side, a pickup parks with its bed under
/// the magnet and a crate welds into the bed, then E lifts it back out of
/// the bed's manifest.
#[test]
fn the_magnet_lifts_cargo_back_out_of_a_bed() {
    use fate_core::{InputFrame, Vec3};
    use fate_game::cargo::{CargoQueue, LoadCargo};
    use fate_game::crane::{self, BUTTON_VERB_C, Magnets};
    use fate_game::possess::BUTTON_VERB_A;
    use fate_game::scavenge::BUTTON_INTERACT;
    use fate_game::vehicle::{self, BUTTON_HANDBRAKE, Vehicles};
    use fate_sim::{Isometry, PhysicsWorld as _};

    let mut s = scenarios::make("test.crane").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    let held = |b: u32| InputFrame {
        brake: 255,
        buttons: b | BUTTON_HANDBRAKE,
        ..Default::default()
    };
    let step = |app: &mut App, b: u32| {
        app.world.insert_resource(CurrentInputs(vec![held(b)]));
        app.step_ticks(1);
    };
    let rig = crane::rigs(&app.world)[0];
    // Slew a quarter turn left, then raise the boom until the magnet face is
    // about 2.5 m up (it coasts on past 1.9 m): over a pickup's bed with room
    // for a crate.
    for _ in 0..1200 {
        let (slew, _) = crane::angles(&app.world, &rig);
        let face = crane::magnet_face(&app.world, &rig).0;
        let mut b = 0;
        if slew < 1.55 {
            b |= BUTTON_VERB_C;
        }
        if face.y < 1.9 {
            b |= BUTTON_VERB_A;
        }
        if b == 0 {
            break;
        }
        step(&mut app, b);
    }
    for _ in 0..360 {
        step(&mut app, 0);
    }
    let face = crane::magnet_face(&app.world, &rig).0;
    // The pickup faces −Z with its bed 1.66 m behind its centre.
    let def = fate_game::content::vehicle("vehicle.pickup_4x4_art").expect("pickup");
    vehicle::spawn_vehicle(
        &mut app,
        &def,
        fate_game::garage::library(),
        Isometry::from_pos(Vec3::new(face.x, 0.3, face.z - 1.66)),
    )
    .expect("pickup");
    let truck = app.world.resource::<Vehicles>().0.len() - 1;
    for _ in 0..120 {
        step(&mut app, 0);
    }
    app.world.resource_mut::<CargoQueue>().0.push(LoadCargo {
        vehicle: truck,
        item_id: "cargo.crate_large".into(),
        at: None,
        strapped: false,
    });
    for _ in 0..240 {
        step(&mut app, 0);
    }
    let in_bed = |app: &App| {
        app.world.resource::<Vehicles>().0[truck]
            .cargo
            .as_ref()
            .map_or(0, |c| c.manifest.entries.len())
    };
    assert_eq!(in_bed(&app), 1, "the crate did not load");
    assert!(
        crane::magnet_target(&app.world, &rig).is_some(),
        "the crate in the bed is not a magnet target (face {face:?})"
    );
    let mut attached = None;
    for _ in 0..3 {
        step(&mut app, BUTTON_INTERACT);
        if let Some(e) = app
            .world
            .resource::<crane::MagnetEvents>()
            .events
            .iter()
            .find(|e| matches!(e, MagnetEvent::Attached { .. }))
        {
            attached = Some(e.clone());
        }
    }
    let Some(MagnetEvent::Attached {
        from_cargo, body, ..
    }) = attached
    else {
        panic!("the magnet did not pick the crate up");
    };
    assert_eq!(from_cargo.as_deref(), Some("cargo.crate_large"));
    assert_eq!(in_bed(&app), 0, "the crate is still in the manifest");
    assert!(
        app.world
            .resource::<Magnets>()
            .held
            .contains_key(&rig.entity)
    );
    // Raising the boom lifts it clear of the bed.
    let y0 = app
        .world
        .resource::<fate_game::physics::Physics>()
        .world
        .body_state(body)
        .pos
        .y;
    for _ in 0..180 {
        step(&mut app, BUTTON_VERB_A);
    }
    let y1 = app
        .world
        .resource::<fate_game::physics::Physics>()
        .world
        .body_state(body)
        .pos
        .y;
    assert!(y1 > y0 + 0.5, "not lifted: {y0} -> {y1}");
}
