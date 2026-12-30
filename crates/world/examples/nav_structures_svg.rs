//! Draws structures in the navmesh (FATE-126) as an SVG for the docs: the
//! same ground bare, then with a wall, a ramp onto a platform and a gate,
//! its door shut, then open. Also prints what they cost a tile's build.
//!
//! ```text
//! cargo run --release -p fate-world --example nav_structures_svg -- out.svg
//! ```

use std::fmt::Write as _;
use std::time::Instant;

use fate_core::math::I64Vec3;
use fate_core::{Quat, Vec3, WorldPos};
use fate_world::nav::{self, NavMesh, NavQuery, NavTiles, Obstacle, TileInput, straight_path};
use fate_world::source::FlatSource;
use fate_world::{ChunkCoord, Material, WorldData};

/// Half the drawn square, m, and pixels per metre.
const HALF: f32 = 24.0;
const SCALE: f32 = 7.5;
const DOOR: u64 = 1;

fn cuboid(at: Vec3, half: Vec3, yaw: f32) -> Vec<Vec3> {
    let q = Quat::from_rotation_y(yaw);
    (0..8)
        .map(|k| {
            let s = |b: i32| if k & b == 0 { -1.0 } else { 1.0 };
            at + q * (half * Vec3::new(s(1), s(2), s(4)))
        })
        .collect()
}

/// A wall across the square with a gate in it, a fence and a ramp up to a
/// platform.
fn yard() -> Obstacle {
    let wall = |z: f32, half: f32| cuboid(Vec3::new(0.0, 1.5, z), Vec3::new(0.15, 1.5, half), 0.0);
    let mut ramp = Vec::new();
    for z in [10.0, 15.0] {
        ramp.extend([
            Vec3::new(5.0, 0.0, z),
            Vec3::new(11.0, 0.0, z),
            Vec3::new(11.0, 3.0, z),
        ]);
    }
    Obstacle {
        at: WorldPos::new(I64Vec3::ZERO, Vec3::Y),
        solids: vec![
            wall(-12.0, 10.0),
            wall(9.0, 7.0),
            cuboid(Vec3::new(-11.0, 0.6, 2.0), Vec3::new(6.0, 0.6, 0.05), 0.5),
            ramp,
            cuboid(Vec3::new(14.0, 1.5, 12.5), Vec3::new(3.0, 1.5, 2.5), 0.0),
        ],
        doors: vec![(DOOR, cuboid(Vec3::Y * 1.2, Vec3::new(0.05, 1.2, 2.0), 0.0))],
    }
}

fn px(p: Vec3) -> (f32, f32) {
    ((p.x + HALF) * SCALE, (p.z + HALF) * SCALE)
}

fn points(p: impl Iterator<Item = Vec3>) -> String {
    p.map(|p| {
        let (x, y) = px(p);
        format!("{x:.1},{y:.1} ")
    })
    .collect()
}

