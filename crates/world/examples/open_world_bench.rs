//! Chunk generation cost of the open-world shaping layer (FATE-128): the
//! mission generator against the open-world one, per LOD 0 surface chunk
//! of a 256 m square in shaped ground, on one thread.
//!
//! ```text
//! cargo run --release -p fate-world --example open_world_bench -- [seed]
//! ```
//!
//! The square is centred on the first mesa column north-east of spawn
//! (else 1 km out), where every shaping term is at work. Prints medians
//! and p95s in ms against the 2 ms budget, and how many chunks residency
//! wants there at the game's rings, with the cap lifted (the cap is 3,000).

use std::time::Instant;

use fate_world::worldgen::{Biome, Generator};
use fate_world::{ChunkCoord, ChunkSource, Residency, ResidencyConfig, WorldData};

fn time(g: &Generator, cx: i64, cz: i64) -> (f64, f64, usize) {
    let mut v = Vec::new();
    for z in cz - 8..cz + 8 {
        for x in cx - 8..cx + 8 {
            let (lo, hi) = g.surface_layers(x, z, 0);
            for y in lo..=hi {
                let s = Instant::now();
                std::hint::black_box(g.chunk(ChunkCoord::new(x, y, z)));
                v.push(s.elapsed().as_secs_f64() * 1e3);
            }
        }
    }
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[v.len() * 95 / 100], v.len())
}

fn main() {
    let seed: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(26);
    let open = Generator::open_world(seed);
    let mission = Generator::new(seed);
    let at = (1..400)
        .map(|i| i as f32 * 16.0)
        .find(|&d| open.column(d * 0.7, -d * 0.7).biome == Biome::Mesa)
        .unwrap_or(1000.0);
    let (cx, cz) = ((at * 0.7 / 16.0) as i64, (-at * 0.7 / 16.0) as i64);
    // Warm up, then alternate so both see the same machine state.
    let _ = time(&open, cx, cz);
    let (mut om, mut mm) = (Vec::new(), Vec::new());
    for _ in 0..3 {
        om.push(time(&open, cx, cz));
        mm.push(time(&mission, cx, cz));
    }
    let med = |v: &[(f64, f64, usize)]| {
        let mut a: Vec<_> = v.to_vec();
        a.sort_by(|x, y| x.0.total_cmp(&y.0));
        a[1]
    };
    let (o, m) = (med(&om), med(&mm));
    let wanted = |g: &Generator| {
        let w = WorldData::new(seed, Box::new(g.clone()));
        let r = Residency::new(ResidencyConfig {
            cap: usize::MAX,
            ..Default::default()
        });
        let p = fate_core::Vec3::new(cx as f32 * 16.0, 0.0, cz as f32 * 16.0);
        r.wanted_set(
            &w,
            fate_core::WorldPos::new(fate_world::voxel::I64Vec3::ZERO, p),
        )
        .len()
    };
    println!(
        "{{\"seed\":{seed},\"centre_chunk\":[{cx},{cz}],\"mission\":{{\"median_ms\":{:.3},\"p95_ms\":{:.3},\"chunks\":{},\"wanted\":{}}},\"open\":{{\"median_ms\":{:.3},\"p95_ms\":{:.3},\"chunks\":{},\"wanted\":{}}}}}",
        m.0,
        m.1,
        m.2,
        wanted(&mission),
        o.0,
        o.1,
        o.2,
        wanted(&open)
    );
}
