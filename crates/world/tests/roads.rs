//! FATE-128: the open world's road network. Every road meets its grade and
//! width, the network joins every site it can, the road surface is asphalt
//! at the road's height, tunnels are air inside and paved on the floor, and
//! they stay drivable after a dig beside them.

use fate_core::{Vec2, Vec3, WorldPos};
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::Generator;
use fate_world::{ChunkSource, Edit, EditOp, Material, WorldData};

/// The sandbox seed and two others.
const SEEDS: [u64; 3] = [26, 1, 2];

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z))
}

#[test]
fn every_road_meets_its_grade_and_spacing() {
    for seed in SEEDS {
        let g = Generator::open_world(seed);
        let net = g.roads().expect("an open world has roads");
        let p = &net.params;
        assert!(!net.roads.is_empty(), "seed {seed}: no roads");
        for (i, r) in net.roads.iter().enumerate() {
            for w in r.points.windows(2) {
                let run = (w[1].pos - w[0].pos).length();
                assert!(run <= p.step_m + 1e-3, "seed {seed} road {i}: step {run}");
                // Over each pair's own straight distance.
                let grade = (w[1].h - w[0].h).abs() / run.max(1e-3);
                assert!(
                    grade <= p.max_grade + 1e-3,
                    "seed {seed} road {i}: grade {grade} at {:?}",
                    w[0].pos
                );
            }
            for (a, b) in r.tunnels() {
                let len = (b - a) as f32 * p.step_m;
                assert!(
                    len <= p.tunnel_max_m + p.step_m,
                    "seed {seed} road {i}: tunnel {len} m"
                );
            }
        }
    }
}

#[test]
fn the_network_joins_its_sites() {
    for seed in SEEDS {
        let g = Generator::open_world(seed);
        let net = g.roads().expect("roads");
        let n = net.pois.len();
        // The town and the settlement share the mission road.
        let mut joined = vec![false; n];
        joined[0] = true;
        joined[1] = true;
        loop {
            let mut grew = false;
            for r in &net.roads {
                if joined[r.from] != joined[r.to] {
                    joined[r.from] = true;
                    joined[r.to] = true;
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        let count = joined.iter().filter(|j| **j).count();
        assert!(
            count * 4 >= n * 3,
            "seed {seed}: {count} of {n} sites joined"
        );
    }
}

#[test]
fn the_road_is_asphalt_at_its_height() {
    for seed in SEEDS {
        let g = Generator::open_world(seed);
        let net = g.roads().expect("roads");
        let mut checked = 0;
        for r in &net.roads {
            for q in r.points.iter().step_by(5).filter(|q| !q.tunnel) {
                // Away from the town, where the town's own ground rules.
                if q.pos.length() < 300.0 {
                    continue;
                }
                let c = g.column(q.pos.x, q.pos.y);
                if c.surface == Material::Asphalt {
                    assert!(
                        (c.height - q.h).abs() < 0.3,
                        "seed {seed}: road at {} but ground at {} ({:?})",
                        q.h,
                        c.height,
                        q.pos
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 50, "seed {seed}: only {checked} asphalt samples");
    }
}

/// The first tunnel of the network for `seed`: its middle point, the road
/// direction there and the floor height.
fn tunnel_middle(g: &Generator) -> Option<(Vec2, Vec2, f32)> {
    let net = g.roads()?;
    net.roads.iter().find_map(|r| {
        let (a, b) = r.tunnels().into_iter().next()?;
        let m = (a + b) / 2;
        let q = r.points[m];
        let dir = (r.points[m + 1].pos - r.points[m - 1].pos).normalize();
        Some((q.pos, dir, q.h))
    })
}

fn world_around(g: &Generator, p: Vec2, floor: f32) -> WorldData {
    let mut w = WorldData::new(g.seed, Box::new(g.clone()));
    let c = at(p.x, floor, p.y).chunk;
    for dz in -2..=2 {
        for dy in -2..=2 {
            for dx in -2..=2 {
                w.load(fate_world::ChunkCoord::new(c.x + dx, c.y + dy, c.z + dz));
            }
        }
    }
    w
}

#[test]
fn tunnels_are_open_inside_and_paved() {
    // The sandbox seed has at least one tunnel.
    let g = Generator::open_world(26);
    let (p, _, floor) = tunnel_middle(&g).expect("the sandbox seed has a tunnel");
    // There is ground well above it.
    assert!(g.column(p.x, p.y).height > floor + 9.0);
    let w = world_around(&g, p, floor);
    for up in [0.5, 2.0, 4.0, 5.5] {
        let (d, _) = w.sample(at(p.x, floor + up, p.y));
        assert!(d > 0.0, "solid {up} m up in the tunnel: {d}");
    }
    let (d, m) = w.sample(at(p.x, floor - 0.2, p.y));
    assert!(d < 0.0, "no floor: {d}");
    assert_eq!(m, Material::Asphalt);
    // Above the arch, rock.
    let (d, _) = w.sample(at(p.x, floor + 9.0, p.y));
    assert!(d < 0.0, "no roof: {d}");
}

#[test]
fn a_dig_beside_a_tunnel_leaves_it_drivable() {
    let g = Generator::open_world(26);
    let (p, dir, floor) = tunnel_middle(&g).expect("a tunnel");
    let side = Vec2::new(-dir.y, dir.x);
    let mut w = world_around(&g, p, floor);
    // A 4 m crater dug into the wall from the side, and one in the roof.
    let wall = p + side * 7.0;
    w.apply(&Edit::sphere(
        at(wall.x, floor + 2.0, wall.y),
        4.0,
        EditOp::Remove,
        Material::Air,
    ));
    w.apply(&Edit::sphere(
        at(p.x, floor + 9.5, p.y),
        3.0,
        EditOp::Remove,
        Material::Air,
    ));
    // The floor is still there, and the way through is still open, across
    // the lane.
    for s in [-2.0, 0.0, 2.0] {
        let q = p + side * s;
        let (d, _) = w.sample(at(q.x, floor - 0.2, q.y));
        assert!(d < 0.0, "floor gone at {s} m: {d}");
        let (d, _) = w.sample(at(q.x, floor + 2.0, q.y));
        assert!(d > 0.0, "blocked at {s} m: {d}");
    }
}

#[test]
fn chunks_load_down_to_the_tunnel() {
    let g = Generator::open_world(26);
    let (p, _, floor) = tunnel_middle(&g).expect("a tunnel");
    let (x, z) = ((p.x / 16.0).floor() as i64, (p.y / 16.0).floor() as i64);
    let (lo, _) = g.surface_layers(x, z, 0);
    assert!(
        (lo as f32) * 16.0 <= floor - 1.0,
        "layers start at {} m",
        lo * 16
    );
}
