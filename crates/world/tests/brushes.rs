//! FATE-133 brushes: the cone and the tool stroke have exact signed
//! distances; CSG on the stored field matches the analytic result to one
//! quantisation step (voxel-exact digging); tool strength against material
//! hardness; and the new brushes and strength survive the 16-byte record.
//!
//! `cargo test -p fate-world --test brushes`.

use fate_core::math::I64Vec3;
use fate_core::{Quat, Vec3, WorldPos};
use fate_world::persist::EditRecord;
use fate_world::source::FlatSource;
use fate_world::world_data::apply_to_chunk;
use fate_world::{Brush, Chunk, ChunkCoord, Edit, EditOp, Material, WorldData};

const VOXEL: f32 = 0.5;
/// One quantisation step of the stored field, metres.
const STEP: f32 = VOXEL * 2.0 / 127.0;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z))
}

#[test]
fn editing_a_shared_chunk_leaves_other_coordinates_intact() {
    let source = FlatSource {
        height: 8.0,
        material: Material::Dirt,
    };
    let mut world = WorldData::new(1, Box::new(source)).share_identical_chunks();
    let first = ChunkCoord::new(0, 0, 0);
    let second = ChunkCoord::new(1, 0, 0);
    world.load(first);
    world.load(second);
    let before = world.chunk(second).unwrap().hash();
    assert!(std::ptr::eq(
        world.chunk(first).unwrap(),
        world.chunk(second).unwrap()
    ));

    world.apply(&Edit::sphere(
        at(8.0, 8.0, 8.0),
        1.0,
        EditOp::Remove,
        Material::Air,
    ));

    assert_ne!(world.chunk(first).unwrap().hash(), before);
    assert_eq!(world.chunk(second).unwrap().hash(), before);
    assert_eq!(world.chunk(second).unwrap().version, 0);
}

#[test]
fn the_cone_and_the_stroke_have_exact_distances() {
    // Apex at the origin, base radius 1 at height 2.
    let c = Edit::cone(
        at(0.0, 0.0, 0.0),
        Quat::IDENTITY,
        1.0,
        2.0,
        EditOp::Remove,
        Material::Air,
    );
    assert!((c.brush_distance(Vec3::new(0.0, 2.5, 0.0)) - 0.5).abs() < 1e-5);
    assert!((c.brush_distance(Vec3::new(0.0, -1.0, 0.0)) - 1.0).abs() < 1e-5);
    assert!(c.brush_distance(Vec3::new(0.0, 1.0, 0.0)) < 0.0);
    // On the slant: the side line from (0,0) to (1,2); a point 0.3 m out
    // from its middle along the outward normal (2,−1)/√5.
    let n = Vec3::new(2.0, -1.0, 0.0).normalize();
    let mid = Vec3::new(0.5, 1.0, 0.0);
    assert!((c.brush_distance(mid + n * 0.3) - 0.3).abs() < 1e-5);
    assert!((c.brush_distance(mid - n * 0.1) + 0.1).abs() < 1e-5);
    // A stroke from the origin 2 m along +x, radius 0.5.
    let s = Edit::stroke(
        at(0.0, 0.0, 0.0),
        at(2.0, 0.0, 0.0),
        0.5,
        EditOp::Remove,
        Material::Air,
    );
    assert!((s.brush_distance(Vec3::new(1.0, 1.0, 0.0)) - 0.5).abs() < 1e-5);
    assert!((s.brush_distance(Vec3::new(3.0, 0.0, 0.0)) - 0.5).abs() < 1e-5);
    assert!((s.brush_distance(Vec3::new(-1.0, 0.0, 0.0)) - 0.5).abs() < 1e-5);
    assert!((s.brush_distance(Vec3::new(1.0, 0.0, 0.0)) + 0.5).abs() < 1e-5);
    // The bounds cover the shape and the volume is the shape's.
    assert!(s.half_extent().x >= 2.5 && c.half_extent().x >= 5f32.sqrt());
    assert!((c.volume() - std::f32::consts::PI * 2.0 / 3.0).abs() < 1e-5);
}

/// Flat ground at y = 8 m in the LOD 0 chunk at the origin, dirt over rock
/// below y = 6 m.
fn ground() -> Chunk {
    Chunk::from_fn(ChunkCoord::new(0, 0, 0), |p| {
        (
            p.y - 8.0,
            if p.y < 6.0 {
                Material::Rock
            } else {
                Material::Dirt
            },
        )
    })
}

