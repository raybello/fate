//! FATE-134: each scenario frames itself (`Scenario::view`) instead of the
//! client keeping a per-scene table. This pins every registered scenario's
//! view to the table the client had before the move, so moving it changed
//! nothing.

use fate_core::Vec3;
use fate_game::scenarios::{self, OrbitView, SceneView};

/// The client's per-scene rules before FATE-134 (`demo.rs`), verbatim.
fn old_rules(id: &str) -> SceneView {
    let chase = id.starts_with("smoke.pickup")
        || id.starts_with("test.pickup")
        || id.starts_with("test.hollow")
        || id.starts_with("test.excavator")
        || id.starts_with("test.pipes")
        || id == "test.pumps"
        || id.starts_with("m2.")
        || id == "test.m2.autoplay"
        || id == "bench.hollow24"
        || id.starts_with("test.cargo")
        || id.starts_with("fleet.")
        || id == "test.dig.drive"
        || id == "test.scavenge"
        || id.starts_with("test.possess")
        || id.starts_with("m1.")
        || id == "test.m1.autoplay";
    let mut v = SceneView {
        chase,
        plain_ground: id.starts_with("m1.")
            || id == "test.m1.autoplay"
            || id.starts_with("test.excavator")
            || id.starts_with("test.pipes")
            || id == "test.pumps"
            || id.starts_with("m2.")
            || id == "test.m2.autoplay"
            // Since then (FATE-53 playtest QA, finding 11): the camp is
            // Mission 1's map, and the guide sends players to the dig.
            || id == "test.camp"
            || id == "test.dig.drive",
        ..SceneView::default()
    };
    if id == "test.props" {
        v.orbit = Some(OrbitView {
            target: Vec3::new(10.0, 0.0, 0.0),
            yaw: 0.5,
            pitch: 0.45,
            distance: 56.0,
        });
    } else if id == "test.garage.loaner" {
        v.orbit = Some(OrbitView {
            target: Vec3::new(0.0, 0.8, 0.0),
            yaw: 3.75,
            pitch: 0.22,
            distance: 11.0,
        });
    }
    let mut set = |d: f32, h: f32, s: Option<f32>| {
        v.chase_distance = Some(d);
        v.chase_height = Some(h);
        if s.is_some() {
            v.chase_side = s;
        }
    };
    if id == "test.dig.drive" {
        set(15.0, 9.0, None);
    }
    if id.starts_with("test.pickup.bumps") {
        set(3.0, 1.0, Some(7.0));
    }
    if id.starts_with("test.cargo") {
        set(4.5, 4.0, Some(3.5));
    }
    if let Some(name) = id.strip_prefix("fleet.") {
        let long = matches!(
            name,
            "city_bus" | "semi_tractor" | "box_truck" | "cab_truck"
        );
        let (d, h, s) = match name {
            "semi_trailer" => (22.0, 9.0, 10.0),
            _ if long => (12.5, 5.0, 6.5),
            _ => (7.0, 3.0, 4.0),
        };
        set(d, h, Some(s));
    }
    if id == "test.pickup.turn_circle" {
        set(-6.0, 4.0, Some(2.5));
    }
    v
}

#[test]
fn every_scenario_frames_itself_as_the_client_did() {
    let all = scenarios::registry();
    assert!(all.len() >= 60, "{}", all.len());
    // Scenarios added after FATE-134 set their own view; only those that
    // existed then are pinned to the old table.
    let newer = [
        "activity.",
        "bench.quarry.",
        "bench.brawl30",
        "test.brawl.",
        "test.quarry.",
        "test.abilities.",
        "bench.abilities",
        "server.",
        "test.caves",
        "test.tunnel.drive",
        "test.self_right",
        "test.world.",
        // FATE-128: the open world is a chase view on plain ground, like
        // the missions' maps.
        "world.sandbox",
        "test.roads.drive",
    ];
    for (id, _, make) in all {
        if newer.iter().any(|p| id.starts_with(p)) {
            continue;
        }
        assert_eq!(make().view(), old_rules(id), "{id}");
    }
}

#[test]
fn the_registry_is_sorted_and_its_ids_are_unique() {
    let ids: Vec<&str> = scenarios::registry().iter().map(|(id, _, _)| *id).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(ids, sorted);
}
