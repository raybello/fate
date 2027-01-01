//! FATE-128: the open world's landmarks. Every open world has every kind,
//! each on dry, even ground off the roads, the route and the points of
//! interest, apart from each other, with all its parts placed; the layout is
//! a pure function of the seed, and mission worlds have none.

use fate_core::{Vec2, Vec3, WorldPos};
use fate_world::foliage::FoliageParams;
use fate_world::landmarks::LandmarkParams;
use fate_world::roadside::{RoadsideParams, build, layout};
use fate_world::worldgen::Generator;

fn abs(p: WorldPos) -> Vec3 {
    p.chunk.as_vec3() * fate_core::CHUNK_SIZE + p.local
}

#[test]
fn every_open_world_has_every_landmark_on_good_ground() {
    let lp = LandmarkParams::builtin();
    for seed in [26, 1, 2, 3, 7] {
        let g = Generator::open_world(seed);
        let net = g.roads().expect("roads");
        let band = net.params.width_m * 0.5 + net.params.shoulder_m;
        let l = layout(&g);
        let s = g.settlement();
        let settle = abs(s);
        let settle = Vec2::new(settle.x, settle.z);
        for (ki, k) in lp.kinds.iter().enumerate() {
            let n = l.landmarks.iter().filter(|s| s.kind == ki).count();
            assert_eq!(
                n, k.count as usize,
                "seed {seed}: {} of {} {}",
                n, k.count, k.id
            );
        }
        for (i, site) in l.landmarks.iter().enumerate() {
            let k = &lp.kinds[site.kind];
            let c = site.centre;
            let d = c.length();
            assert!(
                (lp.min_from_spawn_m..=lp.max_from_spawn_m).contains(&d),
                "seed {seed}: {} {d:.0} m from the town",
                k.id
            );
            assert!((c - settle).length() >= lp.min_from_settlement_m + k.radius_m);
            assert!(g.route_clearance(c) >= lp.route_gap_m + k.radius_m);
            for q in &net.pois {
                assert!((c - *q).length() >= lp.poi_gap_m + k.radius_m);
            }
            for p in [
                c,
                c + Vec2::X * k.radius_m * 0.9,
                c - Vec2::Y * k.radius_m * 0.9,
            ] {
                let h = net.nearest(p).map_or(f32::MAX, |h| h.dist);
                assert!(h > band + lp.road_gap_m, "seed {seed}: {} on a road", k.id);
            }
            if k.near_road_m > 0.0 {
                let d = net.nearest(c).map_or(f32::MAX, |h| h.dist);
                assert!(
                    d <= k.near_road_m,
                    "seed {seed}: {} {d:.0} m from a road",
                    k.id
                );
            }
            for other in &l.landmarks[i + 1..] {
                let ko = &lp.kinds[other.kind];
                assert!(
                    (c - other.centre).length() >= lp.min_gap_m + k.radius_m + ko.radius_m,
                    "seed {seed}: {} and {} too close",
                    k.id,
                    ko.id
                );
            }
        }
    }
}

#[test]
fn every_part_of_a_landmark_is_placed_where_its_frame_says() {
    let lp = LandmarkParams::builtin();
    let fp = FoliageParams::builtin();
    let g = Generator::open_world(26);
    let l = layout(&g);
    let props: Vec<(&str, Vec3, f32)> = l
        .cells
        .values()
        .flatten()
        .map(|f| {
            (
                fp.species[f.species as usize].id.as_str(),
                abs(f.pos),
                f.yaw,
            )
        })
        .collect();
    for site in &l.landmarks {
        let k = &lp.kinds[site.kind];
        for part in &k.parts {
            let at = site.to_world(&part.at);
            let yaw = site.yaw + part.yaw_deg.to_radians();
            let found = props.iter().any(|(id, p, y)| {
                *id == part.species
                    && (Vec2::new(p.x, p.z) - at).length() < 1e-3
                    && (y - yaw).abs() < 1e-4
            });
            assert!(found, "{}: no {} at {at:?}", k.id, part.species);
        }
        for sc in &k.scatter {
            let near = props
                .iter()
                .filter(|(id, p, _)| {
                    *id == sc.species
                        && (Vec2::new(p.x, p.z) - site.to_world(&sc.at)).length()
                            <= sc.radius_m + 1e-3
                })
                .count();
            assert!(
                near * 2 >= sc.count as usize,
                "{}: {near} {}",
                k.id,
                sc.species
            );
        }
    }
}

#[test]
fn landmarks_are_pure_and_only_in_open_worlds() {
    let g = Generator::open_world(3);
    let a = build(&g, RoadsideParams::builtin(), FoliageParams::builtin());
    let b = build(&g, RoadsideParams::builtin(), FoliageParams::builtin());
    assert_eq!(a.landmarks, b.landmarks);
    assert_eq!(a.cells, b.cells);
    assert!(!a.landmarks.is_empty());
    assert!(layout(&Generator::new(1)).landmarks.is_empty());
}
