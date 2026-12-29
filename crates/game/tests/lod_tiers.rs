//! §20 LOD tiers in single player: a parked art pickup goes down the tiers
//! and back as the player drives away and returns, keeping its pose, its
//! velocities and its part health; tier 1 is the full simulation; the
//! hysteresis holds; a tier 2 chassis behaves; the player's host body is the
//! reference when it possesses a machine.
//!
//! Release-only but for the several-player case: `cargo test --release -p fate-game --test lod_tiers`.

use bevy_ecs::prelude::*;
use bevy_ecs::system::RunSystemOnce;
use fate_core::{App, Quat, Vec3};
use fate_game::lod;
use fate_game::physics::{self, BodyShapes, Physics, SimBody};
use fate_game::vehicle::{
    self, DriverInput, GroundSurfaces, PartHealth, VehicleController, Vehicles,
};
use fate_sim::vehicle::Surface;
use fate_sim::{
    BodyDesc, BodyKind, BodyState, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape,
    groups,
};

const PICKUP: &str = "vehicle.pickup_4x4_art";

/// A fixed asphalt box.
fn ground(app: &mut App, half: Vec3, pos: Vec3, rot: Quat) {
    let body = {
        let mut p = app.world.resource_mut::<Physics>();
        let g = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos,
            rot,
            ..Default::default()
        });
        let mut c = ColliderDesc::new(Shape::Cuboid(half));
        c.friction = 1.0;
        c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
        p.world.add_collider(g, &c);
        g
    };
    app.world
        .resource_mut::<GroundSurfaces>()
        .by_body
        .insert(body, Surface::Asphalt);
}

/// A flat 2.4 km square, the player's pickup at the origin and a parked one
/// at `parked`, with tiers on or off.
fn scene(tiers: bool, parked: Isometry) -> (App, Entity, Entity) {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    if tiers {
        lod::install(&mut app);
    }
    ground(
        &mut app,
        Vec3::new(1200.0, 0.5, 1200.0),
        Vec3::new(0.0, -0.5, 0.0),
        Quat::IDENTITY,
    );
    let lib = fate_game::content::library().expect("parts");
    let def = fate_game::content::vehicle(PICKUP).expect("pickup");
    let player = vehicle::spawn_vehicle(
        &mut app,
        &def,
        &lib,
        Isometry::from_pos(Vec3::new(20.0, 0.02, 0.0)),
    )
    .expect("assemble");
    app.world.entity_mut(player).insert(DriverInput(0));
    let other = vehicle::spawn_vehicle(&mut app, &def, &lib, parked).expect("assemble");
    (app, player, other)
}

fn index(app: &App, e: Entity) -> usize {
    app.world
        .resource::<Vehicles>()
        .0
        .iter()
        .position(|v| v.entity == e)
        .expect("vehicle")
}

fn tier(app: &App, e: Entity) -> u8 {
    app.world.resource::<Vehicles>().0[index(app, e)].lod_tier
}

fn frame(app: &App, e: Entity) -> BodyState {
    let root = app.world.resource::<Vehicles>().0[index(app, e)]
        .assembly
        .root;
    app.world.resource::<Physics>().world.body_state(root)
}

/// Moves every attached body of vehicle `e` so its frame is at `x` metres
/// along +X (on the ground), at rest.
fn move_to(app: &mut App, e: Entity, x: f32) {
    let i = index(app, e);
    let bodies: Vec<_> = {
        let a = &app.world.resource::<Vehicles>().0[i].assembly;
        a.parts
            .iter()
            .filter(|p| p.attached)
            .map(|p| p.body)
            .collect()
    };
    let root = app.world.resource::<Vehicles>().0[i].assembly.root;
    let mut p = app.world.resource_mut::<Physics>();
    let dx = x - p.world.body_state(root).pos.x;
    for b in bodies {
        let mut s = p.world.body_state(b);
        s.pos.x += dx;
        s.lin_vel = Vec3::ZERO;
        s.ang_vel = Vec3::ZERO;
        p.world.set_body_state(b, &s);
    }
}

fn joint_error(app: &App, e: Entity) -> f32 {
    let a = &app.world.resource::<Vehicles>().0[index(app, e)].assembly;
    a.joint_error(&app.world.resource::<Physics>().world)
}

