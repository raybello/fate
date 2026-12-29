//! FATE-131: what preparing each streamed glb costs, natively: the parse
//! (with texture decoding) and the textures' mip chains.
//!
//! `cargo run --release -p fate-render --example glb_cost -- assets/**/*.glb`
use std::time::Instant;

fn main() {
    let mut rows = Vec::new();
    for path in std::env::args().skip(1) {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let t = Instant::now();
        let Ok(model) = fate_render::GlbModel::parse(&bytes) else {
            continue;
        };
        let parse_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let mut texels = 0u64;
        for tex in &model.textures {
            let _ = fate_render::textures::mip_chain(tex);
            texels += u64::from(tex.width) * u64::from(tex.height);
        }
        let mips_ms = t.elapsed().as_secs_f64() * 1e3;
        rows.push((
            parse_ms + mips_ms,
            parse_ms,
            mips_ms,
            model.textures.len(),
            texels,
            bytes.len(),
            path,
        ));
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("total_ms parse_ms mips_ms textures megatexels kb path");
    for (tot, p, m, n, tx, b, path) in rows.iter().take(15) {
        println!(
            "{tot:8.1} {p:8.1} {m:7.1} {n:3} {:6.2} {:6} {path}",
            *tx as f64 / 1e6,
            b / 1024
        );
    }
}
