//! FATE-47 solo world saves: a scripted dig session saved and reloaded is
//! identical, compaction keeps it identical, an offline journal catches up,
//! activity maps keep nothing, and the size and load budgets hold.
//!
//! `cargo test --release -p fate-world --test persist`.

use std::time::Instant;

use fate_core::math::{EulerRot, I64Vec3};
use fate_core::{Quat, Vec3, WorldPos};
use fate_world::persist::{
    self, EditRecord, FileWorldStore, GEN_VERSION, MemoryWorldStore, RECORD_BYTES, SaveRules,
    SavedWorld, StoreError, WorldKind, WorldProfile, WorldStore,
};
use fate_world::worldgen::Generator;
use fate_world::{Brush, ChunkCoord, Edit, EditOp, Material, WorldData};

const SEED: u64 = 4_711;

/// A deterministic stream of numbers in [0, 1).
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// `n` edits on the ground of a 64 m square at the origin: mostly shovel
/// digs, with fills, paint, smoothing and turned boxes.
fn session(n: usize) -> Vec<Edit> {
    let g = Generator::new(SEED);
    let mut r = Lcg(9);
    (0..n)
        .map(|_| {
            let (x, z) = (r.next() * 64.0, r.next() * 64.0);
            let y = g.column(x, z).height + (r.next() - 0.6) * 2.0;
            let pos = WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z));
            let k = r.next();
            let mut e = if k < 0.6 {
                Edit::sphere(pos, 0.5 + r.next(), EditOp::Remove, Material::Air)
            } else if k < 0.75 {
                Edit::sphere(pos, 0.5 + r.next() * 0.8, EditOp::Add, Material::Dirt)
            } else if k < 0.85 {
                Edit::sphere(pos, 1.0 + r.next(), EditOp::Paint, Material::Sand)
            } else if k < 0.93 {
                Edit::sphere(pos, 1.0 + r.next(), EditOp::Smooth, Material::Air)
            } else {
                Edit {
                    brush: Brush::Box,
                    size: Vec3::new(0.6 + r.next(), 0.4 + r.next(), 0.6 + r.next()),
                    rot: Quat::from_euler(EulerRot::YXZ, r.next() * 6.0 - 3.0, 0.2, 0.0),
                    ..Edit::sphere(pos, 1.0, EditOp::Remove, Material::Air)
                }
            };
            e.seq = 0;
            e
        })
        .collect()
}

/// The LOD 0 chunks the session's square covers.
fn region() -> Vec<ChunkCoord> {
    let g = Generator::new(SEED);
    let mut ys = (i64::MAX, i64::MIN);
    for i in 0..=16 {
        for j in 0..=16 {
            let h = g.column(i as f32 * 4.0, j as f32 * 4.0).height;
            ys.0 = ys.0.min(((h - 4.0) / 16.0).floor() as i64);
            ys.1 = ys.1.max(((h + 4.0) / 16.0).floor() as i64);
        }
    }
    let mut out = Vec::new();
    for x in -1..=4 {
        for z in -1..=4 {
            for y in ys.0..=ys.1 {
                out.push(ChunkCoord::new(x, y, z));
            }
        }
    }
    out
}

fn hashes(w: &WorldData, cs: &[ChunkCoord]) -> Vec<u64> {
    cs.iter()
        .map(|c| w.chunk(*c).expect("loaded").hash())
        .collect()
}

/// A new player world in `store`, loaded over the region.
fn new_world(store: &mut dyn WorldStore, kind: WorldKind) -> WorldData {
    let id = store
        .create_world(SEED, GEN_VERSION, kind, WorldProfile::Mission)
        .expect("create");
    let meta = store.world(&id).expect("read").expect("exists");
    let mut w = WorldData::persistent(Box::new(Generator::new(SEED)), SavedWorld::new(meta));
    for c in region() {
        w.load(c);
    }
    w
}

/// World `id` reopened from `store` and loaded over the region.
fn reopen(store: &mut dyn WorldStore, id: &persist::WorldId) -> WorldData {
    let saved = SavedWorld::open(store, id).expect("open");
    let mut w = WorldData::persistent(Box::new(Generator::new(SEED)), saved);
    for c in region() {
        w.load(c);
    }
    w
}

fn id_of(w: &WorldData) -> persist::WorldId {
    w.saved.as_ref().expect("persistent").meta.id.clone()
}

