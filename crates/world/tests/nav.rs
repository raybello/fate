//! The navmesh build (FATE-126) on synthetic ground and on the generated
//! world's caves.

use fate_core::math::I64Vec3;
use fate_core::{Vec3, WorldPos};
use fate_world::nav::{self, NO_LINK, NavTile, PORTAL, TileCoord, TileInput};
use fate_world::source::{FlatSource, TestTerrain};
use fate_world::voxel::quantise;
use fate_world::worldgen::Generator;
use fate_world::{ChunkCoord, ChunkSource, Edit, EditOp, Material, WorldData};

/// A tile over `f(x, y, z)`, a distance in metres.
fn synthetic(f: impl Fn(f32, f32, f32) -> f32) -> NavTile {
    let c = nav::config();
    let i = TileInput::from_fn(TileCoord::new(0, 0), -1..=0, c, |x, y, z| {
        quantise(f(x as f32 * 0.5, y as f32 * 0.5, z as f32 * 0.5) / 0.5)
    });
    check(nav::build_tile(&i, c))
}

/// What every tile must satisfy.
fn check(t: NavTile) -> NavTile {
    for (i, p) in t.polys.iter().enumerate() {
        let v = p.verts();
        let n = v.len();
        assert!((3..=nav::MAX_VERTS).contains(&n));
        for k in 0..n {
            let [a, b, c] = [v[k], v[(k + 1) % n], v[(k + 2) % n]].map(|i| t.vert(i));
            let turn = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
            assert!(turn <= 0.0, "polygon {i} is not convex");
            let l = p.links()[k];
            if l != NO_LINK && l & PORTAL == 0 {
                let back = &t.polys[l as usize];
                assert!(back.links().contains(&(i as u16)), "one-way link");
            }
        }
        // The detail mesh covers exactly the polygon.
        let d = t.detail[i];
        let area = |a: Vec3, b: Vec3, c: Vec3| {
            -((b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z)) * 0.5
        };
        let whole: f32 = (1..n - 1)
            .map(|k| area(t.vert(v[0]), t.vert(v[k]), t.vert(v[k + 1])))
            .sum();
        let parts: f32 = t.detail_tris[d.tri as usize..(d.tri + d.tris) as usize]
            .iter()
            .map(|q| {
                let [a, b, c] = q.map(|i| Vec3::from(t.detail_verts[d.vert as usize + i as usize]));
                area(a, b, c)
            })
            .inspect(|a| assert!(*a > -1e-3, "a flipped detail triangle"))
            .sum();
        assert!((whole - parts).abs() < 0.01, "{whole} != {parts}");
    }
    t
}