/// Moves the player to `x`, switches tiers once and checks the parked
/// pickup's frame did not move or change speed in the switch.
fn switch_at(app: &mut App, player: Entity, parked: Entity, x: f32) -> (BodyState, BodyState) {
    move_to(app, player, x);
    let before = frame(app, parked);
    lod::decide_tiers(&mut app.world);
    let after = frame(app, parked);
    (before, after)
}

fn same(a: &BodyState, b: &BodyState, tol: f32) -> bool {
    a.pos.distance(b.pos) <= tol
        && 1.0 - a.rot.dot(b.rot).abs() <= tol
        && a.lin_vel.distance(b.lin_vel) <= tol
        && a.ang_vel.distance(b.ang_vel) <= tol
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn tier_1_is_the_full_simulation() {
    let at = Isometry::from_pos(Vec3::new(-30.0, 0.02, 10.0));
    let run = |tiers: bool| {
        let (mut app, _, _) = scene(tiers, at);
        let mut h = Vec::new();
        for t in 0..1200 {
            app.step_ticks(1);
            if t % 60 == 59 {
                h.push(physics::state_hash(&app));
            }
        }
        h
    };
    assert_eq!(run(false), run(true));
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn down_the_tiers_and_back_keeps_pose_velocity_and_health() {
    let (mut app, player, parked) = scene(true, Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)));
    app.step_ticks(180);
    assert_eq!(tier(&app, parked), 1);
    let i = index(&app, parked);
    // A damaged panel and a wheel off before it goes.
    let (panel, wheel) = {
        let v = &app.world.resource::<Vehicles>().0[i];
        let panel = v
            .assembly
            .parts
            .iter()
            .position(|p| p.kind == fate_sim::vehicle::PartKind::Panel)
            .expect("panel");
        (panel, v.assembly.wheels[3].part)
    };
    let panel_e = app.world.resource::<Vehicles>().0[i].parts[panel];
    {
        let mut h = app.world.get_mut::<PartHealth>(panel_e).expect("health");
        h.current = 0.4 * h.max;
    }
    app.world
        .run_system_once(
            move |mut commands: Commands,
                  mut p: ResMut<Physics>,
                  mut vs: ResMut<Vehicles>,
                  mut q: Query<(&mut SimBody, &mut BodyShapes)>| {
                let entry = &mut vs.0[i];
                if let Some(j) = entry.assembly.parts[wheel].joint
                    && p.world.joint_exists(j)
                {
                    p.world.remove_joint(j);
                }
                vehicle::detach_part(&mut commands, &mut p.world, entry, wheel, &mut q);
            },
        )
        .expect("detach");
    app.step_ticks(120);
    let health = |app: &App| -> Vec<(f32, f32)> {
        app.world.resource::<Vehicles>().0[i]
            .parts
            .iter()
            .map(|e| {
                app.world
                    .get::<PartHealth>(*e)
                    .map_or((0.0, 0.0), |h| (h.current, h.max))
            })
            .collect()
    };
    let attached = |app: &App| {
        app.world.resource::<Vehicles>().0[i]
            .assembly
            .parts
            .iter()
            .filter(|p| p.attached)
            .count()
    };
    let (h0, n0) = (health(&app), attached(&app));

    // 1 → 2: the frame does not move in the switch.
    let (b, a) = switch_at(&mut app, player, parked, 320.0);
    assert_eq!(tier(&app, parked), 2);
    assert!(same(&b, &a, 1e-6), "{b:?} -> {a:?}");
    app.step_ticks(120);
    // 2 → 3: frozen in place; its velocities are kept aside.
    let (frozen, a) = switch_at(&mut app, player, parked, 1000.0);
    assert_eq!(tier(&app, parked), 3);
    assert!(frozen.pos == a.pos && frozen.rot == a.rot);
    app.step_ticks(120);
    let f = frame(&app, parked);
    assert!(
        f.pos == frozen.pos && f.rot == frozen.rot,
        "a tier 3 frame moved"
    );
    // 3 → 2: the pose and the velocities it had.
    let (_, a) = switch_at(&mut app, player, parked, 320.0);
    assert_eq!(tier(&app, parked), 2);
    assert!(same(&a, &frozen, 1e-6), "{a:?} vs {frozen:?}");
    app.step_ticks(120);
    // 2 → 1: every part back on its joint.
    let (b, a) = switch_at(&mut app, player, parked, 20.0);
    assert_eq!(tier(&app, parked), 1);
    assert!(same(&b, &a, 1e-6));
    let err = joint_error(&app, parked);
    assert!(err < 1e-3, "joint error {err} m after coming back");
    let rest_y = frame(&app, parked).pos.y;
    app.step_ticks(300);
    let f = frame(&app, parked);
    eprintln!(
        "lod round trip: joint error at promotion {:.2} mm, then frame moved {:.3} m, speed {:.3} m/s",
        err * 1e3,
        (f.pos.y - rest_y).abs(),
        f.lin_vel.length()
    );
    assert!((f.pos.y - rest_y).abs() < 0.05 && f.lin_vel.length() < 0.1);
    // Health and the lost wheel survive.
    assert_eq!(health(&app), h0);
    assert_eq!(attached(&app), n0);
    assert!(!app.world.resource::<Vehicles>().0[i].assembly.parts[wheel].attached);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_vehicle_on_a_boundary_does_not_switch() {
    let (mut app, player, parked) = scene(true, Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)));
    app.step_ticks(60);
    let mut switches = 0;
    let mut last = tier(&app, parked);
    for k in 0..60 {
        move_to(&mut app, player, if k % 2 == 0 { 145.0 } else { 155.0 });
        app.step_ticks(10);
        let t = tier(&app, parked);
        if t != last {
            switches += 1;
            last = t;
        }
    }
    assert!(switches <= 1, "{switches} switches");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_tier_2_chassis_holds_on_its_handbrake_and_coasts_like_the_full_vehicle() {
    // Driven for 4 s at tier 1, then the throttle lifts: coasting 5 s at
    // the full simulation against tier 2 from that moment.
    let coast = |far: bool| {
        let (mut app, player, other) = scene(true, Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)));
        app.step_ticks(60);
        app.world.entity_mut(other).insert(VehicleController {
            throttle: 1.0,
            ..Default::default()
        });
        app.step_ticks(240);
        app.world
            .entity_mut(other)
            .insert(VehicleController::default());
        if far {
            move_to(&mut app, player, 400.0);
            lod::decide_tiers(&mut app.world);
            assert_eq!(tier(&app, other), 2);
        }
        let start = frame(&app, other);
        app.step_ticks(300);
        let end = frame(&app, other);
        eprintln!(
            "  coast from {:.1} m/s ({}): {:.2} m",
            start.lin_vel.length(),
            if far { "tier 2" } else { "full" },
            (end.pos - start.pos).length()
        );
        end.pos - start.pos
    };
    let (full, chassis) = (coast(false), coast(true));
    eprintln!("coast 5 s: full {full:?}, tier 2 {chassis:?}");
    assert!(full.distance(chassis) < 0.5, "{full:?} vs {chassis:?}");

    // Parked on its handbrake on a 15° slope: it moves no more at tier 2
    // than the full vehicle does.
    let slope = |far: bool| {
        let tilt = Quat::from_rotation_x(15f32.to_radians());
        // The slope's top passes 5 m above the flat ground under the
        // pickup, so it stands on the slope alone.
        let on = Vec3::new(0.0, 5.0, -100.0);
        let at = Isometry {
            pos: tilt * Vec3::new(0.0, 0.02, 0.0) + on,
            rot: tilt,
        };
        let (mut app, player, other) = scene(true, at);
        ground(
            &mut app,
            Vec3::new(20.0, 0.5, 40.0),
            tilt * Vec3::new(0.0, -0.5, 0.0) + on,
            tilt,
        );
        app.world.entity_mut(other).insert(VehicleController {
            handbrake: true,
            ..Default::default()
        });
        app.step_ticks(240);
        if far {
            move_to(&mut app, player, 400.0);
            lod::decide_tiers(&mut app.world);
            assert_eq!(tier(&app, other), 2);
        }
        let start = frame(&app, other).pos;
        app.step_ticks(600);
        frame(&app, other).pos.distance(start)
    };
    let (full, chassis) = (slope(false), slope(true));
    eprintln!("15° slope, handbrake, 10 s: full moved {full:.3} m, tier 2 {chassis:.3} m");
    assert!(
        chassis <= full + 0.01,
        "tier 2 slid {chassis} m, full {full} m"
    );
}

