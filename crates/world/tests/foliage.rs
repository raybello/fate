//! FATE-128: the open world's foliage. It follows its rules (biome, slope,
//! dry land, clear of roads and the route), gathers into woods, and a dig
//! that reaches a plant's base removes it.

use fate_core::{Vec2, Vec3, WorldPos};
use fate_world::foliage::{FoliageKind, FoliageParams, cell_of, scatter_cell};
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::Generator;
use fate_world::{Edit, EditOp, Material};

fn abs(p: WorldPos) -> Vec3 {
    p.chunk.as_vec3() * fate_core::CHUNK_SIZE + p.local
}

/// Every instance in the square of `half` m around `(x, z)`.
fn around(g: &Generator, x: f32, z: f32, half: f32) -> Vec<fate_world::foliage::FoliageInstance> {
    let p = FoliageParams::builtin();
    let (a, b) = (cell_of(p, x - half, z - half), cell_of(p, x + half, z + half));
    let mut out = Vec::new();
    for cz in a.1..=b.1 {
        for cx in a.0..=b.0 {
            out.extend(scatter_cell(g, p, (cx, cz)));
        }
    }
    out
}

#[test]
fn foliage_follows_its_rules() {
    let g = Generator::open_world(26);
    let p = FoliageParams::builtin();
    let roads = g.roads().expect("roads");
    let all = around(&g, 300.0, -600.0, 600.0);
    assert!(all.len() > 500, "only {} instances", all.len());
    let mut kinds = [0usize; 3];
    for f in &all {
        let s = &p.species[f.species as usize];
        let at = abs(f.pos);
        let col = g.column(at.x, at.z);
        assert!(s.biomes.contains(&col.biome), "{} in {:?}", s.id, col.biome);
        assert!(col.water.is_none() && col.height > g.params().sea_level_m);
        assert_eq!(at.y, col.height, "on the ground");
        if let Some(h) = roads.nearest(Vec2::new(at.x, at.z)) {
            assert!(h.dist >= s.road_clear_m, "{} {} m from a road", s.id, h.dist);
        }
        assert!(f.scale >= s.scale.0 && f.scale <= s.scale.1);
        kinds[match s.kind {
            FoliageKind::Tree => 0,
            FoliageKind::Rock => 1,
            FoliageKind::Bush => 2,
        }] += 1;
    }
    assert!(kinds.iter().all(|k| *k > 0), "trees, rocks, bushes: {kinds:?}");
}

#[test]
fn trees_gather_into_woods() {
    // Tree counts per 128 m block, over 3.8 km, vary far more than an even
    // spread (where the variance would be about the mean) would give.
    let g = Generator::open_world(26);
    let p = FoliageParams::builtin();
    let mut counts = Vec::new();
    for bz in -15..15 {
        for bx in -15..15 {
            let mut n = 0;
            for cz in bz * 4..bz * 4 + 4 {
                for cx in bx * 4..bx * 4 + 4 {
                    n += scatter_cell(&g, p, (cx, cz))
                        .iter()
                        .filter(|f| p.species[f.species as usize].kind == FoliageKind::Tree)
                        .count();
                }
            }
            counts.push(n as f32);
        }
    }
    let mean = counts.iter().sum::<f32>() / counts.len() as f32;
    let var = counts.iter().map(|c| (c - mean) * (c - mean)).sum::<f32>() / counts.len() as f32;
    assert!(mean > 3.0, "too few trees: {mean} a block");
    assert!(var > mean * 3.0, "mean {mean}, variance {var}: no woods or clearings");
}

#[test]
fn a_dig_removes_the_plants_it_reaches() {
    let g = Generator::open_world(26);
    let p = FoliageParams::builtin();
    let f = around(&g, 300.0, -600.0, 300.0)
        .into_iter()
        .find(|f| p.species[f.species as usize].kind == FoliageKind::Tree)
        .expect("a tree");
    let at = abs(f.pos);
    let pos = |x: f32, y: f32, z: f32| WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z));
    // A shovel beside it does not; a crater at its foot does; filling does not.
    let beside = Edit::sphere(pos(at.x + 3.0, at.y, at.z), 1.0, EditOp::Remove, Material::Air);
    let under = Edit::sphere(pos(at.x, at.y, at.z), 1.5, EditOp::Remove, Material::Air);
    let fill = Edit::sphere(pos(at.x, at.y, at.z), 1.5, EditOp::Add, Material::Dirt);
    assert!(!f.removed_by(&beside, p.root_m));
    assert!(f.removed_by(&under, p.root_m));
    assert!(!f.removed_by(&fill, p.root_m));
}
