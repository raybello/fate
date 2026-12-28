//! FATE-133 explosion craters: the radius follows the cube root of the blast
//! energy; a surface crater's collider follows the exact spherical-cap bowl
//! to within one voxel; a buried blast opens a closed cavity under untouched
//! ground; and the rim rises around the bowl.
//!
//! `cargo test -p fate-world --test craters`.

use fate_core::math::I64Vec3;
use fate_core::{IVec3, Vec3, WorldPos};
use fate_sim::{PhysicsWorld, QueryFilter, RapierWorld, StepConfig};
use fate_world::colliders::{ColliderManager, Focus};
use fate_world::edit::crater;
use fate_world::source::FlatSource;
use fate_world::{ChunkCoord, Material, VOXEL, WorldData};

fn world(height: f32) -> WorldData {
    let mut w = WorldData::new(
        1,
        Box::new(FlatSource {
            height,
            material: Material::Dirt,
        }),
    );
    for z in -2..3 {
        for x in -2..3 {
            for y in -1..3 {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
    w
}

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z))
}

/// The energy (kJ) that makes a crater of radius `r` with the data's scale.
fn energy_for(r: f32) -> f32 {
    let k = fate_world::tuning::EditTuning::builtin()
        .craters
        .radius_per_cbrt_kj;
    (r / k).powi(3)
}

#[test]
fn the_radius_follows_the_cube_root_of_the_energy() {
    // 1 kg of TNT is 4,184 kJ: a 1.5 m crater.
    assert!((crater(at(0.0, 0.0, 0.0), 4_184.0, 0.0).radius - 1.5).abs() < 0.01);
    // Eight times the energy, twice the radius.
    let r1 = crater(at(0.0, 0.0, 0.0), 10_000.0, 0.0).radius;
    let r8 = crater(at(0.0, 0.0, 0.0), 80_000.0, 0.0).radius;
    assert!((r8 / r1 - 2.0).abs() < 1e-3);
    // Clamped at both ends.
    assert_eq!(crater(at(0.0, 0.0, 0.0), 0.0, 0.0).radius, 0.5);
    assert_eq!(crater(at(0.0, 0.0, 0.0), 1e12, 0.0).radius, 12.0);
}

fn ground_y(p: &mut RapierWorld, x: f32, z: f32) -> f32 {
    p.raycast(
        Vec3::new(x, 40.0, z),
        Vec3::NEG_Y,
        80.0,
        QueryFilter::default(),
    )
    .expect("ground")
    .point
    .y
}

#[test]
fn a_crater_collider_follows_the_bowl_to_one_voxel() {
    let mut w = world(8.0);
    let c = crater(at(8.0, 8.0, 8.0), energy_for(4.0), 0.0);
    assert!(!c.cavity);
    for e in &c.edits {
        w.apply(e);
    }
    let mut p = RapierWorld::new();
    let mut m = ColliderManager::default();
    m.prime(
        &w,
        IVec3::ZERO,
        &[Focus {
            pos: Vec3::new(8.0, 8.0, 8.0),
            wheel: true,
        }],
        &mut p,
    );
    p.step(&StepConfig::default(), &mut Vec::new());
    // r = 4, h = 2: the bowl is a sphere of radius R = (16 + 4) / 4 = 5
    // centred 3 m above the ground, y = 11 − √(25 − d²) for d ≤ 4.
    // Probe at 22.5°, halfway between two rim mounds.
    let a = 22.5f32.to_radians();
    let dir = Vec3::new(libm::cosf(a), 0.0, libm::sinf(a));
    for d in [0.0f32, 1.0, 2.0, 3.0, 3.5] {
        let want = 11.0 - (25.0 - d * d).sqrt();
        let got = ground_y(&mut p, 8.0 + dir.x * d, 8.0 + dir.z * d);
        assert!(
            (got - want).abs() <= VOXEL,
            "d = {d}: collider {got}, bowl {want}"
        );
    }
    // Well outside the crater and its rim, the ground is untouched.
    assert!((ground_y(&mut p, 8.0 + 7.0, 8.0) - 8.0).abs() < 0.05);
}

#[test]
fn the_rim_rises_around_the_bowl() {
    let mut w = world(8.0);
    for e in &crater(at(8.0, 8.0, 8.0), energy_for(4.0), 0.0).edits {
        w.apply(e);
    }
    // A rim mound of radius 0.6 m sits on the crater edge at angle 0.
    assert!(
        w.sample(at(12.0, 8.3, 8.0)).0 < 0.0,
        "the rim is solid above the old ground"
    );
}

#[test]
fn a_buried_blast_opens_a_cavity_under_untouched_ground() {
    let mut w = world(16.0);
    let c = crater(at(8.0, 9.0, 8.0), energy_for(3.0), 7.0);
    assert!(c.cavity, "7 m down is deeper than the 3 m radius");
    for e in &c.edits {
        w.apply(e);
    }
    assert!(w.sample(at(8.0, 9.0, 8.0)).0 > 0.0, "the cavity is air");
    assert!(
        w.sample(at(8.0, 13.0, 8.0)).0 < 0.0,
        "rock above the cavity"
    );
    let mut p = RapierWorld::new();
    let mut m = ColliderManager::default();
    m.prime(
        &w,
        IVec3::ZERO,
        &[Focus {
            pos: Vec3::new(8.0, 16.0, 8.0),
            wheel: true,
        }],
        &mut p,
    );
    p.step(&StepConfig::default(), &mut Vec::new());
    assert!(
        (ground_y(&mut p, 8.0, 8.0) - 16.0).abs() < 0.05,
        "the surface is untouched"
    );
}
