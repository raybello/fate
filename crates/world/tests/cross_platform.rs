//! Terrain results that must be bit-identical on native and wasm32 (FATE-26).
//! CI runs this file natively (`cargo test`) and in Node through
//! wasm-bindgen-test (`cargo test -p fate-world --target wasm32-unknown-unknown
//! --test cross_platform`).

use fate_core::{Vec3, WorldPos};
use fate_world::source::TestTerrain;
use fate_world::voxel::I64Vec3;
use fate_world::{ChunkCoord, Edit, EditOp, Material, WorldData, serial};

#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test as test;

/// Hash of the 64-chunk region (4 × 4 × 4 around the origin) of the test
/// terrain with seed 42, after a dig and a pile. If this changes, saved
/// worlds change with it: say so in the PR.
const REGION_HASH: u64 = 0x6e3c_6f8f_118f_f79b;

/// Hash of the encoded save record of the region's first surface chunk.
const SAVE_HASH: u64 = 0x7973_247d_4a3b_716d;

fn region() -> WorldData {
    let mut w = WorldData::new(42, Box::new(TestTerrain::new(42)));
    for z in -2..2 {
        for y in -2..2 {
            for x in -2..2 {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
    let at = |x: f32, y: f32, z: f32| WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z));
    w.apply(&Edit::sphere(
        at(0.3, 1.0, -0.7),
        2.0,
        EditOp::Remove,
        Material::Air,
    ));
    w.apply(&Edit::sphere(
        at(9.0, 3.0, 4.0),
        1.5,
        EditOp::Add,
        Material::Rock,
    ));
    w
}

#[test]
fn region_hash_is_stable() {
    let w = region();
    assert_eq!(w.loaded(), 64);
    assert_eq!(w.hash(), REGION_HASH, "got {:#018x}", w.hash());
}

#[test]
fn saves_are_byte_identical() {
    let w = region();
    let (c, chunk) = w
        .chunks()
        .find(|(_, c)| !c.is_uniform())
        .expect("a surface chunk");
    let bytes = serial::encode(*c, chunk);
    assert_eq!(serial::decode(&bytes).expect("decodes").1, *chunk);
    assert_eq!(
        fate_core::hash::state_hash(&bytes),
        SAVE_HASH,
        "got {:#018x}",
        fate_core::hash::state_hash(&bytes)
    );
}

/// Golden chunk hashes of the procedural world (FATE-28): a 4 × 4 × 4 block
/// of chunks around spawn for three seeds. Any change to the generator or to
/// `data/worldgen.ron` changes these; say so in the PR.
const WORLDGEN_HASHES: [(u64, u64); 3] = [
    (1, 0xa89c_1c25_f5d3_3f1e),
    (2, 0xf315_6781_54c8_b8f1),
    (3, 0xc480_cc47_8249_37e4),
];

fn worldgen_region(seed: u64) -> u64 {
    use fate_world::ChunkSource;
    let g = fate_world::worldgen::Generator::new(seed);
    // The layer of the town ground and the ones around it.
    let (lo, _) = g.surface_layers(0, 0, 0);
    let mut h = fate_core::hash::StateHasher::new();
    for z in -2..2 {
        for y in lo - 1..lo + 3 {
            for x in -2..2 {
                h.u64(g.chunk(ChunkCoord::new(x, y, z)).hash());
            }
        }
    }
    h.finish()
}

#[test]
fn worldgen_chunk_hashes_are_golden() {
    let got: Vec<(u64, u64)> = WORLDGEN_HASHES
        .iter()
        .map(|(s, _)| (*s, worldgen_region(*s)))
        .collect();
    assert_eq!(got, WORLDGEN_HASHES, "got {got:#018x?}");
}
