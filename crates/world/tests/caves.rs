//! FATE-133 caves (generator version 2): they stay clear of the missions'
//! route, chunks agree on shared faces, the loaded layers reach the cave
//! floor, and a world saved by version 1 keeps opening and replaying to the
//! ground it was made with, without caves.
//!
//! `cargo test --release -p fate-world --test caves`.

use fate_core::math::I64Vec3;
use fate_core::{Vec2, Vec3, WorldPos};
use fate_world::persist::{
    self, GEN_VERSION, MemoryWorldStore, SaveRules, SavedWorld, WorldKind, WorldProfile, WorldStore,
};
use fate_world::voxel::{SAMPLES, index};
use fate_world::worldgen::{CAVES_FROM, Generator};
use fate_world::{ChunkCoord, ChunkSource, Edit, EditOp, Material, WorldData};

const SEED: u64 = 1;

/// The nearest full-strength cave column to spawn, on a 16 m grid.
fn district(g: &Generator) -> Vec2 {
    let mut best: Option<(f32, Vec2)> = None;
    for k in -60..=60 {
        for i in -60..=60 {
            let p = Vec2::new(i as f32 * 16.0, k as f32 * 16.0);
            if g.cave_strength(p.x, p.y) >= 1.0
                && g.column(p.x, p.y).height > g.params().sea_level_m + 2.0
                && best.is_none_or(|(d, _)| p.length() < d)
            {
                best = Some((p.length(), p));
            }
        }
    }
    best.expect("a cave district within 1 km").1
}

/// The LOD 0 chunk columns of a 96 m square at `at`, with the layers the
/// version 2 generator loads there.
fn region(g: &Generator, at: Vec2) -> Vec<ChunkCoord> {
    let (cx, cz) = ((at.x / 16.0).floor() as i64, (at.y / 16.0).floor() as i64);
    let mut out = Vec::new();
    for z in cz - 3..cz + 3 {
        for x in cx - 3..cx + 3 {
            let (lo, hi) = g.deep_layers(x, z, 0);
            for y in lo..=hi {
                out.push(ChunkCoord::new(x, y, z));
            }
        }
    }
    out
}

/// Air samples more than a metre under the column's ground.
fn buried_air(g: &Generator, c: ChunkCoord) -> usize {
    let ch = g.chunk(c);
    let mut n = 0;
    for k in 0..SAMPLES {
        for i in 0..SAMPLES {
            let x = (c.x * 32 + i as i64) as f32 * 0.5;
            let z = (c.z * 32 + k as i64) as f32 * 0.5;
            let h = g.column(x, z).height;
            for j in 0..SAMPLES {
                let y = (c.y * 32 + j as i64) as f32 * 0.5;
                n += usize::from(h - y > 1.0 && ch.sdf[index(i, j, k)] > 0);
            }
        }
    }
    n
}

#[test]
fn version_2_has_caves_and_version_1_has_none() {
    assert_eq!(GEN_VERSION, CAVES_FROM, "this build makes caves");
    let g = Generator::new(SEED);
    assert!(g.caves());
    let v1 = g.clone().with_gen_version(1);
    let cs = region(&g, district(&g));
    let new: usize = cs.iter().map(|c| buried_air(&g, *c)).sum();
    let old: usize = cs.iter().map(|c| buried_air(&v1, *c)).sum();
    assert_eq!(old, 0, "version 1 has no caves");
    assert!(
        new > 1_000,
        "version 2 carves caves: {new} buried air samples"
    );
}

