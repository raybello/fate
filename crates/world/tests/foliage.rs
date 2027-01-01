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
    let (a, b) = (
        cell_of(p, x - half, z - half),
        cell_of(p, x + half, z + half),
    );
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
        // Roadside props follow their own rules (tests/roadside.rs).
        if matches!(s.kind, FoliageKind::Prop | FoliageKind::Litter) {
            continue;
        }
        let at = abs(f.pos);
        let col = g.column(at.x, at.z);
        assert!(s.biomes.contains(&col.biome), "{} in {:?}", s.id, col.biome);
        assert!(col.water.is_none() && col.height > g.params().sea_level_m);
        assert!(
            (at.y - (col.height - s.sink_m * f.scale)).abs() < 1e-4,
            "{} on the ground (sunk {} m)",
            s.id,
            s.sink_m
        );
        if let Some(h) = roads.nearest(Vec2::new(at.x, at.z)) {
            assert!(
                h.dist >= s.road_clear_m,
                "{} {} m from a road",
                s.id,
                h.dist
            );
        }
        assert!(f.scale >= s.scale.0 && f.scale <= s.scale.1);
        kinds[match s.kind {
            FoliageKind::Tree => 0,
            FoliageKind::Rock => 1,
            FoliageKind::Bush => 2,
            FoliageKind::Prop | FoliageKind::Litter => unreachable!(),
        }] += 1;
    }
    assert!(
        kinds.iter().all(|k| *k > 0),
        "trees, rocks, bushes: {kinds:?}"
    );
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
    assert!(
        var > mean * 3.0,
        "mean {mean}, variance {var}: no woods or clearings"
    );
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
    let beside = Edit::sphere(
        pos(at.x + 3.0, at.y, at.z),
        1.0,
        EditOp::Remove,
        Material::Air,
    );
    let under = Edit::sphere(pos(at.x, at.y, at.z), 1.5, EditOp::Remove, Material::Air);
    let fill = Edit::sphere(pos(at.x, at.y, at.z), 1.5, EditOp::Add, Material::Dirt);
    assert!(!f.removed_by(&beside, p.root_m));
    assert!(f.removed_by(&under, p.root_m));
    assert!(!f.removed_by(&fill, p.root_m));
}

#[test]
fn variants_keep_to_their_own_areas() {
    // Two variants in one group share the plains in broad areas: here the
    // birch and a copy of it as a second band. Over 4 km, most 512 m blocks
    // with either are mostly one of them, and both grow somewhere.
    let g = Generator::open_world(26);
    let mut p = FoliageParams::builtin().clone();
    let birch = p
        .species
        .iter()
        .position(|s| s.id == "tree_birch")
        .expect("birch");
    let mut other = p.species[birch].clone();
    other.id = "tree_birch_b".into();
    p.species[birch].group = Some(("plains_broadleaf".into(), 0, 2));
    other.group = Some(("plains_broadleaf".into(), 1, 2));
    p.species.push(other);
    let (a, b) = (birch as u16, (p.species.len() - 1) as u16);
    let (mut pure, mut mixed, mut seen) = (0, 0, [0usize; 2]);
    for bz in -4..4 {
        for bx in -4..4 {
            let (mut na, mut nb) = (0usize, 0usize);
            for cz in bz * 16..bz * 16 + 16 {
                for cx in bx * 16..bx * 16 + 16 {
                    for f in scatter_cell(&g, &p, (cx, cz)) {
                        na += usize::from(f.species == a);
                        nb += usize::from(f.species == b);
                    }
                }
            }
            seen[0] += na;
            seen[1] += nb;
            if na + nb >= 20 {
                if na.max(nb) * 4 >= (na + nb) * 3 {
                    pure += 1;
                } else {
                    mixed += 1;
                }
            }
        }
    }
    assert!(seen[0] > 0 && seen[1] > 0, "both variants grow: {seen:?}");
    assert!(
        pure > mixed,
        "{pure} blocks mostly one variant, {mixed} mixed"
    );
}

#[test]
fn grass_grows_on_grass_and_keeps_off_roads() {
    use fate_world::foliage::grass_cell;
    let p = FoliageParams::builtin();
    assert!(grass_cell(&Generator::new(1), &p.grass, (3, 3), &[]).is_empty());
    let g = Generator::open_world(26);
    let roads = g.roads().expect("roads");
    let mut n = 0;
    for cz in -20..-10 {
        for cx in -5..5 {
            for t in grass_cell(&g, &p.grass, (cx, cz), &[]) {
                let col = g.column(t.pos.x, t.pos.z);
                assert!(matches!(col.surface, Material::Grass | Material::Dirt));
                if let Some(h) = roads.nearest(Vec2::new(t.pos.x, t.pos.z)) {
                    assert!(h.dist >= p.grass.road_clear_m);
                }
                n += 1;
            }
        }
    }
    assert!(n > 1000, "only {n} tufts");
    // A dig takes the tufts it reaches.
    let cell = (0, -15);
    let all = grass_cell(&g, &p.grass, cell, &[]);
    let t = all[all.len() / 2];
    let dig = Edit::sphere(
        WorldPos::new(I64Vec3::ZERO, t.pos),
        1.5,
        EditOp::Remove,
        Material::Air,
    );
    let left = grass_cell(&g, &p.grass, cell, &[dig]);
    assert!(left.len() < all.len() && !left.contains(&t));
}

/// Ground cover (FATE-128 world dressing): cliff faces stand only on steep
/// ground and face downhill, and boulders gather small rocks round them.
#[test]
fn cliffs_face_downhill_and_boulders_gather_rocks() {
    let g = Generator::open_world(26);
    let p = FoliageParams::builtin();
    let id = |f: &fate_world::foliage::FoliageInstance| p.species[f.species as usize].id.as_str();
    let mut cliffs = 0;
    let mut small = 0;
    for (cx, cz) in (-40..40).flat_map(|x| (-40..40).map(move |z| (x, z))) {
        let list = scatter_cell(&g, p, (cx, cz));
        for (i, f) in list.iter().enumerate() {
            let at = abs(f.pos);
            if id(f) == "rock_cliff_a" {
                cliffs += 1;
                let s = &p.species[f.species as usize];
                let h = |x: f32, z: f32| g.column(x, z).height;
                let (sx, sz) = (
                    (h(at.x + 1.0, at.z) - h(at.x - 1.0, at.z)) * 0.5,
                    (h(at.x, at.z + 1.0) - h(at.x, at.z - 1.0)) * 0.5,
                );
                assert!((sx * sx + sz * sz).sqrt() >= s.min_slope - 1e-4);
                // +Z after the turn, against downhill.
                let face = Vec2::new(libm::sinf(f.yaw), libm::cosf(f.yaw));
                let down = Vec2::new(-sx, -sz).normalize();
                assert!(
                    face.dot(down) > 0.9,
                    "a cliff facing {face:?}, downhill {down:?}"
                );
            }
            if id(f).starts_with("rock_small") {
                small += 1;
                // Right after its parent boulder or after a sibling.
                let parent = list[..i]
                    .iter()
                    .rev()
                    .find(|q| !id(q).starts_with("rock_small"))
                    .expect("a parent");
                assert_eq!(p.species[parent.species as usize].kind, FoliageKind::Rock);
                let q = abs(parent.pos);
                let d = Vec2::new(q.x - at.x, q.z - at.z).length();
                assert!(d <= 3.5 * 1.6 + 0.01, "{} {d} m from its parent", id(f));
            }
        }
    }
    assert!(cliffs > 0, "no cliffs");
    assert!(small > 0, "no small rocks round boulders");
}
