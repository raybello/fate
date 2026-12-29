//! Navmesh tiles following the player and the digging (FATE-126).

use fate_core::math::I64Vec3;
use fate_core::{Vec3, WorldPos};
use fate_world::nav::{
    self, NavConfig, NavPoint, NavQuery, NavTiles, TileCoord, TileInput, straight_path,
};
use fate_world::source::FlatSource;
use fate_world::{Brush, ChunkCoord, Edit, EditOp, Material, WorldData};

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z))
}

/// Flat ground at 1 m, chunk columns `-r..=r`, its events taken.
fn flat(r: i64) -> WorldData {
    let mut w = WorldData::new(
        1,
        Box::new(FlatSource {
            height: 1.0,
            material: Material::Dirt,
        }),
    );
    for z in -r..=r {
        for x in -r..=r {
            for y in -1..=0 {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
    w.drain_events();
    w
}

/// The shipped settings, 40 m around the player.
fn cfg() -> NavConfig {
    let mut c = *nav::config();
    c.stream.radius_m = 40.0;
    c
}

/// A shaft too steep to walk into.
fn shaft(w: &mut WorldData, x: f32, z: f32) {
    for k in 0..4 {
        w.apply(&Edit::sphere(
            at(x, 1.0 - k as f32, z),
            2.5,
            EditOp::Remove,
            Material::Air,
        ));
    }
}

/// Every tile is what building it now would give.
fn assert_current(n: &NavTiles, w: &WorldData) {
    let c = cfg();
    let mut count = 0;
    for t in n.mesh.tiles() {
        let i = TileInput::gather(w, t.coord, &c).expect("loaded");
        assert!(**t == nav::build_tile(&i, &c), "{:?} is stale", t.coord);
        count += 1;
    }
    assert!(count > 12, "{count} tiles");
}

fn stand(n: &NavTiles, x: f32, z: f32) -> Option<NavPoint> {
    n.mesh
        .nearest(Vec3::new(x, 1.0, z), Vec3::new(0.3, 1.0, 0.3))
}

#[test]
fn a_dig_rebuilds_only_the_tiles_it_touches_on_a_fixed_tick() {
    let mut w = flat(4);
    let mut n = NavTiles::new(cfg());
    let me = [at(8.0, 1.0, 8.0)];
    n.prime(&w, &me);
    assert_current(&n, &w);
    assert_eq!(n.pending(), 0);
    assert!(stand(&n, 8.0, 8.0).is_some());
    // In the middle of tile (0, 0): no neighbour reads the samples it moves.
    shaft(&mut w, 8.0, 8.0);
    n.changed(&w.drain_events());
    let mut changed = Vec::new();
    for t in 0..40 {
        for c in n.tick(&w, &me) {
            changed.push((t, c));
        }
    }
    let latency = cfg().stream.latency_ticks;
    assert_eq!(changed, [(latency, TileCoord::new(0, 0))]);
    assert_eq!(n.pending(), 0);
    assert!(stand(&n, 8.0, 8.0).is_none(), "the shaft is a hole");
    assert_current(&n, &w);
    // On a tile side, both tiles change.
    shaft(&mut w, 16.0, 8.0);
    n.changed(&w.drain_events());
    let mut changed: Vec<TileCoord> = (0..40).flat_map(|_| n.tick(&w, &me)).collect();
    changed.sort();
    assert_eq!(changed, [TileCoord::new(0, 0), TileCoord::new(1, 0)]);
    assert_current(&n, &w);
}

#[test]
fn a_path_goes_around_a_fresh_trench_and_back_once_it_is_filled() {
    let mut w = flat(4);
    let mut n = NavTiles::new(cfg());
    let me = [at(8.0, 1.0, 8.0)];
    n.prime(&w, &me);
    let route = |n: &NavTiles| {
        let (a, b) = (
            stand(n, -4.0, 8.0).expect("ground"),
            stand(n, 20.0, 8.0).expect("ground"),
        );
        let p = NavQuery::new()
            .find_path(&n.mesh, a, b, 1024)
            .expect("fresh");
        assert!(p.complete);
        let mut out = Vec::new();
        straight_path(&n.mesh, a.pos, b.pos, &p.polys, 32, &mut out);
        out.len()
    };
    assert_eq!(route(&n), 1);
    // 4 m wide, 26 m long and 4 m deep; filled, the ground is level again.
    let trench = |w: &mut WorldData, op: EditOp, m: Material| {
        w.apply(&Edit {
            brush: Brush::Box,
            size: Vec3::new(2.0, 2.0, 13.0),
            ..Edit::sphere(at(8.0, -1.0, 8.0), 1.0, op, m)
        });
    };
    let settle = |n: &mut NavTiles, w: &mut WorldData| {
        n.changed(&w.drain_events());
        for _ in 0..60 {
            n.tick(w, &me);
        }
        assert_eq!(n.pending(), 0);
        assert_current(n, w);
    };
    trench(&mut w, EditOp::Remove, Material::Air);
    settle(&mut n, &mut w);
    assert!(route(&n) > 1, "around the trench");
    trench(&mut w, EditOp::Add, Material::Dirt);
    settle(&mut n, &mut w);
    assert_eq!(route(&n), 1, "straight across the filled trench");
}

#[test]
fn steady_digging_never_stalls_the_queue_and_repeats_exactly() {
    let run = || {
        let mut w = flat(4);
        let mut n = NavTiles::new(cfg());
        let me = [at(8.0, 1.0, 8.0)];
        n.prime(&w, &me);
        let mut log = Vec::new();
        for t in 0..120u32 {
            if t < 80 {
                let k = t as f32;
                w.apply(&Edit::sphere(
                    at(k * 0.4 - 8.0, 0.0, 8.0 + (k * 0.7) % 5.0),
                    1.5,
                    EditOp::Remove,
                    Material::Air,
                ));
            }
            n.changed(&w.drain_events());
            for c in n.tick(&w, &me) {
                log.push((t, c, n.mesh.tile(c).map_or(0, |t| t.hash())));
            }
        }
        assert_eq!(n.pending(), 0);
        assert_current(&n, &w);
        log
    };
    let a = run();
    assert!(a.len() > 20, "{} builds", a.len());
    assert!(a.iter().any(|(t, ..)| *t < 20), "tiles land while digging");
    assert_eq!(a, run());
}

#[test]
fn tiles_follow_the_player() {
    let mut w = flat(9);
    let mut n = NavTiles::new(cfg());
    n.prime(&w, &[at(-60.0, 1.0, 0.0)]);
    assert!(stand(&n, -60.0, 0.0).is_some() && stand(&n, 60.0, 0.0).is_none());
    // 30 m/s across the map: the ground ahead is always there.
    for t in 0..240 {
        let x = -60.0 + t as f32 * 0.5;
        n.changed(&w.drain_events());
        n.tick(&w, &[at(x, 1.0, 0.0)]);
        assert!(stand(&n, x, 0.0).is_some(), "no ground at {x}");
        assert!(stand(&n, x + 20.0, 0.0).is_some(), "nothing ahead of {x}");
    }
    assert!(stand(&n, -60.0, 0.0).is_none(), "dropped behind");
    // Its ground unloads: the tile goes.
    for y in -1..=0 {
        w.evict(ChunkCoord::new(4, y, 0));
    }
    n.changed(&w.drain_events());
    for _ in 0..40 {
        n.tick(&w, &[at(60.0, 1.0, 0.0)]);
    }
    assert!(n.mesh.tile(TileCoord::new(4, 0)).is_none());
}