#[test]
fn a_record_is_16_bytes_and_round_trips() {
    assert_eq!(std::mem::size_of::<EditRecord>(), RECORD_BYTES);
    for e in session(200) {
        let q = persist::quantize(&e).expect("fits");
        // Quantising twice changes nothing, and the record in a neighbour
        // chunk's log decodes to the same edit.
        assert_eq!(persist::quantize(&q).expect("fits"), q);
        let n = q.pos.chunk + I64Vec3::new(1, 0, -1);
        let from_n = EditRecord::from_edit(&q, n)
            .expect("fits")
            .to_edit(n)
            .expect("reads");
        let d = (from_n.pos.chunk - q.pos.chunk).as_vec3() * fate_core::CHUNK_SIZE
            + from_n.pos.local
            - q.pos.local;
        assert!(d.length() < 1e-4, "{:?} vs {:?}", from_n.pos, q.pos);
        assert!((q.pos.local - e.pos.local).abs().max_element() <= 0.5 / 64.0 + 1e-4);
    }
}

/// Test 1 (FATE-47): 2,000 scripted edits, saved, then the world reopened
/// from the store: every touched chunk hashes the same. Memory and file
/// stores.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_dig_session_reloads_identically() {
    let dir = std::env::temp_dir().join(format!("fate-persist-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let rules = SaveRules::builtin();
    let mut mem = MemoryWorldStore::default();
    let mut file = FileWorldStore::new(&dir);
    for (name, store) in [
        ("memory", &mut mem as &mut dyn WorldStore),
        ("file", &mut file),
    ] {
        let mut live = new_world(store, WorldKind::PlayerWorld);
        for (i, e) in session(2000).iter().enumerate() {
            live.apply(e);
            live.tick_save(1.0 / 60.0, store, rules).expect("save");
            let _ = i;
        }
        live.save_now(store, rules).expect("save");
        let cs = region();
        let before = hashes(&live, &cs);
        let id = id_of(&live);
        let back = reopen(store, &id);
        assert_eq!(
            hashes(&back, &cs),
            before,
            "{name}: the reloaded world differs"
        );
        assert_eq!(
            back.hash(),
            live.hash(),
            "{name}: the reloaded world hashes differently"
        );
        let compacted = back
            .saved
            .as_ref()
            .expect("persistent")
            .chunks
            .values()
            .filter(|c| c.base.is_some())
            .count();
        eprintln!(
            "{name}: 2,000 edits over {} chunks reloaded identically ({compacted} chunks compacted)",
            cs.len()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Test 2: a chunk past 256 edits is compacted (snapshot stored, log
/// pruned), and loading from the snapshot gives the same chunk.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn compaction_keeps_the_world_identical() {
    let rules = SaveRules::builtin();
    let mut store = MemoryWorldStore::default();
    let mut live = new_world(&mut store, WorldKind::PlayerWorld);
    // 400 digs in one chunk.
    let g = Generator::new(SEED);
    let mut r = Lcg(3);
    for _ in 0..400 {
        let (x, z) = (4.0 + r.next() * 8.0, 4.0 + r.next() * 8.0);
        let y = g.column(x, z).height;
        live.apply(&Edit::sphere(
            WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z)),
            0.6,
            EditOp::Remove,
            Material::Air,
        ));
    }
    live.save_now(&mut store, rules).expect("save");
    let id = id_of(&live);
    let home = I64Vec3::new(0, (g.column(8.0, 8.0).height / 16.0).floor() as i64, 0);
    let snap = store.snapshot(&id, home).expect("read");
    let (upto, bytes) = snap.expect("the busy chunk was compacted");
    let left = store.edits_since(&id, home, 0).expect("read");
    eprintln!(
        "compaction: snapshot up to seq {upto}, {} B; {} edits left in the log",
        bytes.len(),
        left.len()
    );
    assert!(left.is_empty(), "edits up to the snapshot were not pruned");
    let cs = region();
    let back = reopen(&mut store, &id);
    assert_eq!(hashes(&back, &cs), hashes(&live, &cs));
    // More edits after the snapshot still reload.
    live.apply(&Edit::sphere(
        WorldPos::new(
            I64Vec3::ZERO,
            Vec3::new(8.0, g.column(8.0, 8.0).height, 8.0),
        ),
        1.0,
        EditOp::Add,
        Material::Rock,
    ));
    live.save_now(&mut store, rules).expect("save");
    let back = reopen(&mut store, &id);
    assert_eq!(hashes(&back, &cs), hashes(&live, &cs));
}

/// Test 3: while the store is offline the journal keeps its records; once
/// it is back they are flushed and the world reloads identically.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn an_offline_journal_catches_up() {
    let rules = SaveRules::builtin();
    let mut store = MemoryWorldStore::default();
    let mut live = new_world(&mut store, WorldKind::PlayerWorld);
    let edits = session(300);
    for e in &edits[..100] {
        live.apply(e);
    }
    live.save_now(&mut store, rules).expect("save");
    store.offline = true;
    for e in &edits[100..] {
        live.apply(e);
        let r = live.tick_save(0.5, &mut store, rules);
        assert!(matches!(r, Ok(()) | Err(StoreError::Unavailable(_))));
    }
    let waiting = live.saved.as_ref().expect("persistent").pending();
    assert!(waiting > 0, "nothing was kept while offline");
    store.offline = false;
    live.save_now(&mut store, rules).expect("back online");
    assert_eq!(live.saved.as_ref().expect("persistent").pending(), 0);
    let cs = region();
    let id = id_of(&live);
    let back = reopen(&mut store, &id);
    assert_eq!(hashes(&back, &cs), hashes(&live, &cs));
    eprintln!("offline: {waiting} records kept, flushed when the store came back");
}

#[test]
fn activity_maps_keep_no_edits_and_other_generators_refuse_to_load() {
    let mut store = MemoryWorldStore::default();
    let id = store
        .create_world(
            SEED,
            GEN_VERSION,
            WorldKind::Activity,
            WorldProfile::Mission,
        )
        .expect("create");
    let r = store.append_edits(&id, I64Vec3::ZERO, 0, &[EditRecord([0; 16])]);
    assert_eq!(r, Err(StoreError::Activity(id.clone())));
    // A world opened as an activity map does not persist or quantise.
    let meta = store.world(&id).expect("read").expect("exists");
    let w = WorldData::persistent(Box::new(Generator::new(SEED)), SavedWorld::new(meta));
    assert!(w.saved.is_none());
    // Another generator version refuses to load.
    let old = store
        .create_world(
            SEED,
            GEN_VERSION + 1,
            WorldKind::PlayerWorld,
            WorldProfile::Mission,
        )
        .expect("create");
    assert!(matches!(
        SavedWorld::open(&mut store, &old),
        Err(persist::OpenError::GenVersion { .. })
    ));
}

#[test]
fn sequence_numbers_follow_the_seam() {
    let mut store = MemoryWorldStore::default();
    let id = store
        .create_world(
            1,
            GEN_VERSION,
            WorldKind::PlayerWorld,
            WorldProfile::Mission,
        )
        .expect("create");
    let c = I64Vec3::new(2, 0, -1);
    let rec = |b: u8| EditRecord([b; 16]);
    assert_eq!(
        store.append_edits(&id, c, 0, &[rec(1), rec(2)]),
        Ok(persist::Append::Ok { next_seq: 2 })
    );
    // An append that does not start at next_seq conflicts.
    assert_eq!(
        store.append_edits(&id, c, 1, &[rec(3)]),
        Ok(persist::Append::Conflict { next_seq: 2 })
    );
    // edits_since is inclusive.
    assert_eq!(
        store.edits_since(&id, c, 1).expect("read"),
        vec![(1, rec(2))]
    );
    // A snapshot must be below next_seq, and hides what it covers.
    assert!(store.put_snapshot(&id, c, 2, b"x").is_err());
    store.put_snapshot(&id, c, 0, b"x").expect("snapshot");
    assert_eq!(
        store.edits_since(&id, c, 0).expect("read"),
        vec![(1, rec(2))]
    );
    assert_eq!(store.chunks(&id).expect("read"), vec![c]);
    // A local world takes its server id.
    store
        .remap(&id, persist::WorldId("server-7".into()))
        .expect("remap");
    assert!(
        store
            .world(&persist::WorldId("server-7".into()))
            .expect("read")
            .is_some()
    );
}

/// FATE-47's numbers: an edit is 16 B; a snapshot of typical terrain
/// averages 12 KB or less; 1,000 edits are 64 KB or less of log; a chunk
/// loads from a snapshot plus 256 edits in 3 ms or less.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_budgets_hold() {
    let g = Generator::new(SEED);
    let mut sizes = Vec::new();
    let w = WorldData::new(SEED, Box::new(Generator::new(SEED)));
    for c in region() {
        let chunk = w.build(c);
        sizes.push(fate_world::serial::encode(c, &chunk).len());
    }
    let mean = sizes.iter().sum::<usize>() as f64 / sizes.len() as f64;
    // A 1,000-edit log on disk.
    let dir = std::env::temp_dir().join(format!("fate-persist-budget-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut file = FileWorldStore::new(&dir);
    let id = file
        .create_world(
            SEED,
            GEN_VERSION,
            WorldKind::PlayerWorld,
            WorldProfile::Mission,
        )
        .expect("create");
    let recs: Vec<EditRecord> = session(1000)
        .iter()
        .map(|e| EditRecord::from_edit(e, I64Vec3::ZERO).expect("fits"))
        .collect();
    file.append_edits(&id, I64Vec3::ZERO, 0, &recs)
        .expect("append");
    let log = std::fs::read_dir(dir.join(&id.0))
        .expect("dir")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".log"))
        .map(|e| e.metadata().expect("meta").len())
        .sum::<u64>();
    let _ = std::fs::remove_dir_all(&dir);
    // Load: decode a snapshot, then replay 256 edits.
    let c = ChunkCoord::new(0, (g.column(8.0, 8.0).height / 16.0).floor() as i64, 0);
    let bytes = fate_world::serial::encode(c, &w.build(c));
    let ground = g.column(8.0, 8.0).height;
    // 256 shovel digs (the common edit), and the session's mix (fills,
    // paint, smoothing, boxes) as a worst case.
    let mut r = Lcg(5);
    let digs: Vec<Edit> = (0..256)
        .map(|_| {
            Edit::shovel(WorldPos::new(
                I64Vec3::ZERO,
                Vec3::new(r.next() * 16.0, ground, r.next() * 16.0),
            ))
        })
        .collect();
    let mixed: Vec<Edit> = session(256)
        .into_iter()
        .map(|mut e| {
            e.pos = WorldPos::new(
                I64Vec3::ZERO,
                Vec3::new(e.pos.local.x % 16.0, ground, e.pos.local.z % 16.0),
            );
            e
        })
        .collect();
    let time = |edits: &[Edit]| {
        let mut best = f64::MAX;
        for _ in 0..5 {
            let t0 = Instant::now();
            let (_, mut chunk) = fate_world::serial::decode(&bytes).expect("decode");
            for e in edits {
                fate_world::world_data::apply_to_chunk(&mut chunk, c, e);
            }
            best = best.min(t0.elapsed().as_secs_f64() * 1e3);
        }
        best
    };
    let (best, worst) = (time(&digs), time(&mixed));
    eprintln!(
        "budgets: record {RECORD_BYTES} B; snapshots mean {:.0} B over {} chunks (max {} B); 1,000-edit log {log} B; snapshot + 256 digs loads in {best:.2} ms (the session's mix {worst:.2} ms)",
        mean,
        sizes.len(),
        sizes.iter().max().expect("chunks")
    );
    assert!(mean <= 12_000.0, "snapshots average {mean} B");
    assert!(log <= 64_000, "1,000 edits take {log} B");
    assert!(best <= 3.0, "loading takes {best} ms");
}