fn loaded(source: Box<dyn ChunkSource>, r: i64) -> WorldData {
    let mut w = WorldData::new(1, source);
    for z in -r..=r {
        for x in -r..=r {
            let (lo, hi) = w.source().deep_layers(x, z, 0);
            for y in lo..=hi {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
    w
}

fn tile(w: &WorldData, x: i64, z: i64) -> NavTile {
    let c = nav::config();
    check(nav::build_tile(
        &TileInput::gather(w, TileCoord::new(x, z), c).expect("loaded"),
        c,
    ))
}

#[test]
fn flat_ground_is_one_polygon() {
    let t = synthetic(|_, y, _| y - 1.0);
    assert_eq!(t.polys.len(), 1);
    assert_eq!(t.area_m2(), 256.0);
    assert!(t.polys[0].links().iter().all(|l| l & PORTAL != 0));
    assert_eq!(t.vert(0).y, 17.0, "1 m above layer -1's floor at -16 m");
}

#[test]
fn slopes_over_40_degrees_are_walls() {
    let ramp = |slope: f32| synthetic(move |x, y, _| y - x * slope);
    assert_eq!(ramp(0.8).area_m2(), 256.0, "38.7 degrees");
    assert!(ramp(0.9).polys.is_empty(), "42 degrees");
}

#[test]
fn blocks_are_walked_around_with_room_for_the_agent() {
    let r = nav::config().agent_radius_m;
    // 3 m high blocks of several sizes, inside the tile and on its sides.
    for half in [0.5, 1.0, 1.4, 2.0, 3.1] {
        for (cx, cz) in [(8.0, 8.0), (7.8, 8.3), (0.0, 8.0), (16.0, 5.2), (6.0, 0.0)] {
            let t = synthetic(|x, y, z| {
                let b = (x - cx).abs().max((z - cz).abs()) - half;
                y.min(b.max(y - 3.0))
            });
            assert!(t.area_m2() > 150.0, "{}", t.area_m2());
            for p in &t.polys {
                let v = p.verts();
                for k in 0..v.len() {
                    let (a, b) = (t.vert(v[k]), t.vert(v[(k + 1) % v.len()]));
                    // All along the edge: simplifying must not cut corners.
                    for s in 0..=16 {
                        let q = a.lerp(b, s as f32 / 16.0);
                        let (x, z) = ((q.x - cx).abs() - half, (q.z - cz).abs() - half);
                        let d = Vec3::new(x.max(0.0), 0.0, z.max(0.0)).length();
                        assert!(
                            q.y > 17.0 || d >= r - 0.01,
                            "half {half} at ({cx}, {cz}): {q:?} is {d} m away"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_bridge_has_floors_above_and_below() {
    // A 1 m deck 4 m up, over the whole tile.
    let t = synthetic(|_, y, _| y.min((y - 4.5).abs() - 0.5));
    assert_eq!(t.polys.len(), 2);
    assert_eq!(t.area_m2(), 512.0);
    // Too low to stand under.
    let t = synthetic(|_, y, _| y.min((y - 1.5).abs() - 0.5));
    assert_eq!(t.polys.len(), 1);
}

#[test]
fn detail_follows_the_ground() {
    let src = TestTerrain::new(3);
    let w = loaded(Box::new(src), 2);
    let mut n = 0;
    for z in -1..=1 {
        for x in -1..=1 {
            let t = tile(&w, x, z);
            for v in &t.detail_verts {
                let p = t.origin();
                let (gx, gz) = (
                    p.chunk.x as f32 * 16.0 + v[0],
                    p.chunk.z as f32 * 16.0 + v[2],
                );
                let y = p.chunk.y as f32 * 16.0 + v[1];
                let off = (y - src.height(gx, gz)).abs();
                assert!(off < 0.3, "{off} m off at ({gx}, {gz})");
                n += 1;
            }
        }
    }
    assert!(n > 100);
}

/// The parts of a tile side that polygons open onto: (from, to) in cells.
fn openings(t: &NavTile, side: u16, along: usize) -> i32 {
    t.polys
        .iter()
        .flat_map(|p| {
            let v = p.verts();
            (0..v.len())
                .filter(|&k| p.links()[k] == PORTAL | side)
                .map(|k| {
                    let (a, b) = (v[k], v[(k + 1) % v.len()]);
                    (t.verts[a as usize][along] as i32 - t.verts[b as usize][along] as i32).abs()
                })
                .collect::<Vec<_>>()
        })
        .sum()
}

#[test]
fn neighbouring_tiles_open_onto_each_other() {
    let w = loaded(Box::new(TestTerrain::new(1)), 3);
    let mut total = 0;
    for z in -2..=2 {
        for x in -2..2 {
            let (a, b) = (tile(&w, x, z), tile(&w, x + 1, z));
            let (r, l) = (openings(&a, 2, 2), openings(&b, 0, 2));
            assert!((r - l).abs() <= 2, "tile ({x}, {z}): {r} against {l}");
            total += r;
        }
    }
    assert!(total > 200);
}

#[test]
fn a_crater_changes_only_tiles_in_reach() {
    let mut w = loaded(
        Box::new(FlatSource {
            height: 1.0,
            material: Material::Dirt,
        }),
        3,
    );
    // Deep and steep: the walls are too steep to walk.
    let at = WorldPos::new(I64Vec3::ZERO, Vec3::new(8.0, 1.0, 8.0));
    let before = (tile(&w, 0, 0), tile(&w, 2, 0));
    for dy in 0..4 {
        let p = WorldPos::new(at.chunk, at.local - Vec3::Y * dy as f32);
        w.apply(&Edit::sphere(p, 3.0, EditOp::Remove, Material::Air));
    }
    let after = (tile(&w, 0, 0), tile(&w, 2, 0));
    assert_eq!(before.1, after.1);
    assert!(after.0.area_m2() < before.0.area_m2() - 15.0);
}

#[test]
fn the_generated_caves_have_floors_under_the_ground() {
    let g = Generator::new(1);
    // A cave column near spawn (as `tests/caves.rs` finds its district).
    let (cx, cz) = (-60..=60i64)
        .flat_map(|z| (-60..=60i64).map(move |x| (x, z)))
        .filter(|&(x, z)| {
            let (px, pz) = (x as f32 * 16.0, z as f32 * 16.0);
            g.cave_strength(px, pz) >= 1.0 && g.column(px, pz).height > g.params().sea_level_m + 2.0
        })
        .min_by_key(|(x, z)| x * x + z * z)
        .expect("a cave district");
    let mut w = WorldData::new(1, Box::new(Generator::new(1)));
    for z in cz - 3..=cz + 3 {
        for x in cx - 3..=cx + 3 {
            let (lo, hi) = g.deep_layers(x, z, 0);
            for y in lo..=hi {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
    let mut buried = 0;
    for z in cz - 2..=cz + 2 {
        for x in cx - 2..=cx + 2 {
            let t = tile(&w, x, z);
            for p in &t.polys {
                let v = t.vert(p.verts[0]);
                let h = g
                    .column(x as f32 * 16.0 + v.x, z as f32 * 16.0 + v.z)
                    .height;
                buried += usize::from(h - (t.base as f32 * 16.0 + v.y) > 2.0);
            }
        }
    }
    assert!(buried > 5, "{buried} polygons in caves");
}
