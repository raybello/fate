//! Getting back on the wheels (`fate_game::self_right`): hold 2 s on the
//! roof or on a side, no damage, a 10 s cooldown, and room to stand.

use fate_core::{App, CurrentInputs, InputFrame, Quat, Vec3};
use fate_game::physics::Physics;
use fate_game::scenarios::{ON_ROOF, ON_SIDE, SELF_RIGHT_VEHICLE, fixed_box, lay, self_right_yard};
use fate_game::self_right::{self, BUTTON_SELF_RIGHT, SelfRight, SelfRightRules};
use fate_game::sim_host::SimHost;
use fate_game::vehicle::{DriverInput, PartHealth, Vehicles};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

/// A flat yard with one pickup lying at `at`.
fn yard(at: Isometry) -> App {
    let mut app = App::new();
    self_right_yard(&mut app);
    lay(&mut app.world, 0, at);
    app
}

fn step(app: &mut App, ticks: u32, buttons: u32) {
    for _ in 0..ticks {
        app.world.insert_resource(CurrentInputs(vec![InputFrame {
            buttons,
            ..Default::default()
        }]));
        app.step_ticks(1);
    }
}

/// Vehicle `v`'s frame: position, up axis' world y, heading.
fn frame(app: &App, v: usize) -> (Vec3, f32, Vec3) {
    let e = &app.world.resource::<Vehicles>().0[v];
    let s = app
        .world
        .resource::<Physics>()
        .world
        .body_state(e.assembly.root);
    (s.pos, (s.rot * Vec3::Y).y, s.rot * Vec3::NEG_Z)
}

fn count(app: &App) -> u32 {
    app.world.resource::<Vehicles>().0[0].self_right.count
}

/// Every part's health and whether it is on.
fn health(app: &App) -> Vec<(bool, f32)> {
    app.world
        .resource::<Vehicles>()
        .0
        .iter()
        .flat_map(|e| e.assembly.parts.iter().zip(&e.parts))
        .map(|(p, e)| {
            let h = app.world.get::<PartHealth>(*e).map_or(0.0, |h| h.current);
            (p.attached, h)
        })
        .collect()
}

#[test]
fn two_seconds_on_the_roof_or_a_side_stands_it_up_without_damage() {
    let other = Quat::from_xyzw(0.0, 0.0, -ON_SIDE.z, ON_SIDE.w);
    for (name, rot, y) in [
        ("roof", ON_ROOF, 2.1),
        ("left", ON_SIDE, 1.2),
        ("right", other, 1.2),
    ] {
        let mut app = yard(Isometry {
            pos: Vec3::new(3.0, y, 5.0),
            rot,
        });
        step(&mut app, 60, 0);
        let (at, up, heading) = frame(&app, 0);
        assert!(up < 0.5, "{name}: it lies there ({up})");
        let before = health(&app);
        step(&mut app, 119, BUTTON_SELF_RIGHT);
        assert_eq!(count(&app), 0, "{name}: not before 2 s");
        step(&mut app, 1, BUTTON_SELF_RIGHT);
        assert_eq!(count(&app), 1, "{name}: at 2 s");
        step(&mut app, 180, 0);
        let (now, up, facing) = frame(&app, 0);
        assert!(up > 0.98, "{name}: it stands ({up})");
        assert!(
            (now - at).with_y(0.0).length() < 1.5,
            "{name}: where it lay, {at} to {now}"
        );
        assert!(
            facing.dot(heading.with_y(0.0).normalize()) > 0.95,
            "{name}: facing the same way"
        );
        assert_eq!(health(&app), before, "{name}: no damage");
    }
}

