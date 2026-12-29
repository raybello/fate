//! Draws a path query (FATE-126) as an SVG for the docs: the polygons of a
//! 96 m square with steep pits, the corridor A* found and the string pulled
//! through it.
//!
//! ```text
//! cargo run --release -p fate-world --example nav_path_svg -- out.svg
//! ```

use std::fmt::Write as _;

use fate_core::Vec3;
use fate_world::nav::{self, NavMesh, NavQuery, PolyRef, TileCoord, TileInput, straight_path};
use fate_world::voxel::quantise;

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "path.svg".into());
    // Pits and a long wall on flat ground.
    let pits: Vec<(f32, f32, f32)> = (0..34)
        .map(|k| {
            let f = |a: i32| ((k * a + 11) % 89) as f32 - 44.0;
            (f(37), f(53), 2.5 + (k % 4) as f32)
        })
        .collect();
    let ground = |p: Vec3| {
        let wall = (p.x + p.z * 0.4).abs().max((p.z - 6.0).abs() - 26.0) - 1.0;
        let pit = pits
            .iter()
            .map(|&(x, z, r)| ((p.x - x).powi(2) + (p.z - z).powi(2)).sqrt() - r)
            .fold(f32::MAX, f32::min);
        (p.y - 1.0).max(-pit).min(wall.max(p.y - 4.0))
    };
    let mut m = NavMesh::new();
    for z in -3..3 {
        for x in -3..3 {
            let i = TileInput::from_fn(TileCoord::new(x, z), -1..=0, nav::config(), |x, y, z| {
                quantise(ground(Vec3::new(x as f32, y as f32, z as f32) * 0.5) / 0.5)
            });
            m.insert(nav::build_tile(&i, nav::config()).into());
        }
    }
    let at = |x: f32, z: f32| {
        m.nearest(Vec3::new(x, 1.0, z), Vec3::new(8.0, 1.0, 8.0))
            .expect("on the mesh")
    };
    let (a, b) = (at(-42.0, 8.0), at(42.0, -2.0));
    let mut q = NavQuery::new();
    let path = q.find_path(&m, a, b, 2048).expect("fresh");
    let mut corners = Vec::new();
    straight_path(&m, a.pos, b.pos, &path.polys, 64, &mut corners);
    println!(
        "{} nodes, {} polygons in the corridor, {} corners, complete: {}",
        q.visited(),
        path.polys.len(),
        corners.len(),
        path.complete
    );

    let px = |p: Vec3| ((p.x + 48.0) * 8.0, (p.z + 48.0) * 8.0);
    let mut s = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 768 796" font-family="sans-serif" font-size="13"><rect width="768" height="796" fill="#fff"/><rect width="768" height="768" fill="#d9d4cc"/>"##,
    );
    let mut all: Vec<PolyRef> = Vec::new();
    m.overlapping(Vec3::splat(-47.9), Vec3::splat(47.9), |r| all.push(r));
    for r in all {
        // The wall's top is a floor too, but not one to draw.
        if m.corners(r).any(|c| c.y > 2.0) {
            continue;
        }
        let pts: Vec<String> = m
            .corners(r)
            .map(|c| format!("{:.1},{:.1}", px(c).0, px(c).1))
            .collect();
        let fill = if path.polys.contains(&r) {
            "#9ecbf2"
        } else {
            "#f4f7f4"
        };
        let _ = write!(
            s,
            r##"<polygon points="{}" fill="{fill}" stroke="#7a8a94" stroke-width="0.8"/>"##,
            pts.join(" ")
        );
    }
    let mut line = vec![a.pos];
    line.extend(corners.iter().map(|c| c.pos));
    let pts: Vec<String> = line
        .iter()
        .map(|c| format!("{:.1},{:.1}", px(*c).0, px(*c).1))
        .collect();
    let _ = write!(
        s,
        r##"<polyline points="{}" fill="none" stroke="#d1495b" stroke-width="3"/>"##,
        pts.join(" ")
    );
    for p in &line {
        let (x, y) = px(*p);
        let _ = write!(
            s,
            r##"<circle cx="{x:.1}" cy="{y:.1}" r="4.5" fill="#d1495b"/>"##
        );
    }
    let _ = write!(
        s,
        r##"<text x="8" y="787" fill="#222">96 × 96 m. Grey: walls, pits and the agent's margin. Blue: the corridor ({} polygons). Red: the pulled string.</text></svg>"##,
        path.polys.len()
    );
    std::fs::write(&out, s).expect("write the SVG");
}