#[test]
fn caves_stay_clear_of_the_route() {
    for seed in 1..=3 {
        let g = Generator::new(seed);
        let v1 = g.clone().with_gen_version(1);
        let settle = g.settlement().local;
        let road = Vec2::new(settle.x, settle.z);
        let outer = g.params().settlement.clear_outer_m;
        // No cave strength within the clear zone along the road and around
        // the town and the settlement.
        for t in 0..=60 {
            let on = road * (t as f32 / 60.0);
            let side = Vec2::new(-road.y, road.x).normalize();
            for s in -14..=14 {
                let p = on + side * (s as f32 * outer / 14.0);
                assert_eq!(
                    g.cave_strength(p.x, p.y),
                    0.0,
                    "seed {seed}: caves at {p:?}"
                );
            }
        }
        // The chunks along the road and in the town are as version 1 made
        // them, so the missions' ground is unchanged.
        for t in 0..=24 {
            let on = road * (t as f32 / 24.0);
            let (cx, cz) = ((on.x / 16.0).floor() as i64, (on.y / 16.0).floor() as i64);
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (-1, 0), (0, -1)] {
                let (x, z) = (cx + dx, cz + dz);
                let (lo, hi) = g.surface_layers(x, z, 0);
                assert_eq!((lo, hi), v1.surface_layers(x, z, 0), "seed {seed}: layers");
                assert_eq!(
                    g.deep_layers(x, z, 0),
                    (lo, hi),
                    "seed {seed}: no caves under"
                );
                for y in lo - 1..=hi {
                    let c = ChunkCoord::new(x, y, z);
                    assert_eq!(g.chunk(c).hash(), v1.chunk(c).hash(), "seed {seed}: {c:?}");
                }
            }
        }
    }
}

#[test]
fn cave_chunks_agree_on_shared_faces() {
    let g = Generator::new(SEED);
    let at = district(&g);
    let (cx, cz) = ((at.x / 16.0).floor() as i64, (at.y / 16.0).floor() as i64);
    let (lo, _) = g.deep_layers(cx, cz, 0);
    let mut checked = 0;
    for y in lo..lo + 2 {
        let a = g.chunk(ChunkCoord::new(cx, y, cz));
        let (bx, by, bz) = (
            g.chunk(ChunkCoord::new(cx + 1, y, cz)),
            g.chunk(ChunkCoord::new(cx, y + 1, cz)),
            g.chunk(ChunkCoord::new(cx, y, cz + 1)),
        );
        for u in 0..SAMPLES {
            for v in 0..SAMPLES {
                let last = SAMPLES - 1;
                assert_eq!(a.sdf[index(last, u, v)], bx.sdf[index(0, u, v)]);
                assert_eq!(a.sdf[index(u, last, v)], by.sdf[index(u, 0, v)]);
                assert_eq!(a.sdf[index(u, v, last)], bz.sdf[index(u, v, 0)]);
                assert_eq!(a.mat[index(last, u, v)], bx.mat[index(0, u, v)]);
                checked += 3;
            }
        }
        assert_eq!(g.chunk(ChunkCoord::new(cx, y, cz)).hash(), a.hash(), "pure");
    }
    assert!(checked > 0);
}

#[test]
fn the_loaded_layers_reach_the_cave_floor() {
    let g = Generator::new(SEED);
    let v1 = g.clone().with_gen_version(1);
    let at = district(&g);
    let (cx, cz) = ((at.x / 16.0).floor() as i64, (at.y / 16.0).floor() as i64);
    let mut deeper = 0;
    for z in cz - 6..cz + 6 {
        for x in cx - 6..cx + 6 {
            let (lo, _) = g.deep_layers(x, z, 0);
            deeper += usize::from(lo < v1.deep_layers(x, z, 0).0);
            // The layer under the lowest loaded one is untouched by caves,
            // so no tunnel runs into a chunk that is never loaded.
            let c = ChunkCoord::new(x, lo - 1, z);
            assert_eq!(
                g.chunk(c).hash(),
                v1.chunk(c).hash(),
                "caves below the loaded layers at {c:?}"
            );
            // The surface layers alone are version 1's; coarser LODs have no
            // caves and load as before either way.
            assert_eq!(g.surface_layers(x, z, 0), v1.surface_layers(x, z, 0));
            for lod in 1..=2 {
                assert_eq!(g.surface_layers(x, z, lod), v1.surface_layers(x, z, lod));
                assert_eq!(g.deep_layers(x, z, lod), v1.surface_layers(x, z, lod));
            }
        }
    }
    assert!(deeper > 0, "some columns load deeper for their caves");
}

