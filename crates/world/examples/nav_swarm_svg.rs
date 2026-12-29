//! Draws a swarm on the navmesh (FATE-126) as an animated SVG for the docs:
//! two groups of 30 change sides through a 6 m gap and past some pits.
//! Prints how far each group got every second.
//!
//! ```text
//! cargo run --release -p fate-world --example nav_swarm_svg -- out.svg [open]
//! ```
//!
//! `open` leaves out the wall and the pits.

use std::fmt::Write as _;

use fate_core::Vec3;
use fate_world::nav::{self, AgentParams, Crowd, Goal, NavMesh, TileCoord, TileInput};
use fate_world::voxel::quantise;

const PITS: [(f32, f32, f32); 5] = [
    (-14.0, 7.0, 3.0),
    (-11.0, -9.0, 4.0),
    (12.0, 2.0, 3.5),
    (18.0, -12.0, 4.0),
    (16.0, 14.0, 3.0),
];

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "swarm.svg".into());
    let open = std::env::args().nth(2).is_some_and(|a| a == "open");
    let ground = |p: Vec3| {
        if open {
            return p.y - 1.0;
        }
        let wall = (p.x.abs() - 1.0).max(3.0 - p.z.abs()).max(p.y - 4.0);
        let pit = PITS
            .iter()
            .map(|&(x, z, r)| ((p.x - x).powi(2) + (p.z - z).powi(2)).sqrt() - r)
            .fold(f32::MAX, f32::min);
        (p.y - 1.0).max(-pit).min(wall)
    };
    let mut m = NavMesh::new();
    for z in -2..2 {
        for x in -3..3 {
            let i = TileInput::from_fn(TileCoord::new(x, z), -1..=0, nav::config(), |x, y, z| {
                quantise(ground(Vec3::new(x as f32, y as f32, z as f32) * 0.5) / 0.5)
            });
            m.insert(nav::build_tile(&i, nav::config()).into());
        }
    }
    let mut c = Crowd::new(nav::config().crowd);
    let skitter = AgentParams {
        radius_m: 0.6,
        speed_mps: 14.0,
        accel_mps2: 20.0,
    };
    for i in 0..60u32 {
        let side = if i < 30 { -1.0 } else { 1.0 };
        let k = i % 30;
        let p = Vec3::new(
            side * (32.0 + (k / 10) as f32 * 2.0),
            1.0,
            ((k % 10) as f32 - 4.5) * 2.0,
        );
        c.add(&m, i, p, skitter);
        if let Some(a) = c.get_mut(i) {
            a.goal = Goal::Go(Vec3::new(-p.x, 1.0, p.z));
        }
    }
    let ticks = 600;
    let every = 6;
    let mut tracks: Vec<Vec<Vec3>> = vec![Vec::new(); 60];
    for t in 0..=ticks {
        if t % every == 0 {
            for (i, a) in c.agents() {
                tracks[i as usize].push(a.at.pos);
            }
        }
        if t % 60 == 0 {
            let done = c
                .agents()
                .filter(|(_, a)| match a.goal {
                    Goal::Go(to) => a.at.pos.distance(to) < 3.0,
                    _ => false,
                })
                .count();
            let slow = c.agents().filter(|(_, a)| a.vel.length() < 1.0).count();
            println!(
                "{} s: {done} of 60 there, {slow} standing, {} waiting for a path",
                t / 60,
                c.waiting().len()
            );
        }
        c.update(&m, 1.0 / 60.0);
    }
    let px = |p: Vec3| ((p.x + 48.0) * 8.0, (p.z + 32.0) * 8.0);
    let mut s = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 768 540" font-family="sans-serif" font-size="13"><rect width="768" height="540" fill="#fff"/><rect width="768" height="512" fill="#d9d4cc"/>"##,
    );
    let mut all = Vec::new();
    m.overlapping(
        Vec3::new(-47.9, -9.0, -31.9),
        Vec3::new(47.9, 2.0, 31.9),
        |r| all.push(r),
    );
    for r in all {
        let pts: Vec<String> = m
            .corners(r)
            .map(|c| format!("{:.0},{:.0}", px(c).0, px(c).1))
            .collect();
        let _ = write!(
            s,
            r##"<polygon points="{}" fill="#f4f7f4" stroke="#b5c0c7" stroke-width="0.8"/>"##,
            pts.join(" ")
        );
    }
    let dur = ticks as f32 / 60.0;
    for (i, t) in tracks.iter().enumerate() {
        let fill = if i < 30 { "#2a78d6" } else { "#e0782f" };
        let list = |f: &dyn Fn(Vec3) -> f32| {
            t.iter()
                .map(|p| format!("{:.0}", f(*p)))
                .collect::<Vec<_>>()
                .join(";")
        };
        let _ = write!(
            s,
            r##"<circle r="4.8" fill="{fill}"><animate attributeName="cx" dur="{dur}s" repeatCount="indefinite" values="{}"/><animate attributeName="cy" dur="{dur}s" repeatCount="indefinite" values="{}"/></circle>"##,
            list(&|p| px(p).0),
            list(&|p| px(p).1)
        );
    }
    let _ = write!(
        s,
        r##"<text x="8" y="531" fill="#222">Two groups of 30 change sides, 96 × 64 m, real time. Grey: walls, pits and the agent's margin.</text></svg>"##
    );
    std::fs::write(&out, s).expect("write the SVG");
}
