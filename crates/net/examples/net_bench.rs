//! Snapshot benchmark (FATE-54, spec 07b §1): a 30-player match where every
//! client drives one of 30 synthetic six-wheeled vehicles with parts. Times
//! the server's per-client snapshot encode and the client's decode, and
//! measures bytes per snapshot, full and steady state.
//!
//! `cargo run --release -p fate-net --example net_bench -- --out net.json`
//! The CI perf step checks the JSON against `[net]` in perf-budgets.toml.

use std::time::Instant;

use fate_core::InputFrame;
use fate_net::messages::{Input, message_bytes};
use fate_net::session::{ClientConn, ServerConn};
use fate_net::{NetConfig, synth};

const PLAYERS: u32 = 30;
const SNAPSHOTS: u32 = 300;

fn percentile(xs: &mut [f64], p: f64) -> f64 {
    xs.sort_by(f64::total_cmp);
    xs[((xs.len() - 1) as f64 * p).round() as usize]
}

fn main() {
    let mut out_path = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--out" {
            out_path = args.next();
        }
    }
    let cfg = NetConfig::builtin();
    let mut servers: Vec<ServerConn> = (0..PLAYERS).map(|_| ServerConn::new(&cfg)).collect();
    let mut clients: Vec<ClientConn> = (0..PLAYERS).map(|_| ClientConn::new(&cfg)).collect();
    let mut enc = Vec::new();
    let mut dec = Vec::new();
    let mut steady_bytes = Vec::new();
    let mut full_bytes = 0;
    let mut full_datagrams = 0;
    let mut deferred = 0;
    let mut out = Vec::new();
    let ack = Input {
        view_tick: None,
        first_tick: 0,
        frames: vec![InputFrame::default()],
    };
    for s in 0..SNAPSHOTS {
        let tick = s * cfg.snapshot_every_ticks;
        let world = synth::world(PLAYERS, tick, &cfg);
        for c in 0..PLAYERS as usize {
            let obs = synth::observer(&world, c as u32);
            out.clear();
            let t0 = Instant::now();
            let st = servers[c].write_snapshot(tick, &world, &obs, &cfg, &mut out);
            let t_enc = t0.elapsed().as_secs_f64() * 1e6;
            if s == 0 {
                full_bytes += st.bytes;
                full_datagrams = full_datagrams.max(st.datagrams);
            } else {
                enc.push(t_enc);
                steady_bytes.push(st.bytes as f64);
                deferred += st.deferred;
            }
            let t0 = Instant::now();
            for d in &out {
                clients[c].receive(d, &cfg).expect("decodes");
            }
            if s > 0 {
                dec.push(t0.elapsed().as_secs_f64() * 1e6);
            }
            let a = clients[c].write_input(&ack, &cfg);
            servers[c].receive(&a, &cfg).expect("ack decodes");
        }
    }
    // A driving input packet: 8 frames, steer and aim moving every tick.
    let frames: Vec<InputFrame> = (0..8i16)
        .map(|t| InputFrame {
            throttle: 127,
            steer: (t * 9) as i8,
            buttons: 0b101,
            aim_yaw: 1000 + t * 37,
            aim_pitch: -200 + t,
            aim_range: 2400,
            ..Default::default()
        })
        .collect();
    let input_bytes = message_bytes(
        &Input {
            view_tick: None,
            first_tick: 1,
            frames,
        },
        None,
        &cfg,
    ) as f64
        / 8.0;
    let mean_bytes = steady_bytes.iter().sum::<f64>() / steady_bytes.len() as f64;
    let max_bytes = steady_bytes.iter().cloned().fold(0.0, f64::max);
    let hz = 60.0 / cfg.snapshot_every_ticks as f64;
    let json = serde_json::json!({
        "players": PLAYERS,
        "snapshots": SNAPSHOTS,
        "encode30_us": percentile(&mut enc.clone(), 0.5),
        "encode30_p99_us": percentile(&mut enc, 0.99),
        "decode30_us": percentile(&mut dec.clone(), 0.5),
        "decode30_p99_us": percentile(&mut dec, 0.99),
        "full30_bytes": full_bytes as f64 / PLAYERS as f64,
        "full30_datagrams": full_datagrams,
        "snapshot30_bytes": mean_bytes,
        "snapshot30_max_bytes": max_bytes,
        "deferred_per_snapshot": deferred as f64 / ((SNAPSHOTS - 1) * PLAYERS) as f64,
        "downstream30_kbs": mean_bytes * hz / 1000.0,
        "input_frame_bytes": input_bytes,
    });
    let text = serde_json::to_string_pretty(&json).expect("json");
    println!("{text}");
    if let Some(p) = out_path {
        std::fs::write(&p, text).expect("write --out");
    }
}