/// FATE-128: a world records which terrain its seed makes, in memory and on
/// disk, and a header saved before profiles were recorded reads as a
/// mission world.
#[test]
fn a_world_keeps_its_profile_and_older_saves_are_missions() {
    use fate_world::ChunkSource;
    let dir = std::env::temp_dir().join(format!("fate-persist-profile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut mem = MemoryWorldStore::default();
    let mut file = FileWorldStore::new(&dir);
    for (name, store) in [
        ("memory", &mut mem as &mut dyn WorldStore),
        ("file", &mut file),
    ] {
        for profile in [WorldProfile::Mission, WorldProfile::OpenWorld] {
            let id = store
                .create_world(SEED, GEN_VERSION, WorldKind::PlayerWorld, profile)
                .expect("create");
            let meta = store.world(&id).expect("read").expect("exists");
            assert_eq!(meta.profile, profile, "{name}");
            let g = meta.generator();
            assert_eq!(g.profile(), profile, "{name}");
            assert_eq!(g.is_open_world(), profile == WorldProfile::OpenWorld);
        }
    }
    let old = "(id: (\"local-1\"), seed: 7, gen_version: 2, kind: PlayerWorld)";
    let meta: persist::WorldMeta = ron::from_str(old).expect("an older header");
    assert_eq!(meta.profile, WorldProfile::Mission);
    assert!(!meta.generator().is_open_world());
    let _ = std::fs::remove_dir_all(&dir);
}
