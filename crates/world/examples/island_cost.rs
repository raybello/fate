//! FATE-133: what island detection costs after a Remove. It runs after every
//! Remove in play, so a dig in open ground must stay cheap: the fill stops a
//! component as soon as it reaches the search region's edge.
//!
//! `cargo run --release -p fate-world --example island_cost`

use std::time::Instant;

use fate_core::math::I64Vec3;
use fate_core::{Vec3, WorldPos};
use fate_world::edit::{Brush, Edit, EditOp};
use fate_world::source::FlatSource;
use fate_world::{ChunkCoord, Material, WorldData};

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
            for y in -2..2 {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
    w
}

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z))
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    println!("| Remove | Islands found | Detection, median of 9 (ms) |");
    println!("| --- | --- | --- |");
    for r in [1.0f32, 2.0, 4.0, 8.0, 12.0] {
        let mut ms = Vec::new();
        let mut found = 0;
        for _ in 0..9 {
            let mut w = world();
            let e = Edit::sphere(at(3.0, GROUND, 3.0), r, EditOp::Remove, Material::Air);
            w.apply(&e);
            let t0 = Instant::now();
            found = w.detached_islands(&e).len();
            ms.push(t0.elapsed().as_secs_f64() * 1e3);
        }
        println!(
            "| sphere r = {r} m in open ground | {found} | {:.3} |",
            median(ms)
        );
    }
    // A bridge cut that frees the deck.
    let mut ms = Vec::new();
    let mut found = 0;
    for _ in 0..9 {
        let mut w = world();
        let add = |w: &mut WorldData, c: Vec3, half: Vec3, m: Material| {
            w.apply(&Edit {
                brush: Brush::Box,
                size: half,
                ..Edit::sphere(WorldPos::new(I64Vec3::ZERO, c), 1.0, EditOp::Add, m)
            });
        };
        for x in [-7.0f32, 7.0] {
            add(
                &mut w,
                Vec3::new(x, GROUND + 1.5, 0.0),
                Vec3::new(1.0, 1.5, 1.2),
                Material::Rock,
            );
        }
        add(
            &mut w,
            Vec3::new(0.0, GROUND + 3.5, 0.0),
            Vec3::new(8.0, 0.5, 1.2),
            Material::Concrete,
        );
        let a = Edit::sphere(
            at(-4.0, GROUND + 3.5, 0.0),
            2.0,
            EditOp::Remove,
            Material::Air,
        );
        w.apply(&a);
        let _ = w.detached_islands(&a);
        let b = Edit::sphere(
            at(4.0, GROUND + 3.5, 0.0),
            2.0,
            EditOp::Remove,
            Material::Air,
        );
        w.apply(&b);
        let t0 = Instant::now();
        found = w.detached_islands(&b).len();
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "| second cut through a 16 m bridge deck | {found} | {:.3} |",
        median(ms)
    );
}
