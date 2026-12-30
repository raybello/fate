//! Height and slope distribution of the generated ground (FATE-128): the
//! mission generator against the open-world one, as JSON lines for the
//! charts in `docs/architecture/world.md`.
//!
//! ```text
//! cargo run --release -p fate-world --example worldgen_heights -- <seed> [size_m] [step_m]
//! ```
//!
//! Samples a square `size_m` across around spawn every `step_m`, and prints
//! per generator a histogram of land heights (10 m bins), the share of
//! steep ground (slope above `rock_slope`) and of cliffs (slope above 1.5).

use fate_world::worldgen::Generator;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let size: f32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(8000.0);
    let step: f32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    for (name, g) in [
        ("mission", Generator::new(seed)),
        ("open", Generator::open_world(seed)),
    ] {
        let sea = g.params().sea_level_m;
        let rock = g.params().surface.rock_slope;
        let n = (size / step) as i32;
        let mut bins = [0u32; 26];
        let (mut land, mut steep, mut cliff) = (0u32, 0u32, 0u32);
        let (mut sum, mut max) = (0.0f64, f32::MIN);
        for k in 0..n {
            for i in 0..n {
                let x = i as f32 * step - size * 0.5;
                let z = k as f32 * step - size * 0.5;
                let h = g.column(x, z).height;
                if h < sea {
                    continue;
                }
                land += 1;
                sum += h as f64;
                max = max.max(h);
                bins[((h - sea) / 10.0).clamp(0.0, 25.0) as usize] += 1;
                // Slope over 2 m, so cliffs show.
                let sx = (g.column(x + 1.0, z).height - g.column(x - 1.0, z).height) / 2.0;
                let sz = (g.column(x, z + 1.0).height - g.column(x, z - 1.0).height) / 2.0;
                let s = (sx * sx + sz * sz).sqrt();
                steep += u32::from(s > rock);
                cliff += u32::from(s > 1.5);
            }
        }
        let share = |c: u32| c as f64 / land.max(1) as f64;
        let hist: Vec<String> = bins
            .iter()
            .enumerate()
            .map(|(b, &c)| format!("{{\"from_m\":{},\"share\":{:.4}}}", b * 10, share(c)))
            .collect();
        println!(
            "{{\"seed\":{seed},\"generator\":\"{name}\",\"land\":{:.3},\"mean_m\":{:.1},\"max_m\":{:.1},\"steep\":{:.4},\"cliff\":{:.4},\"hist\":[{}]}}",
            land as f64 / (n * n) as f64,
            sum / land.max(1) as f64,
            max,
            share(steep),
            share(cliff),
            hist.join(",")
        );
    }
}