/// Digs into the cave district at `at`: shovels on the ground and a 3 m
/// sphere down into the cave band.
fn digs(g: &Generator, at: Vec2) -> Vec<Edit> {
    let mut out = Vec::new();
    for i in 0..12 {
        let (x, z) = (
            at.x + i as f32 * 1.7 - 10.0,
            at.y + (i % 4) as f32 * 2.3 - 3.0,
        );
        let h = g.column(x, z).height;
        let pos = WorldPos::new(I64Vec3::ZERO, Vec3::new(x, h, z));
        out.push(Edit::sphere(pos, 1.0, EditOp::Remove, Material::Air));
    }
    let h = g.column(at.x, at.y).height;
    let pos = WorldPos::new(I64Vec3::ZERO, Vec3::new(at.x, h - 4.0, at.y));
    out.push(Edit::sphere(pos, 3.0, EditOp::Remove, Material::Air));
    out.push(Edit::sphere(pos, 1.5, EditOp::Add, Material::Dirt));
    out
}

/// The same region built live from `source` with `edits` (quantised, as a
/// save stores them).
fn live(source: Generator, cs: &[ChunkCoord], edits: &[Edit]) -> Vec<u64> {
    let mut w = WorldData::new(SEED, Box::new(source));
    for c in cs {
        w.load(*c);
    }
    for e in edits {
        w.apply(&persist::quantize(e).expect("quantises"));
    }
    cs.iter()
        .map(|c| w.chunk(*c).expect("loaded").hash())
        .collect()
}

/// Saves `edits` in a world of generator version `version`, then reopens
/// it with this build's generator.
fn saved_and_reopened(version: u32, cs: &[ChunkCoord], edits: &[Edit]) -> Vec<u64> {
    let mut store = MemoryWorldStore::default();
    let id = store
        .create_world(SEED, version, WorldKind::PlayerWorld, WorldProfile::Mission)
        .expect("create");
    let meta = store.world(&id).expect("read").expect("exists");
    let mut w = WorldData::persistent(Box::new(Generator::new(SEED)), SavedWorld::new(meta));
    for c in cs {
        w.load(*c);
    }
    for e in edits {
        w.apply(e);
    }
    w.save_now(&mut store, SaveRules::builtin()).expect("save");
    let saved = SavedWorld::open(&mut store, &id).expect("an older world opens");
    let mut w = WorldData::persistent(Box::new(Generator::new(SEED)), saved);
    for c in cs {
        w.load(*c);
    }
    cs.iter()
        .map(|c| w.chunk(*c).expect("loaded").hash())
        .collect()
}

#[test]
fn a_version_1_save_opens_and_replays_without_caves() {
    let g = Generator::new(SEED);
    let at = district(&g);
    let cs = region(&g, at);
    let edits = digs(&g, at);
    let reopened = saved_and_reopened(1, &cs, &edits);
    assert_eq!(
        reopened,
        live(g.clone().with_gen_version(1), &cs, &edits),
        "a version 1 world replays to its own ground"
    );
    assert_ne!(
        reopened,
        live(g.clone(), &cs, &edits),
        "and that ground is not version 2's"
    );
}

#[test]
fn a_version_2_save_replays_with_its_caves() {
    let g = Generator::new(SEED);
    let at = district(&g);
    let cs = region(&g, at);
    let edits = digs(&g, at);
    assert_eq!(
        saved_and_reopened(GEN_VERSION, &cs, &edits),
        live(g, &cs, &edits)
    );
}

#[test]
fn attaching_a_version_1_save_rebuilds_the_loaded_chunks_without_caves() {
    let g = Generator::new(SEED);
    let at = district(&g);
    let cs = region(&g, at);
    // A live world made with caves, then attached to a version 1 save (the
    // game's start-up order: terrain first, then the player's world).
    let mut w = WorldData::new(SEED, Box::new(g.clone()));
    for c in &cs {
        w.load(*c);
    }
    let mut store = MemoryWorldStore::default();
    let id = store
        .create_world(SEED, 1, WorldKind::PlayerWorld, WorldProfile::Mission)
        .expect("create");
    let rebuilt = w
        .attach_save(SavedWorld::open(&mut store, &id).expect("open"))
        .chunks;
    assert_eq!(rebuilt.len(), cs.len());
    let v1 = g.with_gen_version(1);
    for c in &cs {
        assert_eq!(
            w.chunk(*c).expect("loaded").hash(),
            v1.chunk(*c).hash(),
            "{c:?}"
        );
    }
}

