//! FATE-128: the roadside props of an open world: how many of each, the
//! power lines, and how long the layout takes to make.
//!
//! cargo run --release -p fate-world --example roadside_stats -- [seed...]

use fate_world::foliage::FoliageParams;
use fate_world::roadside::{RoadsideParams, build};
use fate_world::worldgen::Generator;

fn main() {
    let seeds: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let seeds = if seeds.is_empty() {
        vec![26, 1, 2, 3]
    } else {
        seeds
    };
    let fp = FoliageParams::builtin();
    for seed in seeds {
        let g = Generator::open_world(seed);
        let t = std::time::Instant::now();
        let l = build(&g, RoadsideParams::builtin(), fp);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let road_km: f32 = g
            .roads()
            .map_or(0.0, |n| n.roads.iter().map(|r| r.length()).sum::<f32>())
            / 1000.0;
        let counts: Vec<String> = l
            .counts
            .iter()
            .map(|(s, n)| format!("{} {n}", fp.species[*s as usize].id))
            .collect();
        let pylons: usize = l.lines.iter().map(|x| x.pylons.len()).sum();
        println!(
            "seed {seed}: {:.1} km of road, {} props ({}), {} power lines with {pylons} pylons, built in {ms:.0} ms",
            road_km,
            l.len(),
            counts.join(", "),
            l.lines.len()
        );
    }
}
