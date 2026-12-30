//! What the fourth terrain level saves (FATE-128), as JSON lines: for each
//! seed, at spawn and at the settlement, the chunks the game's rings want around a point with
//! the cap lifted, with the far ring all LOD 2 and with it split at
//! `lod3_from_m` (LOD 3 beyond), and the triangles their meshes hold.
//!
//! ```text
//! cargo run --release -p fate-world --example far_lod_stats -- [seeds...]
//! ```

use fate_world::mesher::{MeshInput, MeshOptions, surface_nets};
use fate_world::worldgen::Generator;
use fate_world::{Residency, ResidencyConfig, WorldData};

fn main() {
    let seeds: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|s| s.parse().ok())
        .collect();
    let seeds = if seeds.is_empty() {
        vec![1, 2, 3]
    } else {
        seeds
    };
    for seed in seeds {
        let g = Generator::new(seed);
        for (name, at) in [("spawn", g.spawn()), ("settlement", g.settlement())] {
            let mut row = Vec::new();
            for split in [false, true] {
                let base = ResidencyConfig::default();
                let config = ResidencyConfig {
                    cap: usize::MAX,
                    loads_per_update: usize::MAX,
                    lod3_from_m: if split { base.lod3_from_m } else { None },
                    ..base
                };
                let mut w = WorldData::new(seed, Box::new(g.clone()));
                let mut r = Residency::new(config);
                r.update(&mut w, at);
                let wanted = r.wanted().to_vec();
                let mut tris = [0usize; 4];
                let mut count = [0usize; 4];
                for c in &wanted {
                    count[c.lod as usize] += 1;
                    if let Some(i) = MeshInput::gather(&w, *c) {
                        let m = surface_nets(&i, MeshOptions::default());
                        tris[c.lod as usize] += m.indices.len() / 3;
                    }
                }
                row.push(format!(
                    "\"{}\":{{\"chunks\":{},\"per_lod\":{:?},\"tris\":{},\"tris_per_lod\":{:?}}}",
                    if split { "lod3" } else { "lod2" },
                    wanted.len(),
                    count,
                    tris.iter().sum::<usize>(),
                    tris
                ));
            }
            println!("{{\"seed\":{seed},\"at\":\"{name}\",{}}}", row.join(","));
        }
    }
}
