//! FATE-133: what urgent collider swaps cost and how often a crater next to
//! a vehicle needs more than the cap.
//!
//! A pickup's four wheels (track 1.6 m, wheelbase 2.8 m) stand on flat dirt,
//! in the middle of a chunk and on a chunk corner. A sphere crater of radius
//! r is dug 3 m beside them. For each case the table reports the urgent
//! swaps in the edit's tick, the stale chunks next to a wheel beyond the cap
//! (where a wheel meets the old surface for that tick), the tick's collider
//! time, and the ticks until no wheel is near a stale chunk. A second run
//! digs a 0.5 m sphere under the front wheels every tick for 120 ticks.
//!
//! `cargo run --release -p fate-world --example urgent_colliders [--json out.json]`

use fate_core::math::I64Vec3;
use fate_core::{IVec3, Vec3, WorldPos};
use fate_sim::RapierWorld;
use fate_world::colliders::{ColliderManager, Focus};
use fate_world::edit::{Edit, EditOp};
use fate_world::source::FlatSource;
use fate_world::tuning::{ColliderBudget, EditTuning};
use fate_world::{ChunkCoord, Material, WorldData};

fn cap() -> u32 {
    std::env::args()
        .skip_while(|a| a != "--cap")
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(4)
}

fn world(height: f32) -> WorldData {
    let mut w = WorldData::new(
        1,
        Box::new(FlatSource {
            height,
            material: Material::Dirt,
        }),
    );
    for z in -5..5 {
        for x in -5..5 {
            for y in -1..2 {
                w.load(ChunkCoord::new(x, y, z));
            }
        }
    }
    w
}

fn wheels(c: Vec3) -> [Focus; 4] {
    [(-0.8, -1.4), (0.8, -1.4), (-0.8, 1.4), (0.8, 1.4)].map(|(x, z)| Focus {
        pos: c + Vec3::new(x, 0.4, z),
        wheel: true,
    })
}

fn manager() -> ColliderManager {
    ColliderManager::new(ColliderBudget {
        urgent_per_tick: cap(),
        ..EditTuning::builtin().colliders
    })
}

fn main() {
    let json = std::env::args().skip_while(|a| a != "--json").nth(1);
    let mut rows = Vec::new();
    println!(
        "| Placement | Crater r (m) | Urgent swaps | Over the cap | Tick ms | Wheels on the new surface at tick | Exact mesh at tick |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    for (place, centre) in [
        ("mid-chunk", Vec3::new(8.0, 4.0, 8.0)),
        ("chunk corner", Vec3::new(0.2, 4.0, 0.3)),
        // The worst case: the ground on a chunk layer boundary as well, so
        // the chunks above and below the wheels are both within reach.
        ("corner and layer boundary", Vec3::new(0.2, 16.0, 0.3)),
    ] {
        for r in [1.0f32, 2.0, 3.0, 4.0, 6.0, 8.0] {
            let mut w = world(centre.y);
            let mut p = RapierWorld::new();
            let mut m = manager();
            let focus = wheels(centre);
            m.prime(&w, IVec3::ZERO, &focus, &mut p);
            w.apply(&Edit::sphere(
                WorldPos::new(I64Vec3::ZERO, centre + Vec3::new(3.0 + r * 0.5, 0.0, 0.0)),
                r,
                EditOp::Remove,
                Material::Air,
            ));
            let mut t = 1;
            m.update(t, &w, IVec3::ZERO, &focus, &mut p);
            let first = m.history[0];
            let (mut fresh, mut exact) = (None, None);
            while (fresh.is_none() || exact.is_none()) && t < 20 {
                let h = *m.history.last().unwrap();
                if fresh.is_none() && h.stale_under_wheels == 0 && h.urgent_over == 0 {
                    fresh = Some(t);
                }
                if exact.is_none() && h.stale_under_wheels == 0 && h.interim == 0 {
                    exact = Some(t);
                }
                t += 1;
                m.update(t, &w, IVec3::ZERO, &focus, &mut p);
            }
            let (fresh, exact) = (fresh.unwrap_or(t), exact.unwrap_or(t));
            println!(
                "| {place} | {r} | {} | {} | {:.2} | {fresh} | {exact} |",
                first.urgent, first.urgent_over, first.ms
            );
            rows.push(format!(
                "{{\"place\":\"{place}\",\"r\":{r},\"urgent\":{},\"over\":{},\"ms\":{:.3},\"fresh\":{fresh},\"exact\":{exact}}}",
                first.urgent, first.urgent_over, first.ms
            ));
        }
    }
    // Rapid edits: a 0.5 m dig under the front wheels every tick.
    let mut w = world(4.0);
    let mut p = RapierWorld::new();
    let mut m = manager();
    let centre = Vec3::new(8.0, 4.0, 8.0);
    let focus = wheels(centre);
    m.prime(&w, IVec3::ZERO, &focus, &mut p);
    let mut ms: Vec<f32> = Vec::new();
    for t in 1..=120u32 {
        let x = centre.x - 1.0 + (t % 20) as f32 * 0.1;
        let at = WorldPos::new(I64Vec3::ZERO, Vec3::new(x, 4.0, centre.z - 1.4));
        w.apply(&Edit::sphere(at, 0.5, EditOp::Remove, Material::Air));
        m.update(t, &w, IVec3::ZERO, &focus, &mut p);
        ms.push(m.history.last().unwrap().ms);
    }
    let mut sorted = ms.clone();
    sorted.sort_by(f32::total_cmp);
    let p99 = sorted[(sorted.len() * 99 / 100).min(sorted.len() - 1)];
    let max = *sorted.last().unwrap();
    let mean = ms.iter().sum::<f32>() / ms.len() as f32;
    let stale = m
        .history
        .iter()
        .filter(|h| h.stale_under_wheels > 0)
        .count();
    println!();
    println!(
        "rapid edits (120 ticks, a dig under the wheels every tick): mean {mean:.2} ms, p99 {p99:.2} ms, max {max:.2} ms, ticks with a wheel on stale geometry {stale}"
    );
    if let Some(path) = json {
        let body = format!(
            "{{\"craters\":[{}],\"rapid\":{{\"mean_ms\":{mean:.3},\"p99_ms\":{p99:.3},\"max_ms\":{max:.3},\"stale_ticks\":{stale}}}}}",
            rows.join(",")
        );
        std::fs::write(&path, body).expect("write json");
    }
}