/// One panel: the mesh, the structures and the way from west to east.
fn panel(s: &mut String, m: &NavMesh, yard: Option<&Obstacle>, title: &str) {
    let all = Vec3::new(HALF, 50.0, HALF);
    let mut polys = Vec::new();
    m.overlapping(-all, all, |r| polys.push(r));
    for r in polys {
        let c: Vec<Vec3> = m.corners(r).collect();
        let fill = if !m.is_open(r) {
            "#e6a08c"
        } else if c.iter().any(|p| p.y > 1.3) {
            "#a9cdb0"
        } else {
            "#cfe3f1"
        };
        let _ = write!(
            s,
            r##"<polygon points="{}" fill="{fill}" stroke="#5b8bb0" stroke-width="0.7"/>"##,
            points(c.into_iter())
        );
    }
    if let Some(o) = yard {
        for h in &o.solids {
            // Seen from above: the corners in order around their middle.
            let mid = h.iter().sum::<Vec3>() / h.len() as f32;
            let mut h = h.clone();
            h.sort_by(|a, b| {
                let turn = |p: &Vec3| libm::atan2f(p.z - mid.z, p.x - mid.x);
                turn(a).total_cmp(&turn(b))
            });
            let _ = write!(
                s,
                r##"<polygon points="{}" fill="#444" fill-opacity="0.35" stroke="#222" stroke-width="1"/>"##,
                points(h.into_iter())
            );
        }
    }
    let on = |x: f32, z: f32| {
        m.nearest(Vec3::new(x, 1.0, z), Vec3::splat(1.0))
            .expect("ground")
    };
    let (a, b) = (on(-18.0, -2.0), on(18.0, -2.0));
    let path = NavQuery::new()
        .find_path(m, a, b, 4096)
        .expect("fresh polygons");
    let mut way = Vec::new();
    straight_path(m, a.pos, b.pos, &path.polys, 64, &mut way);
    let line = std::iter::once(a.pos).chain(way.iter().map(|p| p.pos));
    let _ = write!(
        s,
        r##"<polyline points="{}" fill="none" stroke="#c0392b" stroke-width="2.5"/>"##,
        points(line)
    );
    for p in [a.pos, b.pos] {
        let (x, y) = px(p);
        let _ = write!(s, r##"<circle cx="{x}" cy="{y}" r="4.5" fill="#c0392b"/>"##);
    }
    let _ = write!(
        s,
        r##"<text x="4" y="{}">{title}</text>"##,
        HALF * 2.0 * SCALE + 18.0
    );
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "yard.svg".into());
    let mut w = WorldData::new(
        1,
        Box::new(FlatSource {
            height: 1.0,
            material: Material::Dirt,
        }),
    );
    for (x, z) in (-3..3).flat_map(|x| (-3..3).map(move |z| (x, z))) {
        for y in -1..=0 {
            w.load(ChunkCoord::new(x, y, z));
        }
    }
    let me = [WorldPos::new(I64Vec3::ZERO, Vec3::Y)];
    let mut n = NavTiles::new(*nav::config());
    n.prime(&w, &me);
    let side = 2.0 * HALF * SCALE;
    let (wide, high) = (side * 3.0 + 40.0, side + 28.0);
    let mut s = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {wide} {high}" font-family="sans-serif" font-size="14"><rect width="{wide}" height="{high}" fill="#fff"/>"##
    );
    let yard = yard();
    for (k, title) in ["Open ground", "Built up, the door shut", "The door open"]
        .into_iter()
        .enumerate()
    {
        if k == 1 {
            n.place(1, yard.clone());
            while n.pending() > 0 {
                n.tick(&w, &me);
            }
        }
        n.set_door(DOOR, k != 1);
        let _ = write!(
            s,
            r##"<svg x="{}" width="{side}" height="{high}"><rect width="{side}" height="{side}" fill="#d9d4cc"/>"##,
            k as f32 * (side + 20.0)
        );
        panel(&mut s, &n.mesh, (k > 0).then_some(&yard), title);
        s += "</svg>";
    }
    s += "</svg>\n";
    std::fs::write(&out, s).expect("write the SVG");

    // The four tiles around the middle, bare and built up.
    let cfg = nav::config();
    for built in [false, true] {
        let mut ms = Vec::new();
        for _ in 0..200 {
            for (x, z) in [(-1, -1), (0, -1), (-1, 0), (0, 0)] {
                let t0 = Instant::now();
                let c = nav::TileCoord::new(x, z);
                let mut i = TileInput::gather(&w, c, cfg).expect("loaded");
                if built {
                    i.add(&yard, cfg);
                }
                std::hint::black_box(nav::build_tile(&i, cfg));
                ms.push(t0.elapsed().as_secs_f64() * 1e3);
            }
        }
        ms.sort_by(f64::total_cmp);
        println!(
            "{}: {:.3} ms per tile, median",
            if built { "built up" } else { "bare" },
            ms[ms.len() / 2]
        );
    }
}
