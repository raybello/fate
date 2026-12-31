//! FATE-133 detached islands: a bridge span cut at both ends is found and
//! removed while one cut at one end stays; ground that reaches the search
//! region's edge counts as held (the documented limit, tested at the size
//! limit); a piece too wide for one record's box is split; island records
//! replay per chunk; and a save written before Island records existed
//! reloads to the same terrain.
//!
//! `cargo test -p fate-world --test islands`.

use fate_core::math::I64Vec3;
use fate_core::{Vec3, WorldPos};
use fate_world::edit::{Brush, Edit, EditOp};
use fate_world::islands::{self, Island};
use fate_world::persist::EditRecord;
use fate_world::source::FlatSource;
use fate_world::world_data::apply_to_chunk;
use fate_world::{ChunkCoord, Material, VOXEL, WorldData};

const GROUND: f32 = 4.0;

fn world() -> WorldData {
    let mut w = WorldData::new(
        1,
        Box::new(FlatSource {
            height: GROUND,
            material: Material::Dirt,
        }),
    );
    for z in -4..4 {
        for x in -4..4 {
            for y in -1..2 {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
    w
}

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z))
}

fn add_box(w: &mut WorldData, centre: WorldPos, half: Vec3, m: Material) {
    w.apply(&Edit {
        brush: Brush::Box,
        size: half,
        ..Edit::sphere(centre, 1.0, EditOp::Add, m)
    });
}

/// Two rock pillars 3 m high, 10 m apart, joined at the top by a 1 m thick
/// concrete span.
fn bridge(w: &mut WorldData) {
    for x in [-5.0f32, 5.0] {
        add_box(
            w,
            at(x, GROUND + 1.5, 0.0),
            Vec3::new(0.75, 1.5, 1.5),
            Material::Rock,
        );
    }
    add_box(
        w,
        at(0.0, GROUND + 3.5, 0.0),
        Vec3::new(5.75, 0.5, 1.5),
        Material::Concrete,
    );
}

fn cut(w: &mut WorldData, x: f32) -> Vec<Island> {
    let e = Edit::sphere(at(x, GROUND + 3.5, 0.0), 1.8, EditOp::Remove, Material::Air);
    w.apply(&e);
    w.detached_islands(&e)
}

#[test]
fn a_span_cut_at_both_ends_drops_and_one_cut_at_one_end_stays() {
    let mut w = world();
    bridge(&mut w);
    let first = cut(&mut w, -3.0);
    assert!(
        first.is_empty(),
        "still held by the right pillar: {:?}",
        first
            .iter()
            .map(|i| (i.volume, i.centroid, i.material, i.samples.len()))
            .collect::<Vec<_>>()
    );
    let found = cut(&mut w, 3.0);
    assert_eq!(found.len(), 1, "the middle of the span is loose");
    let island = &found[0];
    assert_eq!(island.material, Material::Concrete);
    assert!((2.0..12.0).contains(&island.volume), "{} m³", island.volume);
    for e in &island.edits {
        w.apply(e);
    }
    assert!(
        w.sample(at(0.0, GROUND + 3.5, 0.0)).0 > 0.0,
        "the span is gone"
    );
    // The pillars and the ground stay.
    assert!(w.sample(at(-5.0, GROUND + 1.0, 0.0)).0 < 0.0);
    assert!(w.sample(at(0.0, GROUND - 0.5, 0.0)).0 < 0.0);
    assert!(w.detached_islands(&island.edits[0]).is_empty());
}

