//! Path queries on the navmesh (FATE-126).

use std::sync::Arc;

use fate_core::Vec3;
use fate_core::math::I64Vec3;
use fate_world::nav::{
    self, NavMesh, NavPoint, NavQuery, TileCoord, TileInput, raycast, straight_path,
};
use fate_world::source::TestTerrain;
use fate_world::voxel::quantise;

const REACH: Vec3 = Vec3::new(1.0, 3.0, 1.0);

fn tile(x: i64, z: i64, f: &impl Fn(Vec3) -> f32) -> Arc<nav::NavTile> {
    let c = nav::config();
    let i = TileInput::from_fn(TileCoord::new(x, z), -1..=0, c, |x, y, z| {
        quantise(f(Vec3::new(x as f32, y as f32, z as f32) * 0.5) / 0.5)
    });
    Arc::new(nav::build_tile(&i, c))
}

/// Tiles `-r..r` over `f`, a distance in metres.
fn mesh(r: i64, f: impl Fn(Vec3) -> f32) -> NavMesh {
    let mut m = NavMesh::new();
    for z in -r..r {
        for x in -r..r {
            m.insert(tile(x, z, &f));
        }
    }
    m
}

/// Flat ground at 1 m with a 3 m wall, 2 m thick, along x = 0 from z = −20
/// to 6.
fn walled(p: Vec3) -> f32 {
    let w = (p.x.abs() - 1.0)
        .max((p.z + 7.0).abs() - 13.0)
        .max(p.y - 4.0);
    (p.y - 1.0).min(w)
}

fn at(m: &NavMesh, x: f32, z: f32) -> NavPoint {
    m.nearest(Vec3::new(x, 1.0, z), REACH).expect("on the mesh")
}

/// The corners from `a` to `b` and the walked length.
fn route(m: &NavMesh, a: NavPoint, b: NavPoint) -> (bool, Vec<NavPoint>, f32) {
    let p = NavQuery::new().find_path(m, a, b, 2048).expect("fresh");
    let mut out = Vec::new();
    straight_path(m, a.pos, b.pos, &p.polys, 256, &mut out);
    let mut len = 0.0;
    let mut from = a;
    for c in &out {
        len += from.pos.distance(c.pos);
        from = *c;
    }
    (p.complete, out, len)
}

#[test]
fn open_ground_is_crossed_in_a_straight_line() {
    let m = mesh(3, |p| p.y - 1.0);
    let (a, b) = (at(&m, -40.0, -30.0), at(&m, 35.0, 41.0));
    let (done, corners, len) = route(&m, a, b);
    assert!(done);
    assert_eq!(corners.len(), 1, "{corners:?}");
    assert_eq!(corners[0], b);
    assert!((len - a.pos.distance(b.pos)).abs() < 1e-3);
}

#[test]
fn a_wall_is_rounded_at_its_end() {
    let m = mesh(2, walled);
    let (a, b) = (at(&m, -10.0, -4.0), at(&m, 10.0, -4.0));
    let (done, corners, len) = route(&m, a, b);
    assert!(done);
    // Only corners off the wall's end, then the goal.
    assert!((3..=5).contains(&corners.len()), "{corners:?}");
    let (_, bends) = corners.split_last().expect("some");
    assert!(bends.iter().all(|c| c.pos.z >= 6.0 && c.pos.x.abs() <= 2.0));
    // Longer than brushing the wall's corners, shorter than a square turn
    // 1 m clear of them.
    let around = |x: f32, z: f32| {
        let end = |x: f32| Vec3::new(x, 1.0, z);
        a.pos.distance(end(-x)) + 2.0 * x + b.pos.distance(end(x))
    };
    let (least, most) = (around(1.0, 6.0), around(2.0, 7.0));
    assert!(least < len && len < most, "{len} m, not in {least}..{most}");
    // Every leg is clear to walk.
    let mut from = a;
    for c in corners {
        // From just short of each corner, which touches the wall.
        let to = from.pos.lerp(c.pos, 0.99);
        assert!(raycast(&m, from, to).expect("fresh").t >= 1.0);
        from = c;
    }
}

#[test]
fn a_ray_stops_at_the_wall() {
    let m = mesh(2, walled);
    let a = at(&m, -10.0, -4.0);
    let hit = raycast(&m, a, Vec3::new(10.0, 1.0, -4.0)).expect("fresh");
    // The mesh ends 1 m from the wall face at x = −1.
    let x = -10.0 + hit.t * 20.0;
    assert!((x + 2.0).abs() < 0.3, "stopped at x = {x}");
    assert!(hit.normal.x < -0.99, "{:?}", hit.normal);
    let along = raycast(&m, a, Vec3::new(-10.0, 1.0, 20.0)).expect("fresh");
    assert_eq!((along.t, along.normal), (1.0, Vec3::ZERO));
}

