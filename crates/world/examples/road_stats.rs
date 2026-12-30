//! The open world's road network per seed (FATE-128), as JSON lines: how
//! long it takes to build, its roads, their length, the steepest grade,
//! how much is cut, filled and tunnelled, and its portals.
//!
//! ```text
//! cargo run --release -p fate-world --example road_stats -- [seeds...]
//! ```

use std::time::Instant;

use fate_world::worldgen::Generator;

fn main() {
    let seeds: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|s| s.parse().ok())
        .collect();
    let seeds = if seeds.is_empty() {
        vec![26, 1, 2, 3]
    } else {
        seeds
    };
    for seed in seeds {
        let t = Instant::now();
        let g = Generator::open_world(seed);
        let build_ms = t.elapsed().as_secs_f64() * 1e3;
        let net = g.roads().expect("roads");
        let (mut len, mut tunnel_m, mut cut_m, mut fill_m, mut steep) =
            (0.0, 0.0, 0.0f32, 0.0f32, 0.0f32);
        let mut tunnels = Vec::new();
        for r in &net.roads {
            len += r.length();
            for w in r.points.windows(2) {
                let run = (w[1].pos - w[0].pos).length();
                steep = steep.max((w[1].h - w[0].h).abs() / run.max(1e-3));
                if w[0].tunnel {
                    tunnel_m += run;
                } else {
                    cut_m = cut_m.max(w[0].ground - w[0].h);
                    fill_m = fill_m.max(w[0].h - w[0].ground);
                }
            }
            for (a, b) in r.tunnels() {
                tunnels.push(format!("{:.0}", (b - a) as f32 * net.params.step_m));
            }
        }
        let portals = g
            .placements()
            .iter()
            .filter(|p| p.prefab_id == "tunnel_portal")
            .count();
        println!(
            "{{\"seed\":{seed},\"build_ms\":{build_ms:.0},\"sites\":{},\"roads\":{},\"length_m\":{len:.0},\"steepest\":{steep:.3},\"deepest_open_cut_m\":{cut_m:.1},\"highest_fill_m\":{fill_m:.1},\"tunnel_m\":{tunnel_m:.0},\"tunnels\":[{}],\"portals\":{portals}}}",
            net.pois.len(),
            net.roads.len(),
            tunnels.join(",")
        );
    }
}