#[test]
fn ground_that_reaches_the_region_edge_counts_as_held() {
    // A floating slab, held by nothing, cut in the middle. Its halves are
    // islands while they fit inside the search region (the cut's box plus
    // margin_m each side), and held once they reach its edge: the
    // documented failure case for spans longer than the region.
    let margin = islands::margin_m();
    let reach = 1.8 + 2.0 * VOXEL + margin; // sphere radius + apron + margin
    for (half_len, loose) in [(reach - 2.0, true), (reach + 2.0, false)] {
        let mut w = world();
        add_box(
            &mut w,
            at(0.0, GROUND + 6.0, 0.0),
            Vec3::new(half_len, 0.5, 1.0),
            Material::Rock,
        );
        let e = Edit::sphere(
            at(0.0, GROUND + 6.0, 0.0),
            1.8,
            EditOp::Remove,
            Material::Air,
        );
        w.apply(&e);
        let found = w.detached_islands(&e);
        assert_eq!(
            !found.is_empty(),
            loose,
            "half-length {half_len} m, reach {reach} m: {} islands",
            found.len()
        );
    }
}

#[test]
fn a_piece_too_wide_for_one_box_is_split_and_every_sample_is_cleared() {
    // A 33-sample line along x through one chunk, seeded at one end: its box
    // around the seed would need 16.25 m, past the record's 15.9 m.
    let line: Vec<I64Vec3> = (0..=32).map(|x| I64Vec3::new(x, 10, 10)).collect();
    let edits = islands::removal(&line);
    let in_chunk: Vec<&Edit> = edits
        .iter()
        .filter(|e| {
            islands::chunks_of(islands::sample_at(e.pos)).contains(&ChunkCoord::new(0, 0, 0))
        })
        .collect();
    assert!(in_chunk.len() >= 2, "split: {} records", in_chunk.len());
    assert!(
        edits.iter().all(|e| e.size.max_element() <= 15.9),
        "every box fits a record"
    );
    // Every record survives the 16-byte record.
    for e in &edits {
        let back = EditRecord::from_edit(e, e.pos.chunk)
            .unwrap()
            .to_edit(e.pos.chunk)
            .unwrap();
        assert_eq!(back.brush, Brush::Island);
    }
    // Applying them to a chunk holding the line clears all of it.
    let mut chunk = fate_world::Chunk::from_fn(ChunkCoord::new(0, 0, 0), |p| {
        let solid = (p.y - 5.0).abs() < 0.3 && (p.z - 5.0).abs() < 0.3;
        (if solid { -0.2 } else { 1.0 }, Material::Rock)
    });
    for e in &edits {
        apply_to_chunk(&mut chunk, ChunkCoord::new(0, 0, 0), e);
    }
    for x in 0..=32 {
        let i = fate_world::voxel::index(x, 10, 10);
        assert!(chunk.distance(i, VOXEL) > 0.0, "sample {x} cleared");
    }
}

#[test]
fn island_records_replay_chunk_by_chunk() {
    // A persistent world replays each chunk's log as the chunk loads: every
    // chunk, with only its own records, matches the live world.
    let mut live = world();
    bridge(&mut live);
    let mut edits: Vec<Edit> = Vec::new();
    for x in [-3.0f32, 3.0] {
        let e = Edit::sphere(at(x, GROUND + 3.5, 0.0), 1.8, EditOp::Remove, Material::Air);
        live.apply(&e);
        edits.push(e);
        for island in live.detached_islands(&e) {
            for ie in &island.edits {
                live.apply(ie);
                edits.push(*ie);
            }
        }
    }
    assert!(edits.iter().any(|e| e.brush == Brush::Island));
    let mut base = world();
    bridge(&mut base);
    for c in live.chunks().map(|(c, _)| *c).filter(|c| c.lod == 0) {
        let mut chunk = base.chunk(c).expect("loaded").clone();
        for e in edits
            .iter()
            .filter(|e| fate_world::world_data::lod0_chunks(e).contains(&c))
        {
            let back = EditRecord::from_edit(e, c.xyz())
                .unwrap()
                .to_edit(c.xyz())
                .unwrap();
            apply_to_chunk(&mut chunk, c, &back);
        }
        assert_eq!(
            chunk
                .sdf
                .iter()
                .map(|d| (*d >= 0) as u8)
                .collect::<Vec<_>>(),
            live.chunk(c)
                .unwrap()
                .sdf
                .iter()
                .map(|d| (*d >= 0) as u8)
                .collect::<Vec<_>>(),
            "chunk {c:?}"
        );
    }
}