/// Runs in debug too, so every PR checks it: only 61 ticks.
#[test]
fn the_nearest_of_several_players_sets_the_tier() {
    let (mut app, first, parked) = scene(true, Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)));
    let lib = fate_game::content::library().expect("parts");
    let def = fate_game::content::vehicle(PICKUP).expect("pickup");
    let at = Isometry::from_pos(Vec3::new(40.0, 0.02, 0.0));
    let second = vehicle::spawn_vehicle(&mut app, &def, &lib, at).expect("assemble");
    app.world.entity_mut(second).insert(DriverInput(1));
    // Past the dwell, so a vehicle may move down at once.
    app.step_ticks(61);

    move_to(&mut app, first, 700.0);
    lod::decide_tiers(&mut app.world);
    assert_eq!(tier(&app, parked), 1, "the second player is 40 m away");
    assert_eq!((tier(&app, first), tier(&app, second)), (0, 0));

    move_to(&mut app, second, 720.0);
    lod::decide_tiers(&mut app.world);
    assert_eq!(tier(&app, parked), 3, "both players are 700 m away");
    assert_eq!((tier(&app, first), tier(&app, second)), (0, 0));

    move_to(&mut app, second, 300.0);
    lod::decide_tiers(&mut app.world);
    assert_eq!(tier(&app, parked), 2, "the second player is 300 m away");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_possessed_machine_is_the_reference_and_home_stays_near() {
    let (mut app, home, other) = scene(true, Isometry::from_pos(Vec3::new(300.0, 0.02, 0.0)));
    app.world.entity_mut(home).remove::<DriverInput>();
    // A machine the player possesses, first 380 m from the home pickup.
    let body = app
        .world
        .resource_mut::<Physics>()
        .world
        .add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: Vec3::new(400.0, 1.0, 0.0),
            ..Default::default()
        });
    let machine = app
        .world
        .spawn(fate_game::possess::Possessable {
            def: "test".into(),
            body,
            radius: 1.0,
        })
        .id();
    app.world.insert_resource(fate_game::possess::Possession {
        slot: 0,
        home,
        host: machine,
        target: None,
        hold_ticks: 0,
        machine_until: None,
        machine_ready_tick: 0,
        needs_release: false,
        transition: None,
    });
    // A vehicle settles for the dwell (1 s) before it may move down.
    app.step_ticks(1);
    assert_eq!(tier(&app, home), 1, "not before the dwell");
    app.step_ticks(60);
    assert_eq!(tier(&app, home), 2, "home 380 m from the player");
    assert_eq!(tier(&app, other), 1, "100 m from the machine");
    app.step_ticks(120);
    // The player comes back to 145 m of home: another vehicle there would
    // stay at tier 2 (up only inside 140 m); home, within 150 m, comes up.
    let home_at = frame(&app, home).pos;
    eprintln!("home rolled to {home_at:?} at tier 2");
    let mut s = app.world.resource::<Physics>().world.body_state(body);
    s.pos = home_at + Vec3::new(145.0, 0.0, 0.0);
    app.world
        .resource_mut::<Physics>()
        .world
        .set_body_state(body, &s);
    app.step_ticks(1);
    assert_eq!(tier(&app, home), 1, "home within 145 m of the player");
    assert_eq!(tier(&app, other), 1, "about 135 m from the machine");
    let err = joint_error(&app, home);
    assert!(err < 1e-3, "joint error {err}");
}

/// A settled pickup parked without its brakes on flat ground stays put at
/// tier 2 as it does at the full simulation.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_tier_2_chassis_parked_without_brakes_stays_put() {
    let drift = |far: bool| {
        let (mut app, player, other) = scene(true, Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)));
        app.step_ticks(300);
        if far {
            move_to(&mut app, player, 400.0);
            lod::decide_tiers(&mut app.world);
            assert_eq!(tier(&app, other), 2);
        }
        let start = frame(&app, other).pos;
        app.step_ticks(600);
        frame(&app, other).pos.distance(start)
    };
    let (full, chassis) = (drift(false), drift(true));
    eprintln!("parked, no brakes, 10 s: full moved {full:.4} m, tier 2 {chassis:.4} m");
    assert!(
        chassis <= full + 0.01,
        "tier 2 rolled {chassis} m, full {full} m"
    );
}