#[test]
fn an_island_gives_a_path_to_the_nearest_shore() {
    // A 3 m deep moat around a 12 m square, too steep to cross.
    let m = mesh(2, |p| {
        let r = p.x.abs().max(p.z.abs());
        let moat = (r - 8.0).abs() - 2.0;
        (p.y - 1.0).max(-moat.max(-2.0 - p.y))
    });
    let (a, b) = (at(&m, -20.0, 0.0), at(&m, 0.0, 0.0));
    let (done, corners, _) = route(&m, a, b);
    assert!(!done);
    let end = corners.last().expect("a partial path").pos;
    assert!(end.x.abs().max(end.z.abs()) < 25.0);
    assert!(end.distance(b.pos) <= a.pos.distance(b.pos));
}

#[test]
fn nearest_picks_the_floor_stood_on() {
    let m = mesh(1, |p| (p.y - 1.0).min((p.y - 5.5).abs() - 0.5));
    let y = |y: f32| {
        m.nearest(Vec3::new(3.0, y, 3.0), Vec3::splat(4.0))
            .expect("on the mesh")
            .pos
            .y
    };
    assert_eq!((y(1.3), y(5.7)), (1.0, 6.0));
}

#[test]
fn replacing_a_tile_makes_its_references_stale() {
    let mut m = mesh(2, |p| p.y - 1.0);
    let (a, b) = (at(&m, 4.0, 4.0), at(&m, -20.0, 4.0));
    m.insert(tile(0, 0, &|p: Vec3| p.y - 1.0));
    assert!(!m.is_valid(a.poly) && m.is_valid(b.poly));
    assert!(NavQuery::new().find_path(&m, a, b, 64).is_none());
    // The new tile is linked in: paths cross it again.
    let (done, corners, _) = route(&m, at(&m, 20.0, 4.0), b);
    assert!(done && corners.len() == 1);
    m.remove(TileCoord::new(0, 0));
    let (done, corners, _) = route(&m, at(&m, 20.0, 4.0), b);
    assert!(done && corners.len() > 1, "around the hole: {corners:?}");
}

#[test]
fn hills_and_craters_give_clear_short_paths() {
    let t = TestTerrain::new(1);
    // A field of steep pits. Samples come a column at a time, so the last
    // column's heights are kept: the noise is most of a debug build's time.
    let column = std::cell::Cell::new((f32::NAN, f32::NAN, 0.0, 0.0));
    let m = mesh(4, |p| {
        let (cx, cz) = ((p.x / 16.0).round() * 16.0, (p.z / 16.0).round() * 16.0);
        let mut c = column.get();
        if (c.0, c.1) != (p.x, p.z) {
            c = (p.x, p.z, t.height(p.x, p.z), t.height(cx, cz));
            column.set(c);
        }
        let pit = p.distance(Vec3::new(cx, c.3 - 1.0, cz)) - 4.0;
        (p.y - c.2).max(-pit)
    });
    let ground = |x: f32, z: f32| m.nearest(Vec3::new(x, t.height(x, z), z), Vec3::splat(4.0));
    let mut n = 0;
    for k in 0..40 {
        let f = |a: i32, r: i32| ((k * a) % r) as f32 - r as f32 / 2.0;
        let (Some(a), Some(b)) = (
            ground(f(37, 113), f(53, 109)),
            ground(f(71, 107), f(29, 101)),
        ) else {
            continue;
        };
        let p = NavQuery::new().find_path(&m, a, b, 4096).expect("fresh");
        if !p.complete {
            continue;
        }
        n += 1;
        for w in p.polys.windows(2) {
            assert!(m.portal(w[0], w[1]).is_some(), "a gap in the corridor");
            assert!(m.portal(w[1], w[0]).is_some(), "a one-way link");
        }
        let (_, corners, len) = route(&m, a, b);
        assert_eq!(corners.last().map(|c| c.pos), Some(b.pos));
        let direct = a.pos.distance(b.pos);
        assert!(
            len >= direct * 0.99 && len < direct * 1.6 + 10.0,
            "{len} for {direct}"
        );
        // The string only turns at corners of the corridor's gates.
        for c in &corners[..corners.len() - 1] {
            assert!(
                p.polys.iter().any(|r| m
                    .corners(*r)
                    .any(|q| (q.x - c.pos.x).abs() + (q.z - c.pos.z).abs() < 0.51)),
                "{c:?}"
            );
        }
    }
    assert!(n > 25, "{n} complete paths");
}

#[test]
fn moving_the_origin_moves_every_answer() {
    let mut m = mesh(2, walled);
    let (a, b) = (at(&m, -10.0, -4.0), at(&m, 10.0, -4.0));
    let (_, before, _) = route(&m, a, b);
    m.set_origin(I64Vec3::new(1, 0, -1));
    let by = Vec3::new(-16.0, 0.0, 16.0);
    let shift = |p: NavPoint| NavPoint {
        pos: p.pos + by,
        ..p
    };
    let (_, after, _) = route(&m, shift(a), shift(b));
    assert_eq!(before.into_iter().map(shift).collect::<Vec<_>>(), after);
}
