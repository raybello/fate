//! Prediction costs (FATE-57, spec 07b §4, ADR 0013): saving a rewind state
//! each tick, and re-running 20 ticks after loading one (budget 3 ms on a
//! mid-range laptop; the reference is an Apple M1).
//!
//! `cargo run --release -p fate-game --example resim_bench -- --out resim.json`

use std::time::Instant;

use fate_game::sim_host::SimHost;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    let mut out = None;
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        if x == "--out" {
            out = a.next();
        }
    }
    let mut host = SimHost::new("test.longdrive", 7).expect("scenario");
    let mut inputs = Vec::new();
    let (mut save_ms, mut resim_ms, mut step_ms) = (Vec::new(), Vec::new(), Vec::new());
    let mut bytes = 0;
    for t in 0..600u32 {
        let i = host.scripted_inputs();
        inputs.push(i.clone());
        let t0 = Instant::now();
        host.step(i);
        step_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        let t0 = Instant::now();
        let s = host.save_rewind();
        save_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        bytes = s.bytes();
        if t >= 100 && t % 25 == 0 {
            // Back 20 ticks and forward again, as a correction does.
            let mut back = SimHost::new("test.longdrive", 7).expect("scenario");
            for i in &inputs[..(t - 19) as usize] {
                back.step(i.clone());
            }
            let rs = back.save_rewind();
            let t0 = Instant::now();
            back.load_rewind(&rs);
            for i in &inputs[(t - 19) as usize..=t as usize] {
                back.step(i.clone());
            }
            resim_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let text = format!(
        "{{\n  \"scenario\": \"test.longdrive\",\n  \"step_ms\": {},\n  \"save_ms\": {},\n  \"state_bytes\": {bytes},\n  \"resim20_ms\": {}\n}}",
        median(step_ms),
        median(save_ms),
        median(resim_ms)
    );
    println!("{text}");
    if let Some(p) = out {
        std::fs::write(p, text).unwrap();
    }
}
