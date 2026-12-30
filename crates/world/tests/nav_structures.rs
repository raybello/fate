//! Structures and their doors in the navmesh (FATE-126).

use fate_core::math::I64Vec3;
use fate_core::{Quat, Vec3, WorldPos};
use fate_world::nav::{
    self, AgentParams, Crowd, Goal, NavConfig, NavPoint, NavQuery, NavTiles, Obstacle, TileCoord,
    raycast, straight_path,
};
use fate_world::source::FlatSource;
use fate_world::{ChunkCoord, Material, WorldData};

const ME: Vec3 = Vec3::new(8.0, 1.0, 8.0);

fn at(p: Vec3) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, p)
}

fn cfg() -> NavConfig {
    let mut c = *nav::config();
    c.stream.radius_m = 40.0;
    c
}

/// Flat ground at 1 m, and its navmesh within 40 m of [`ME`].
fn scene() -> (WorldData, NavTiles) {
    let mut w = WorldData::new(
        1,
        Box::new(FlatSource {
            height: 1.0,
            material: Material::Dirt,
        }),
    );
    for z in -4..=4 {
        for x in -4..=4 {
            for y in -1..=0 {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
    w.drain_events();
    let mut n = NavTiles::new(cfg());
    n.prime(&w, &[at(ME)]);
    (w, n)
}

/// A box's corners.
fn cuboid(centre: Vec3, half: Vec3, yaw: f32) -> Vec<Vec3> {
    let q = Quat::from_rotation_y(yaw);
    (0..8)
        .map(|k| {
            let s = |b: i32| if k & b == 0 { -1.0 } else { 1.0 };
            centre + q * (half * Vec3::new(s(1), s(2), s(4)))
        })
        .collect()
}

/// Structure of `solids`, standing at `p`.
fn built(p: Vec3, solids: Vec<Vec<Vec3>>) -> Obstacle {
    Obstacle {
        at: at(p),
        solids,
        doors: Vec::new(),
    }
}

/// Runs until nothing is pending: which tile changed on which tick.
fn settle(n: &mut NavTiles, w: &WorldData) -> Vec<(u32, TileCoord)> {
    let mut out = Vec::new();
    for t in 0..60 {
        out.extend(n.tick(w, &[at(ME)]).into_iter().map(|c| (t, c)));
    }
    assert_eq!(n.pending(), 0);
    out
}

fn tiles(changed: &[(u32, TileCoord)]) -> Vec<(i64, i64)> {
    let mut t: Vec<_> = changed.iter().map(|(_, c)| (c.x, c.z)).collect();
    t.sort();
    t
}

fn hashes(n: &NavTiles) -> Vec<u64> {
    n.mesh.tiles().map(|t| t.hash()).collect()
}

fn stand(n: &NavTiles, p: Vec3) -> Option<NavPoint> {
    n.mesh.nearest(p, Vec3::new(0.3, 0.4, 0.3))
}

/// The length of the way from `a` to `b`, if there is one.
fn route(n: &NavTiles, a: Vec3, b: Vec3) -> Option<f32> {
    let (a, b) = (stand(n, a)?, stand(n, b)?);
    let p = NavQuery::new().find_path(&n.mesh, a, b, 2048)?;
    let mut out = Vec::new();
    straight_path(&n.mesh, a.pos, b.pos, &p.polys, 64, &mut out);
    let mut all = vec![a.pos];
    all.extend(out.iter().map(|c| c.pos));
    p.complete
        .then(|| all.windows(2).map(|w| w[0].distance(w[1])).sum())
}

const WEST: Vec3 = Vec3::new(2.0, 1.0, 8.0);
const EAST: Vec3 = Vec3::new(14.0, 1.0, 8.0);

#[test]
fn a_wall_across_a_path_turns_it_and_taking_it_away_restores_the_mesh() {
    let (w, mut n) = scene();
    let before = hashes(&n);
    assert!((route(&n, WEST, EAST).expect("open ground") - 12.0).abs() < 0.1);
    // 0.2 m thick and 8 m long: thinner than a voxel, inside tile (0, 0).
    let wall = cuboid(Vec3::Y * 1.5, Vec3::new(0.1, 1.5, 4.0), 0.0);
    n.place(7, built(Vec3::new(8.1, 1.0, 8.0), vec![wall]));
    // Only that tile, and on the same fixed tick as after a dig.
    let latency = cfg().stream.latency_ticks;
    assert_eq!(settle(&mut n, &w), [(latency, TileCoord::new(0, 0))]);
    // The mesh starts 1 m from the cells the wall is in, as from terrain.
    for (x, z, ground) in [
        (8.0, 2.8, true),
        (8.0, 3.6, false),
        (8.0, 13.2, true),
        (6.8, 8.0, true),
        (7.4, 8.0, false),
        (9.7, 8.0, true),
    ] {
        let on = stand(&n, Vec3::new(x, 1.0, z)).is_some_and(|p| {
            let d = p.pos - Vec3::new(x, 1.0, z);
            d.x.abs() + d.z.abs() < 0.01
        });
        assert_eq!(on, ground, "at {x}, {z}");
    }
    // At best 2 √(6² + 5²) = 15.6 m; A* enters polygons at the middle of
    // their sides, and these are large.
    let around = route(&n, WEST, EAST).expect("around it");
    assert!((15.6..23.0).contains(&around), "{around}");
    let ray = raycast(&n.mesh, stand(&n, WEST).expect("ground"), EAST).expect("fresh");
    assert!(ray.t < 0.5, "the wall is in the way: {ray:?}");
    assert!(n.lift(7));
    assert_eq!(settle(&mut n, &w), [(latency, TileCoord::new(0, 0))]);
    assert_eq!(hashes(&n), before, "as if it had never been there");
    assert!(!n.lift(7));
    assert_eq!(settle(&mut n, &w), []);
}

#[test]
fn a_structure_rebuilds_every_tile_it_reaches_into_and_no_other() {
    let (w, mut n) = scene();
    // Across the side between tiles (0, 0) and (1, 0).
    let wall = cuboid(Vec3::Y * 1.5, Vec3::new(3.0, 1.5, 0.1), 0.0);
    n.place(1, built(Vec3::new(16.0, 1.0, 8.0), vec![wall]));
    assert_eq!(tiles(&settle(&mut n, &w)), [(0, 0), (1, 0)]);
    // The same wall given from another chunk is the same wall.
    let one = hashes(&n);
    let wall = cuboid(Vec3::Y * 1.5, Vec3::new(3.0, 1.5, 0.1), 0.0);
    let mut o = built(Vec3::new(0.0, 1.0, 8.0), vec![wall]);
    o.at.chunk.x = 1;
    n.place(1, o);
    assert_eq!(settle(&mut n, &w), []);
    assert_eq!(hashes(&n), one);
    // Placed out of range: nothing to build, until the player gets there.
    let far = cuboid(Vec3::Y, Vec3::ONE, 0.0);
    n.place(2, built(Vec3::new(500.0, 1.0, 8.0), vec![far]));
    assert_eq!(n.pending(), 0);
    // A player arriving later finds it built in.
    let mut late = NavTiles::new(cfg());
    let wall = cuboid(Vec3::Y * 1.5, Vec3::new(3.0, 1.5, 0.1), 0.0);
    late.place(1, built(Vec3::new(16.0, 1.0, 8.0), vec![wall]));
    late.prime(&w, &[at(ME)]);
    assert_eq!(hashes(&late), one);
}

#[test]
fn a_fence_at_an_angle_has_no_holes() {
    for k in 0..8 {
        let (w, mut n) = scene();
        // 40 m long and 5 cm thick through the middle, ground on both sides
        // of its ends out of the mesh's reach or not: rays must not cross.
        let yaw = k as f32 * 0.37;
        let fence = cuboid(Vec3::Y * 0.6, Vec3::new(20.0, 0.6, 0.025), yaw);
        n.place(1, built(ME, vec![fence]));
        settle(&mut n, &w);
        let q = Quat::from_rotation_y(yaw);
        for s in -8..=8 {
            let along = q * Vec3::X * (s as f32 * 2.0);
            let off = q * Vec3::Z * 3.0;
            let from = stand(&n, ME + along + off).expect("ground beside it");
            let hit = raycast(&n.mesh, from, ME + along - off).expect("fresh");
            assert!(hit.t < 0.5, "yaw {yaw}: through the fence at {s}");
        }
    }
}

/// A 6 m wide ramp rising `rise` over 6 m to a platform, both along +x.
fn ramp(rise: f32) -> Vec<Vec<Vec3>> {
    let mut wedge = Vec::new();
    for z in [-3.0, 3.0] {
        wedge.extend([
            Vec3::new(0.0, 0.0, z),
            Vec3::new(6.0, 0.0, z),
            Vec3::new(6.0, rise, z),
        ]);
    }
    let top = cuboid(
        Vec3::new(9.0, rise * 0.5, 0.0),
        Vec3::new(3.0, rise * 0.5, 3.0),
        0.0,
    );
    vec![wedge, top]
}

#[test]
fn a_ramp_is_walked_up_unless_it_is_too_steep() {
    let foot = Vec3::new(4.0, 1.0, 8.0);
    // 27° and 45°, against the 40° limit.
    for (rise, climbs) in [(3.0, true), (6.0, false)] {
        for yaw in [0.0, 0.6] {
            let (w, mut n) = scene();
            let q = Quat::from_rotation_y(yaw);
            let solids = ramp(rise)
                .into_iter()
                .map(|h| h.into_iter().map(|p| q * p).collect())
                .collect();
            n.place(1, built(foot, solids));
            settle(&mut n, &w);
            let start = foot + q * Vec3::new(-3.0, 0.0, 0.0);
            let top = foot + q * Vec3::new(9.0, rise, 0.0);
            assert!(stand(&n, top).is_some(), "the platform is a floor");
            assert_eq!(route(&n, start, top).is_some(), climbs, "{rise} at {yaw}");
            if climbs {
                let half = stand(&n, foot + q * Vec3::new(3.0, rise * 0.5, 0.0));
                let y = half.expect("on the ramp").pos.y;
                assert!((y - 1.0 - rise * 0.5).abs() < 0.2, "{y}");
            }
        }
    }
}

#[test]
fn a_roof_leaves_the_floor_under_it_and_headroom_counts() {
    for (clear, walks) in [(2.5, true), (1.0, false)] {
        let (w, mut n) = scene();
        let roof = cuboid(Vec3::Y * (clear + 0.1), Vec3::new(4.0, 0.1, 4.0), 0.0);
        n.place(1, built(ME, vec![roof]));
        settle(&mut n, &w);
        assert_eq!(stand(&n, ME).is_some(), walks, "{clear} m of headroom");
        assert!(stand(&n, ME + Vec3::Y * (clear + 0.2)).is_some());
    }
}

/// A wall right across the mesh along z with a 4 m doorway at z = 8, and its
/// door, id 99.
fn gate() -> Obstacle {
    let half = Vec3::new(0.15, 1.5, 30.0);
    let side = |s: f32| cuboid(Vec3::new(0.0, 1.5, s * 32.0), half, 0.0);
    let door = cuboid(Vec3::Y * 1.2, Vec3::new(0.05, 1.2, 2.0), 0.0);
    Obstacle {
        at: at(ME),
        solids: vec![side(-1.0), side(1.0)],
        doors: vec![(99, door)],
    }
}

#[test]
fn a_door_opens_and_shuts_without_a_rebuild() {
    let (w, mut n) = scene();
    n.place(1, gate());
    settle(&mut n, &w);
    let built = hashes(&n);
    for _ in 0..2 {
        let through = route(&n, WEST, EAST).expect("the door is open");
        assert!((through - 12.0).abs() < 0.2, "{through}");
        n.set_door(99, false);
        assert_eq!(route(&n, WEST, EAST), None, "shut");
        let ray = raycast(&n.mesh, stand(&n, WEST).expect("ground"), EAST).expect("fresh");
        assert!(ray.t < 0.5, "{ray:?}");
        assert_eq!(n.pending(), 0);
        n.set_door(99, true);
    }
    assert_eq!(settle(&mut n, &w), []);
    assert_eq!(hashes(&n), built);
    // Standing in it as it shuts, one can still walk out.
    n.set_door(99, false);
    assert!(route(&n, ME, EAST).is_some());
    // A dig next to it rebuilds the tile, and the door stays shut.
    let again = n.mesh.tile(TileCoord::new(0, 0)).expect("built").clone();
    n.mesh.insert(again);
    assert_eq!(route(&n, WEST, EAST), None);
    // Gone with its structure.
    n.lift(1);
    settle(&mut n, &w);
    assert!(route(&n, WEST, EAST).is_some());
}

#[test]
fn a_crowd_waits_at_a_shut_door_and_comes_through_when_it_opens() {
    let (w, mut n) = scene();
    n.place(1, gate());
    settle(&mut n, &w);
    let mut c = Crowd::new(cfg().crowd);
    let skitter = AgentParams {
        radius_m: 0.6,
        speed_mps: 14.0,
        accel_mps2: 20.0,
    };
    for k in 0..12 {
        let p = Vec3::new(-6.0 + (k % 4) as f32 * 1.6, 1.0, 6.0 + (k / 4) as f32 * 1.6);
        assert!(c.add(&n.mesh, k, p, skitter));
        c.get_mut(k).expect("added").goal = Goal::Go(Vec3::new(24.0, 1.0, 8.0));
    }
    let past = |c: &Crowd| c.agents().filter(|(_, a)| a.at.pos.x > 9.0).count();
    let mut run = |n: &NavTiles, ticks: u32| {
        for _ in 0..ticks {
            c.update(&n.mesh, 1.0 / 60.0);
            for (id, a) in c.agents() {
                let d = a.at.pos - ME;
                assert!(
                    d.x.abs() > 0.5 || d.z.abs() < 2.0,
                    "{id} is in the wall at {d}"
                );
            }
        }
        past(&c)
    };
    // On their way when it shuts in front of them.
    assert_eq!(run(&n, 20), 0);
    n.set_door(99, false);
    assert_eq!(run(&n, 300), 0, "nobody passes a shut door");
    n.set_door(99, true);
    assert_eq!(run(&n, 300), 12, "everyone came through");
}
