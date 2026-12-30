//! The open-world shaping layer (FATE-128): it leaves mission ground alone,
//! keeps the route where it was, and shapes the land away from it.

use fate_world::ChunkSource;
use fate_world::voxel::ChunkCoord;
use fate_world::worldgen::{Biome, Generator};

/// Mission worlds never get the shaping layer.
#[test]
fn mission_generator_is_not_shaped() {
    assert!(!Generator::new(1).is_open_world());
    assert!(Generator::open_world(1).is_open_world());
}

/// The town, the road and the settlement are where they are without
/// shaping, and so are the spawn and the prefabs.
#[test]
fn the_route_is_unchanged() {
    for seed in 1..=3 {
        let (m, o) = (Generator::new(seed), Generator::open_world(seed));
        assert_eq!(m.spawn(), o.spawn());
        assert_eq!(m.settlement(), o.settlement());
        // The town's placements come first and are the same; the open world
        // adds its tunnel portals after them.
        assert_eq!(m.placements(), &o.placements()[..m.placements().len()]);
        assert!(
            o.placements()[m.placements().len()..]
                .iter()
                .all(|pl| pl.prefab_id == "tunnel_portal")
        );
        let s = m.settlement();
        let s = s.chunk.as_vec3() * fate_core::CHUNK_SIZE + s.local;
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            let (x, z) = (s.x * t, s.z * t);
            assert_eq!(
                m.column(x, z).height,
                o.column(x, z).height,
                "seed {seed} at {t}"
            );
        }
        // The town's chunks are bit-identical.
        let (lo, _) = m.surface_layers(0, 0, 0);
        for y in lo..lo + 2 {
            let c = ChunkCoord::new(0, y, 0);
            assert_eq!(m.chunk(c).hash(), o.chunk(c).hash());
        }
    }
}

/// Away from the route the ground rises and steepens: more relief, and
/// some cliffs, on every seed.
#[test]
fn open_ground_is_shaped() {
    for seed in 1..=3 {
        let (m, o) = (Generator::new(seed), Generator::open_world(seed));
        let (mut differ, mut mesa, mut cliffs, mut n) = (0, 0, 0, 0);
        for k in -40..40 {
            for i in -40..40 {
                let (x, z) = (i as f32 * 50.0, k as f32 * 50.0);
                let (cm, co) = (m.column(x, z), o.column(x, z));
                if cm.height < m.params().sea_level_m {
                    continue;
                }
                n += 1;
                differ += usize::from(co.height != cm.height);
                mesa += usize::from(co.biome == Biome::Mesa);
                let s = (o.column(x + 1.0, z).height - o.column(x - 1.0, z).height).abs() / 2.0;
                cliffs += usize::from(s > 1.5);
            }
        }
        assert!(
            differ * 2 > n,
            "seed {seed}: {differ} of {n} columns shaped"
        );
        assert!(mesa > 0, "seed {seed}: no mesa");
        assert!(cliffs > 0, "seed {seed}: no cliffs");
    }
}

/// Generation stays within the chunk budget's order: an open-world chunk
/// is a pure function of its coordinate, the same every time.
#[test]
fn chunks_are_pure() {
    let g = Generator::open_world(2);
    for x in 20..24 {
        let (lo, hi) = g.surface_layers(x, 7, 0);
        for y in lo..=hi {
            let c = ChunkCoord::new(x, y, 7);
            assert_eq!(g.chunk(c).hash(), g.clone().chunk(c).hash());
        }
    }
}