#[test]
fn a_world_from_a_newer_generator_is_refused() {
    let mut store = MemoryWorldStore::default();
    let id = store
        .create_world(
            SEED,
            GEN_VERSION + 1,
            WorldKind::PlayerWorld,
            WorldProfile::Mission,
        )
        .expect("create");
    assert!(matches!(
        SavedWorld::open(&mut store, &id),
        Err(persist::OpenError::GenVersion { .. })
    ));
}

#[test]
fn residency_forgets_the_layers_of_the_version_it_left() {
    use fate_world::{Residency, ResidencyConfig};
    let g = Generator::new(SEED);
    let at = district(&g);
    let focus = |dx: f32| {
        let (x, z) = (at.x + dx, at.y);
        WorldPos::new(I64Vec3::ZERO, Vec3::new(x, g.column(x, z).height, z))
    };
    let mut w = WorldData::new(SEED, Box::new(g.clone()));
    let mut r = Residency::new(ResidencyConfig {
        rings: [64.0, 64.0, 64.0],
        cap: usize::MAX,
        loads_per_update: usize::MAX,
        ..Default::default()
    });
    r.update_sync(&mut w, focus(0.0));
    let mut store = MemoryWorldStore::default();
    let id = store
        .create_world(SEED, 1, WorldKind::PlayerWorld, WorldProfile::Mission)
        .expect("create");
    w.attach_save(SavedWorld::open(&mut store, &id).expect("open"));
    r.forget_layers();
    // The next refresh (after moving) wants what version 1 wants.
    r.update_sync(&mut w, focus(16.0));
    assert_eq!(r.wanted(), r.wanted_set(&w, focus(16.0)).as_slice());
    let v1 = WorldData::new(SEED, Box::new(g.clone().with_gen_version(1)));
    assert_eq!(r.wanted(), r.wanted_set(&v1, focus(16.0)).as_slice());
}

#[test]
fn cave_layers_load_only_near_the_focus() {
    use fate_world::{Residency, ResidencyConfig};
    let g = Generator::new(SEED);
    let at = district(&g);
    let focus = WorldPos::new(
        I64Vec3::ZERO,
        Vec3::new(at.x, g.column(at.x, at.y).height, at.y),
    );
    let config = ResidencyConfig {
        cap: usize::MAX,
        ..Default::default()
    };
    let r = Residency::new(config);
    let w2 = WorldData::new(SEED, Box::new(g.clone()));
    let w1 = WorldData::new(SEED, Box::new(g.clone().with_gen_version(1)));
    let (new, old) = (r.wanted_set(&w2, focus), r.wanted_set(&w1, focus));
    // Every extra chunk is an LOD 0 cave layer within sync_m of the focus.
    let extra: Vec<&ChunkCoord> = new.iter().filter(|c| !old.contains(c)).collect();
    assert!(!extra.is_empty(), "caves load under the focus");
    for c in &extra {
        assert_eq!(c.lod, 0, "{c:?}");
        let centre = Vec2::new((c.x as f32 + 0.5) * 16.0, (c.z as f32 + 0.5) * 16.0);
        let d = (centre - at).length();
        assert!(d <= config.sync_m + 12.0, "{c:?} is {d} m out");
        let (lo, _) = g.surface_layers(c.x, c.z, 0);
        assert!(c.y < lo, "{c:?} is a cave layer");
    }
    assert!(old.iter().all(|c| new.contains(c)), "nothing is pushed out");
    // At the game's cap the far rings stay as version 1 has them: the cave
    // layers come on top.
    let capped = Residency::new(ResidencyConfig::default());
    let (new, old) = (capped.wanted_set(&w2, focus), capped.wanted_set(&w1, focus));
    let surface: Vec<&ChunkCoord> = new.iter().filter(|c| !extra.contains(c)).collect();
    assert_eq!(surface.len(), old.len().min(ResidencyConfig::default().cap));
    assert!(
        old.iter().all(|c| new.contains(c)),
        "the far rings are not pushed out"
    );
    assert_eq!(new.len(), old.len() + extra.len());
}
