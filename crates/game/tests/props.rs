//! FATE-109 physics props (`test.props`): every prop settles; the bus
//! chassis rolls on its free wheels; a hard hit breaks a wreck chunk into
//! salvage, and every chunk can be scavenged.
//!
//! Release-only, like the fleet tests: `cargo test --release -p fate-game --test props`.

use fate_core::{App, CurrentInputs, Tick, Vec3};
use fate_game::physics::{Physics, SimBody};
use fate_game::props::PropChunk;
use fate_game::scavenge::{Pickup, PickupContents, SalvageNode};
use fate_game::scenarios::{PropsShow, Scenario};
use fate_game::vehicle::Vehicles;
use fate_meta::DebrisClass;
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
    let (gone, _) = hit_the_heaviest_wreck_chunk(&mut app, &mut s);
    let mut q = app.world.query::<&Pickup>();
    let pickups = q.iter(&app.world).count();
    eprintln!("wreck hit: chunk gone {gone}, {pickups} salvage pickups");
    assert!(gone, "the chunk survived");
    assert!(pickups > 0, "no salvage");
}

/// FATE-136 part 2: in store mode a broken chunk leaves one pickup, the
/// store's claim: the prop's placement, the chunk's piece and its catalog
/// object.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn in_store_mode_a_broken_chunk_is_a_debris_claim() {
    let (mut app, mut s) = settled();
    app.world
        .insert_resource(fate_game::garage::store::StoreMode(true));
    let (gone, chunk) = hit_the_heaviest_wreck_chunk(&mut app, &mut s);
    assert!(gone, "the chunk survived");
    let mut q = app.world.query::<&Pickup>();
    let got: Vec<_> = q
        .iter(&app.world)
        .map(|p| match &p.contents {
            PickupContents::Debris {
                placement,
                object,
                preview,
                ..
            } => (*placement, *object, preview.clone()),
            other => panic!("not a debris claim: {other:?}"),
        })
        .collect();
    // The hit breaks a neighbour too: one pickup for each chunk broken.
    let want = chunk.placed.piece(chunk.piece, DebrisClass::Prop);
    let (placement, object, preview) = got
        .iter()
        .find(|g| g.0 == want)
        .cloned()
        .expect("the chunk's pickup");
    assert_eq!(
        got.iter().filter(|g| g.0 == want).count(),
        1,
        "one pickup a chunk"
    );
    assert_eq!(placement.piece as usize, chunk.piece);
    assert_eq!(object, fate_meta::DebrisId::of(&chunk.object));
    assert_eq!(
        chunk.object,
        format!("prop.wreck_shell/chunk_{}", chunk.piece)
    );
    assert_eq!(preview, fate_game::debris::preview(object));
    assert!(!preview.is_empty());
}

/// Drives a 1.5 t block at 50 km/h into the heaviest wreck chunk: whether
/// the chunk is gone after 2 s, and the chunk.
fn hit_the_heaviest_wreck_chunk(app: &mut App, s: &mut PropsShow) -> (bool, PropChunk) {
    let (target, at, chunk) = {
        let mut q = app
            .world
            .query::<(bevy_ecs::entity::Entity, &PropChunk, &SimBody)>();
        let (e, c, b) = q
            .iter(&app.world)
            .filter(|(_, c, _)| c.prop == "prop.wreck_shell")
            .max_by(|a, b| a.1.mass.total_cmp(&b.1.mass))
            .expect("a wreck chunk");
        let pos = app.world.resource::<Physics>().world.body_state(b.0).pos;
        (e, pos, c.clone())
    };
    // 6 m out, aimed at it.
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
    step(app, s, 600, 120);
    (app.world.get_entity(target).is_err(), chunk)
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

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_pushed_chunk_is_scavenged_where_it_lies() {
    use fate_core::InputFrame;
    use fate_game::items::Inventory;
    use fate_game::scavenge::{self, BUTTON_INTERACT, Player};
    let (mut app, mut s) = settled();
    scavenge::install(&mut app, Inventory::default());
    // The lightest wreck chunk, pushed 12 m along +Z, clear of the others.
    let (chunk_e, chunk, start) = {
        let mut q = app
            .world
            .query::<(bevy_ecs::entity::Entity, &PropChunk, &SimBody)>();
        let (e, _, b) = q
            .iter(&app.world)
            .filter(|(_, c, _)| c.prop == "prop.wreck_shell")
            .min_by(|a, b| a.1.mass.total_cmp(&b.1.mass))
            .expect("a wreck chunk");
        let pos = app.world.resource::<Physics>().world.body_state(b.0).pos;
        (e, b.0, pos)
    };
    let target = start + Vec3::new(0.0, 0.0, 12.0);
    for t in 0..240u32 {
        let p = app.world.resource::<Physics>().world.body_state(chunk);
        let push = ((target - p.pos).z * 400.0 - p.lin_vel.z * 300.0).clamp(-3000.0, 3000.0);
        app.world.resource_mut::<Physics>().world.apply_force_at(
            chunk,
            Vec3::new(0.0, 0.0, push),
            p.pos,
        );
        step(&mut app, &mut s, 600 + t, 1);
    }
    let at = app.world.resource::<Physics>().world.body_state(chunk).pos;
    assert!(
        at.distance(start) > 9.0,
        "the chunk did not move far: {at:?}"
    );
    // The player beside where it lies now, far from where it started.
    let player = app
        .world
        .resource_mut::<Physics>()
        .world
        .add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: at + Vec3::new(0.0, 0.5, 1.5),
            ..Default::default()
        });
    app.world.insert_resource(Player { body: player });
    let hold = InputFrame {
        buttons: BUTTON_INTERACT,
        ..Default::default()
    };
    for _ in 0..240u32 {
        app.world.insert_resource(CurrentInputs(vec![hold]));
        app.step_ticks(1);
    }
    let used = app.world.get::<SalvageNode>(chunk_e).map_or(0, |n| n.used);
    let grams: u32 = app.world.resource::<Inventory>().materials.values().sum();
    eprintln!(
        "pushed chunk: moved {:.1} m, its node used {used} times, scavenged {grams} g",
        at.distance(start)
    );
    assert_eq!(used, 1, "the pushed chunk was not the one scavenged");
    assert!(grams > 0, "nothing scavenged where the chunk lies");
}