#[test]
fn letting_go_starts_again_and_an_upright_vehicle_ignores_it() {
    let mut app = yard(Isometry {
        pos: Vec3::new(0.0, 2.1, 0.0),
        rot: ON_ROOF,
    });
    step(&mut app, 60, 0);
    step(&mut app, 100, BUTTON_SELF_RIGHT);
    step(&mut app, 1, 0);
    step(&mut app, 100, BUTTON_SELF_RIGHT);
    assert_eq!(count(&app), 0);
    step(&mut app, 20, BUTTON_SELF_RIGHT);
    assert_eq!(count(&app), 1);
    // Upright now: past the cooldown, holding does nothing.
    step(&mut app, 900, BUTTON_SELF_RIGHT);
    assert_eq!(count(&app), 1);
}

#[test]
fn the_cooldown_is_ten_seconds() {
    let mut app = yard(Isometry {
        pos: Vec3::new(0.0, 2.1, 0.0),
        rot: ON_ROOF,
    });
    step(&mut app, 60, 0);
    step(&mut app, 120, BUTTON_SELF_RIGHT);
    assert_eq!(count(&app), 1);
    let s = self_right::status(&app.world, 0).expect("driven");
    assert!(
        (s.cooldown_s - 10.0).abs() < 0.1 && s.cooldown_frac > 0.99,
        "{s:?}"
    );
    lay(
        &mut app.world,
        0,
        Isometry {
            pos: Vec3::new(0.0, 2.1, 0.0),
            rot: ON_ROOF,
        },
    );
    // 10 s of cooldown, then the hold.
    step(&mut app, 600 + 118, BUTTON_SELF_RIGHT);
    assert_eq!(count(&app), 1);
    step(&mut app, 3, BUTTON_SELF_RIGHT);
    assert_eq!(count(&app), 2);
}

