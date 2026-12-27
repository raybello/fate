//! FATE-109 physics props (`test.props`): every prop settles; the bus
//! chassis rolls on its free wheels; a hard hit breaks a wreck chunk into
//! salvage, and every chunk can be scavenged.
//!
//! Release-only, like the fleet tests: `cargo test --release -p fate-game --test props`.

use fate_core::{App, CurrentInputs, Tick, Vec3};
use fate_game::physics::{Physics, SimBody};
use fate_game::props::PropChunk;
use fate_game::scavenge::{Pickup, SalvageNode};
use fate_game::scenarios::{PropsShow, Scenario};
use fate_game::vehicle::Vehicles;
use fate_sim::{BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, Shape};

fn settled() -> (App, PropsShow) {
    let mut s = PropsShow;
    let mut app = App::new();
    s.build(&mut app, 1);
    let n = s.default_ticks();
    step(&mut app, &mut s, 0, n);
    (app, s)
}

fn step(app: &mut App, s: &mut PropsShow, from: u32, n: u32) {
    for t in from..from + n {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn every_prop_settles() {
    let (mut app, _) = settled();
    {
        let p = app.world.resource::<Physics>();
        let v = app.world.resource::<Vehicles>();
        for e in &v.0 {
            let b = p.world.body_state(e.assembly.root);
            let err = e.assembly.joint_error(&p.world);
            eprintln!(
                "{}: y {:.2}, speed {:.3}, joint error {:.2} mm",
                e.assembly.parts[0].part_id,
                b.pos.y,
                b.lin_vel.length(),
                err * 1e3
            );
            assert!(b.pos.y > 0.2, "{} sank", e.assembly.parts[0].part_id);
            assert!(
                b.lin_vel.length() < 0.05,
                "{} still moving",
                e.assembly.parts[0].part_id
            );
            assert!(
                err <= 0.02,
                "{} joint error {err}",
                e.assembly.parts[0].part_id
            );
        }
    }
    let mut q = app.world.query::<(&PropChunk, &SimBody)>();
    let chunks: Vec<_> = q
        .iter(&app.world)
        .map(|(c, b)| (c.prop.clone(), b.0))
        .collect();
    assert_eq!(chunks.len(), 8, "four wreck and four bogie chunks");
    let p = app.world.resource::<Physics>();
    for (prop, b) in chunks {
        let st = p.world.body_state(b);
        assert!(
            st.pos.y > 0.0 && st.lin_vel.length() < 0.2,
            "{prop} chunk: {st:?}"
        );
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_bus_chassis_rolls_on_its_free_wheels() {
    let (mut app, mut s) = settled();
    let (root, wheel, start) = {
        let v = app.world.resource::<Vehicles>();
        let e =
            v.0.iter()
                .find(|e| e.assembly.parts[0].part_id == "frame.bus_chassis")
                .expect("bus chassis");
        let p = app.world.resource::<Physics>();
        (
            e.assembly.root,
            e.assembly.parts[e.assembly.wheels[0].part].body,
            p.world.body_state(e.assembly.root).pos,
        )
    };
    // Pushed forward at about 0.15 g for 2 s, then let go.
    for t in 0..120u32 {
        app.world.resource_mut::<Physics>().world.apply_force_at(
            root,
            Vec3::new(0.0, 0.0, -9000.0),
            start + Vec3::Y,
        );
        step(&mut app, &mut s, 600 + t, 1);
    }
    let (spin, v_push) = {
        let p = app.world.resource::<Physics>();
        let w = p.world.body_state(wheel).ang_vel - p.world.body_state(root).ang_vel;
        (w.length(), p.world.body_state(root).lin_vel.length())
    };
    step(&mut app, &mut s, 720, 120);
    let (dist, v_coast) = {
        let p = app.world.resource::<Physics>();
        let b = p.world.body_state(root);
        (b.pos.distance(start), b.lin_vel.length())
    };
    eprintln!(
        "bus chassis: {v_push:.2} m/s after the push, wheel spin {spin:.1} rad/s, {v_coast:.2} m/s after 2 s coasting, {dist:.1} m"
    );
    assert!(spin > 1.0, "the wheels did not turn: {spin} rad/s");
    assert!(v_push > 1.5, "it barely moved: {v_push} m/s");
    assert!(v_coast > 0.6 * v_push, "it stopped too fast: {v_coast} m/s");
    assert!(dist > 4.0, "it moved {dist} m");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_hard_hit_breaks_a_wreck_chunk_into_salvage() {
    let (mut app, mut s) = settled();
    // The heaviest wreck chunk.
    let (target, at) = {
        let mut q = app
            .world
            .query::<(bevy_ecs::entity::Entity, &PropChunk, &SimBody)>();
        let (e, _, b) = q
            .iter(&app.world)
            .filter(|(_, c, _)| c.prop == "prop.wreck_shell")
            .max_by(|a, b| a.1.mass.total_cmp(&b.1.mass))
            .expect("a wreck chunk");
        let pos = app.world.resource::<Physics>().world.body_state(b.0).pos;
        (e, pos)
    };
    // A 1.5 t block at 50 km/h, 6 m out, aimed at it.
    {
        let mut p = app.world.resource_mut::<Physics>();
        let b = p.world.add_body(&BodyDesc {
            kind: BodyKind::Dynamic,
            pos: at + Vec3::new(0.0, 0.5, 6.0),
            lin_vel: Vec3::new(0.0, 0.0, -50.0 / 3.6),
            mass: Some(1500.0),
            ..Default::default()
        });
        p.world.add_collider(
            b,
            &ColliderDesc::new(Shape::Cuboid(Vec3::new(0.9, 0.5, 2.0))),
        );
    }
    step(&mut app, &mut s, 600, 120);
    let gone = app.world.get_entity(target).is_err();
    let mut q = app.world.query::<&Pickup>();
    let pickups = q.iter(&app.world).count();
    eprintln!("wreck hit: chunk gone {gone}, {pickups} salvage pickups");
    assert!(gone, "the chunk survived");
    assert!(pickups > 0, "no salvage");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn every_chunk_can_be_scavenged() {
    let (mut app, _) = settled();
    let mut q = app.world.query::<(&PropChunk, &SalvageNode)>();
    let nodes: Vec<_> = q
        .iter(&app.world)
        .map(|(c, n)| (c.prop.clone(), n.left()))
        .collect();
    assert_eq!(nodes.len(), 8);
    for (prop, left) in nodes {
        assert!(left >= 1, "{prop}: no charges");
    }
}