#[test]
fn a_save_without_island_records_reloads_to_the_same_terrain() {
    // Records of the kinds that existed before Island records, as every save
    // so far holds them: decoding and replaying them gives exactly the
    // terrain the edits made (no migration).
    let edits = [
        Edit::sphere(at(1.0, GROUND, 1.0), 1.2, EditOp::Remove, Material::Air),
        Edit::sphere(at(3.0, GROUND + 0.5, 2.0), 0.8, EditOp::Add, Material::Dirt),
        Edit::sphere(at(-2.0, GROUND, -1.0), 1.5, EditOp::Paint, Material::Sand),
    ];
    // The live world applies each edit as its record reads back (FATE-47's
    // rule for persistent worlds), so the reload must match that exactly.
    let mut direct = world();
    for e in &edits {
        direct.apply(&fate_world::persist::quantize(e).expect("fits a record"));
    }
    let mut reloaded = world();
    for e in &edits {
        let c = e.pos.chunk;
        let r = EditRecord::from_edit(e, c).unwrap();
        assert_eq!(r.0[9] >> 4, 0, "a record kind from before");
        reloaded.apply(&r.to_edit(c).unwrap());
    }
    for (c, chunk) in direct.chunks() {
        assert_eq!(chunk.sdf, reloaded.chunk(*c).unwrap().sdf, "chunk {c:?}");
    }
}

/// FATE-133 part 6: a bridge blown at both ends in a persistent world (the
/// crater edits, then the Island records that drop the freed span) saves
/// and reopens to the same terrain.
#[test]
fn craters_and_islands_survive_a_save() {
    use fate_world::persist::{
        GEN_VERSION, MemoryWorldStore, SaveRules, SavedWorld, WorldKind, WorldProfile, WorldStore,
    };
    let source = || {
        Box::new(FlatSource {
            height: GROUND,
            material: Material::Dirt,
        })
    };
    let chunks: Vec<ChunkCoord> = (-4..4)
        .flat_map(|z| (-4..4).flat_map(move |x| (-1..2).map(move |y| ChunkCoord::new(x, y, z))))
        .collect();
    let mut store = MemoryWorldStore::default();
    let id = store
        .create_world(
            1,
            GEN_VERSION,
            WorldKind::PlayerWorld,
            WorldProfile::Mission,
        )
        .expect("create");
    let meta = store.world(&id).expect("read").expect("exists");
    let mut w = WorldData::persistent(source(), SavedWorld::new(meta));
    for c in &chunks {
        w.load(*c);
    }
    bridge(&mut w);
    let mut found = 0;
    for x in [-3.0f32, 3.0] {
        // 40 MJ: a 3.18 m crater whose bowl cuts through the 1 m span.
        for e in fate_world::edit::crater(at(x, GROUND + 4.0, 0.0), 40_000.0, 0.0).edits {
            w.apply(&e);
            for island in w.detached_islands(&e) {
                found += 1;
                for ie in &island.edits {
                    w.apply(ie);
                }
            }
        }
    }
    assert!(found >= 1, "the span came loose");
    assert!(
        w.sample(at(0.0, GROUND + 3.5, 0.0)).0 > 0.0,
        "and was removed"
    );
    let live: Vec<u64> = chunks
        .iter()
        .map(|c| w.chunk(*c).expect("loaded").hash())
        .collect();
    w.save_now(&mut store, SaveRules::builtin()).expect("save");
    let saved = SavedWorld::open(&mut store, &id).expect("open");
    let mut back = WorldData::persistent(source(), saved);
    for c in &chunks {
        back.load(*c);
    }
    let reopened: Vec<u64> = chunks
        .iter()
        .map(|c| back.chunk(*c).expect("loaded").hash())
        .collect();
    assert_eq!(reopened, live);
}
