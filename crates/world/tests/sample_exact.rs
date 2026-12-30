//! FATE-128: simulation terrain queries read the authoritative field (LOD 0,
//! the generator plus every edit), whatever residency has loaded. A server,
//! each of its clients and each view load different chunks, so a query that
//! read "the finest loaded chunk" could answer differently on each.

use fate_core::{Vec3, WorldPos};
use fate_world::voxel::{ChunkCoord, I64Vec3};
use fate_world::worldgen::Generator;
use fate_world::{ChunkSource, Edit, EditOp, Material, Residency, ResidencyConfig, WorldData};

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z))
}

/// Points on and around the ground, near spawn and 300 to 900 m out.
fn probes(g: &Generator) -> Vec<WorldPos> {
    let mut out = Vec::new();
    for (x, z) in [
        (3.0, 5.0),
        (310.0, -40.0),
        (-480.0, 260.0),
        (720.0, 690.0),
        (-90.0, -905.0),
    ] {
        let h = g.column(x, z).height;
        for dy in [-1.5, -0.3, 0.0, 0.4, 2.0] {
            out.push(at(x, h + dy, z));
        }
    }
    out
}

/// Three worlds with different residency: nothing loaded, the game's rings
/// around spawn (so far probes sit in LOD 1 and 2 chunks), and every probe's
/// LOD 0 chunk loaded.
fn worlds(seed: u64) -> (Generator, [WorldData; 3]) {
    let g = Generator::new(seed);
    let empty = WorldData::new(seed, Box::new(g.clone()));
    let mut ringed = WorldData::new(seed, Box::new(g.clone()));
    let mut r = Residency::new(ResidencyConfig {
        loads_per_update: usize::MAX,
        ..Default::default()
    });
    r.update(&mut ringed, g.spawn());
    let mut fine = WorldData::new(seed, Box::new(g.clone()));
    for p in probes(&g) {
        fine.load(ChunkCoord::containing(p.chunk, 0));
    }
    (g, [empty, ringed, fine])
}

#[test]
fn exact_samples_do_not_depend_on_residency() {
    let (g, [empty, ringed, fine]) = worlds(1);
    let mut coarse_differs = false;
    for p in probes(&g) {
        let want = fine.sample(p);
        assert_eq!(empty.sample_exact(p), want, "{p:?}");
        assert_eq!(ringed.sample_exact(p), want, "{p:?}");
        assert_eq!(fine.sample_exact(p), want, "{p:?}");
        // What the old query read can differ: the finest loaded chunk.
        coarse_differs |= ringed.sample(p) != want;
    }
    assert!(
        coarse_differs,
        "the far probes read coarser chunks with sample()"
    );
}

#[test]
fn exact_samples_follow_edits_everywhere() {
    let (g, [mut empty, mut ringed, mut fine]) = worlds(2);
    // Prime the exact cache, then dig at a far probe: the cache must not
    // keep the ground from before the dig.
    let ps = probes(&g);
    for p in &ps {
        let _ = empty.sample_exact(*p);
        let _ = ringed.sample_exact(*p);
    }
    let far = ps[15];
    let dig = Edit::sphere(far, 2.5, EditOp::Remove, Material::Air);
    for w in [&mut empty, &mut ringed, &mut fine] {
        w.apply(&dig);
    }
    for p in &ps {
        let want = fine.sample(*p);
        assert_eq!(empty.sample_exact(*p), want, "{p:?}");
        assert_eq!(ringed.sample_exact(*p), want, "{p:?}");
    }
    // The dig took the ground away there.
    assert!(empty.sample_exact(far).0 > 0.0);
    // Generation is the same for the chunk either way.
    let c = ChunkCoord::containing(far.chunk, 0);
    assert_eq!(g.chunk(c).hash(), Generator::new(2).chunk(c).hash());
}