#[test]
fn digging_follows_the_analytic_brush_to_one_quantisation_step() {
    for e in [
        Edit::stroke(
            at(4.0, 8.2, 8.0),
            at(11.0, 7.1, 9.5),
            1.3,
            EditOp::Remove,
            Material::Air,
        ),
        Edit::cone(
            at(8.0, 5.0, 8.0),
            Quat::IDENTITY,
            3.0,
            4.5,
            EditOp::Remove,
            Material::Air,
        ),
        Edit::cone(
            at(8.0, 11.0, 8.0),
            Quat::from_rotation_x(std::f32::consts::PI),
            1.2,
            4.0,
            EditOp::Remove,
            Material::Air,
        ),
    ] {
        let mut c = ground();
        assert!(apply_to_chunk(&mut c, ChunkCoord::new(0, 0, 0), &e));
        let (mut checked, mut worst) = (0, 0f32);
        for z in 0..33 {
            for y in 0..33 {
                for x in 0..33 {
                    let p = Vec3::new(x as f32, y as f32, z as f32) * VOXEL;
                    let want = (p.y - 8.0).max(-e.brush_distance(p - e.pos.local));
                    // The stored band is ±2 cells; compare inside it.
                    if want.abs() >= 2.0 * VOXEL - STEP {
                        continue;
                    }
                    let got = c.distance(fate_world::voxel::index(x, y, z), VOXEL);
                    worst = worst.max((got - want).abs());
                    checked += 1;
                }
            }
        }
        assert!(
            checked > 500,
            "{:?}: only {checked} samples in the band",
            e.brush
        );
        assert!(
            worst <= STEP * 0.51,
            "{:?}: worst {worst} m, one step is {STEP} m",
            e.brush
        );
    }
}

#[test]
fn a_light_tool_scrapes_soil_off_rock() {
    // A stroke through the dirt (above 6 m) and into the rock below it.
    let deep = Edit::stroke(
        at(4.0, 6.0, 8.0),
        at(12.0, 6.0, 8.0),
        1.5,
        EditOp::Remove,
        Material::Air,
    );
    let mut full = ground();
    let mut light = ground();
    apply_to_chunk(&mut full, ChunkCoord::new(0, 0, 0), &deep);
    apply_to_chunk(
        &mut light,
        ChunkCoord::new(0, 0, 0),
        &deep.with_strength(100),
    );
    let rock_left = |c: &Chunk| {
        (0..33 * 33 * 33)
            .filter(|&i| c.mat[i] == Material::Rock as u8 && c.distance(i, VOXEL) < 0.0)
            .count()
    };
    let dirt_left = |c: &Chunk| {
        (0..33 * 33 * 33)
            .filter(|&i| c.mat[i] == Material::Dirt as u8 && c.distance(i, VOXEL) < 0.0)
            .count()
    };
    // Full strength takes rock too; strength 100 (dirt 40 < 100 < rock 150)
    // takes the dirt and leaves every rock sample.
    assert!(rock_left(&full) < rock_left(&ground()));
    assert_eq!(rock_left(&light), rock_left(&ground()));
    assert_eq!(dirt_left(&light), dirt_left(&full));
}

#[test]
fn the_new_brushes_and_strength_survive_the_record() {
    let chunk = I64Vec3::ZERO;
    for e in [
        Edit::cone(
            at(3.0, 4.0, 5.0),
            Quat::from_rotation_x(0.5),
            2.0,
            3.0,
            EditOp::Remove,
            Material::Air,
        )
        .with_strength(120),
        Edit::stroke(
            at(1.0, 2.0, 3.0),
            at(4.0, 2.0, 3.0),
            0.75,
            EditOp::Remove,
            Material::Air,
        )
        .with_strength(60),
    ] {
        let back = EditRecord::from_edit(&e, chunk)
            .unwrap()
            .to_edit(chunk)
            .unwrap();
        assert_eq!(back.brush, e.brush);
        assert_eq!(back.strength, e.strength);
        assert!((back.size - e.size).abs().max_element() <= 1.0 / 16.0);
        assert!((back.pos.local - e.pos.local).abs().max_element() <= 1.0 / 64.0);
    }
    // A record from before FATE-133 (brush 2, op 1, strength 255) still reads.
    let old = Edit::sphere(at(1.0, 1.0, 1.0), 1.0, EditOp::Remove, Material::Air);
    let mut b = EditRecord::from_edit(&old, chunk).unwrap();
    assert_eq!(b.0[9] >> 4, 0, "old brushes keep the high bits clear");
    assert_eq!(b.to_edit(chunk).unwrap().strength, 255);
    // An unknown brush id is an error, not a silent blade.
    b.0[9] = (b.0[9] & 0x0f) | (3 << 4);
    assert!(b.to_edit(chunk).is_err());
    let _ = Brush::Stroke;
}