#[test]
fn it_goes_aside_from_a_wall_and_waits_without_room() {
    // On its side against a wall, too near to stand up on the spot.
    let mut app = yard(Isometry {
        pos: Vec3::new(0.0, 1.2, 0.0),
        rot: ON_SIDE,
    });
    let wall = |app: &mut App, x: f32| {
        let _ = fixed_box(
            app,
            Vec3::new(0.2, 2.0, 8.0),
            Vec3::new(x, 2.0, 0.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
    };
    let at = frame(&app, 0).0.x;
    wall(&mut app, at + 0.9);
    step(&mut app, 60, 0);
    step(&mut app, 120, BUTTON_SELF_RIGHT);
    assert_eq!(count(&app), 1);
    step(&mut app, 120, 0);
    let (p, up, _) = frame(&app, 0);
    assert!(up > 0.98, "{up}");
    assert!(p.x < at + 0.9 - 0.2 - 0.8, "clear of the wall: {p}");

    // Walls just clear of it on both sides, nearer than it is wide, and more
    // of them all round: held, but it stays down.
    let mut app = yard(Isometry {
        pos: Vec3::new(0.0, 1.2, 0.0),
        rot: ON_SIDE,
    });
    step(&mut app, 60, 0);
    let (lo, hi) = {
        let p = &app.world.resource::<Physics>().world;
        let e = &app.world.resource::<Vehicles>().0[0];
        e.assembly
            .parts
            .iter()
            .filter(|part| part.attached)
            .filter_map(|part| p.body_bounds(part.body))
            .fold((f32::MAX, f32::MIN), |(l, h), (a, b)| {
                (l.min(a.x), h.max(b.x))
            })
    };
    for k in 0..5 {
        wall(&mut app, lo - 0.22 - k as f32);
        wall(&mut app, hi + 0.22 + k as f32);
    }
    step(&mut app, 60, 0);
    step(&mut app, 300, BUTTON_SELF_RIGHT);
    assert_eq!(count(&app), 0);
    let s = self_right::status(&app.world, 0).expect("driven");
    assert_eq!(s.progress, 1.0, "ready as soon as there is room");
}

#[test]
fn on_a_slope_it_stands_along_the_ground() {
    let mut app = yard(Isometry {
        pos: Vec3::new(0.0, 6.0, 0.0),
        rot: ON_ROOF,
    });
    // 15 degrees about Z.
    let tilt = Quat::from_xyzw(0.0, 0.0, 0.130_526_2, 0.991_444_9);
    let _ = fixed_box(
        &mut app,
        Vec3::new(12.0, 0.5, 12.0),
        Vec3::new(0.0, 3.0, 0.0),
        tilt,
        Surface::Asphalt,
    );
    step(&mut app, 120, 0);
    let before = health(&app);
    step(&mut app, 120, BUTTON_SELF_RIGHT);
    assert_eq!(count(&app), 1);
    let e = &app.world.resource::<Vehicles>().0[0];
    let s = app
        .world
        .resource::<Physics>()
        .world
        .body_state(e.assembly.root);
    assert!(
        (s.rot * Vec3::Y).dot(tilt * Vec3::Y) > 0.99,
        "along the slope"
    );
    step(&mut app, 60, 0);
    assert_eq!(health(&app), before, "no damage");
}

#[test]
fn a_rig_stands_up_with_its_trailer_still_on() {
    let mut app = yard(Isometry::from_pos(Vec3::new(30.0, 0.05, 30.0)));
    let load = |id: &str| fate_game::content::vehicle(id).expect("embedded vehicle");
    let (t, _) = fate_game::tow::spawn_rig(
        &mut app.world,
        &load("vehicle.semi_tractor"),
        &load("vehicle.trailer"),
        fate_game::garage::library(),
        Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
    )
    .expect("rig");
    // The rig is the driven vehicle; the pickup is parked.
    let parked = app.world.resource::<Vehicles>().0[0].entity;
    app.world.entity_mut(parked).remove::<DriverInput>();
    app.world.entity_mut(t).insert(DriverInput(0));
    step(&mut app, 30, 0);
    // Roll both over about the ground under the tractor, as one.
    app.world
        .resource_scope(|world, mut vs: bevy_ecs::prelude::Mut<Vehicles>| {
            let mut p = world.resource_mut::<Physics>();
            for e in &mut vs.0[1..] {
                for part in &e.assembly.parts {
                    let mut s = p.world.body_state(part.body);
                    s.pos = Vec3::new(0.0, 2.6, 0.0) + ON_SIDE * (s.pos - Vec3::new(0.0, 1.0, 0.0));
                    s.rot = ON_SIDE * s.rot;
                    (s.lin_vel, s.ang_vel) = (Vec3::ZERO, Vec3::ZERO);
                    p.world.set_body_state(part.body, &s);
                }
            }
        });
    step(&mut app, 120, 0);
    assert!(
        frame(&app, 1).1 < 0.5 && frame(&app, 2).1 < 0.5,
        "both lie on a side"
    );
    let on = |app: &App| {
        let joint = app.world.resource::<fate_game::tow::Couplings>().0[0].joint;
        app.world.resource::<Physics>().world.joint_exists(joint)
    };
    assert!(on(&app), "still coupled");
    let before = health(&app);
    step(&mut app, 120, BUTTON_SELF_RIGHT);
    step(&mut app, 120, 0);
    assert_eq!(app.world.resource::<Vehicles>().0[1].self_right.count, 1);
    assert!(
        frame(&app, 1).1 > 0.98 && frame(&app, 2).1 > 0.98,
        "both stand"
    );
    assert!(on(&app), "the trailer is still on");
    assert_eq!(health(&app), before, "no damage");
}

/// A client that predicts rewinds and steps the same inputs again: from the
/// middle of the hold, and of the cooldown, the hold counts on from where it
/// was and the vehicle is righted on the same tick. (The physics of this
/// pickup does not rerun bit for bit after a rewind, rolled over or not.)
#[test]
fn a_rewind_into_the_hold_and_the_cooldown_rights_it_on_the_same_tick() {
    for (at, count) in [(150, 1), (850, 2)] {
        let mut host = SimHost::new("test.self_right", 1).expect("scenario");
        for _ in 0..at {
            let i = host.scripted_inputs();
            host.step(i);
        }
        let saved = host.save_rewind();
        let mut run = |rewound: bool| -> Vec<SelfRight> {
            if rewound {
                host.load_rewind(&saved);
            }
            (0..100)
                .map(|_| {
                    let i = host.scripted_inputs();
                    host.step(i);
                    host.app.world.resource::<Vehicles>().0[0].self_right
                })
                .collect()
        };
        let live = run(false);
        assert_eq!(live.last().map(|s| s.count), Some(count));
        assert_eq!(run(true), live, "from tick {at}");
    }
}

/// The button is a bit nobody used, in a field replays always had.
#[test]
fn the_button_shares_no_bit_with_another() {
    use fate_game::*;
    let others = [
        vehicle::BUTTON_HANDBRAKE,
        vehicle::BUTTON_SHIFT_UP,
        vehicle::BUTTON_SHIFT_DOWN,
        vehicle::BUTTON_LOW_RANGE,
        vehicle::BUTTON_MANUAL,
        scavenge::BUTTON_INTERACT,
        possess::BUTTON_POSSESS,
        possess::BUTTON_VERB_A,
        possess::BUTTON_VERB_B,
        crane::BUTTON_VERB_C,
        crane::BUTTON_VERB_D,
        weapons::BUTTON_FIRE,
        weapons::BUTTON_WEAPON_NEXT,
        ability_systems::BUTTON_PULSE,
        ability_systems::BUTTON_SURGE,
        ability_systems::BUTTON_SUPER,
    ];
    assert!(others.iter().all(|b| b & BUTTON_SELF_RIGHT == 0));
}

#[test]
fn the_scene_rights_it_twice() {
    let mut host = SimHost::new("test.self_right", 1).expect("scenario");
    for _ in 0..1140 {
        let i = host.scripted_inputs();
        host.step(i);
    }
    let e = &host.app.world.resource::<Vehicles>().0[0];
    assert_eq!(e.self_right.count, 2);
    assert_eq!(e.assembly.id, SELF_RIGHT_VEHICLE);
    // The second needs the whole cooldown and the whole hold.
    let r = SelfRightRules::builtin();
    assert_eq!(
        e.self_right.ready_tick,
        208 + 2 * r.cooldown_ticks() + r.hold_ticks()
    );
}

/// Mission 1 puts a rolled-over vehicle back at the checkpoint after 4 s.
/// A player who starts to hold in time gets up where they lie instead, on
/// the voxel ground.
#[test]
fn in_a_mission_the_hold_comes_before_the_respawn() {
    use fate_game::mission::MissionRun;
    let mut app = App::new();
    fate_game::scenarios::make("m1.first_host")
        .expect("registered")
        .build(&mut app, 1);
    // Skip the intro.
    step(&mut app, 60, 0);
    step(&mut app, 60, fate_game::scavenge::BUTTON_INTERACT);
    assert!(app.world.resource::<MissionRun>().cutscene.is_none());
    let at = frame(&app, 0).0 + Vec3::Y * 1.5;
    let over = Quat::from_xyzw(1.0, 0.0, 0.0, 0.0);
    lay(&mut app.world, 0, Isometry { pos: at, rot: over });
    // 3.5 s on the roof: half a second short of the respawn.
    step(&mut app, 210, 0);
    let lies = frame(&app, 0);
    assert!(lies.1 < 0.3, "{}", lies.1);
    step(&mut app, 121, BUTTON_SELF_RIGHT);
    step(&mut app, 60, 0);
    let (now, up, _) = frame(&app, 0);
    assert_eq!(count(&app), 1);
    assert_eq!(app.world.resource::<MissionRun>().respawns, 0);
    assert!(up > 0.9, "{up}");
    assert!((now - lies.0).with_y(0.0).length() < 2.0);
}
