//! Loopback latency and throughput (FATE-55): the native client and the
//! server on 127.0.0.1, over WebTransport and over the WebSocket fallback.
//!
//! - RTT: one 1,200-byte datagram in flight at a time, echoed, 2,000 times.
//! - Throughput: 20,000 datagrams of 1,200 bytes, 256 in flight, echoed.
//! - Connect time, and QUIC overhead per datagram from quinn's UDP counters.
//!
//! `cargo run --release -p fate-transport --example loopback_bench -- --out loopback.json`

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use fate_net::events::Event;
use fate_net::messages::{DatagramHeader, DatagramKind};
use fate_transport::native::{
    ClientOptions, NativeClient, PLAY_PATH, PLAY_WS_PATH, Server, ServerEvent, ServerOptions,
    WT_TIMEOUT,
};
use fate_transport::{Incoming, Transport};

fn datagram(seq: u16) -> Vec<u8> {
    let mut b = vec![0x5a; 1200];
    DatagramHeader {
        kind: DatagramKind::Input,
        seq,
        ack: 0,
        ack_bits: 0,
    }
    .write(&mut b);
    b
}

fn pump(s: &mut Server) {
    for e in s.poll() {
        if let ServerEvent::Incoming(id, Incoming::Datagram(d)) = e {
            s.send_datagram(id, &d);
        }
    }
}

fn wait_join(s: &mut Server) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(10) {
        if s.poll().iter().any(|e| {
            matches!(
                e,
                ServerEvent::Incoming(_, Incoming::Event(Event::Join { .. }))
            )
        }) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("no join");
}

fn pct(xs: &mut [f64], p: f64) -> f64 {
    xs.sort_by(f64::total_cmp);
    xs[((xs.len() - 1) as f64 * p).round() as usize]
}

fn run(label: &str, ws_only: bool) -> serde_json::Value {
    let local: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let mut s = Server::start(ServerOptions {
        wt_addr: local,
        ws_addr: Some(local),
        identity: None,
    })
    .unwrap();
    let dead = std::net::UdpSocket::bind(local).unwrap();
    let wt_port = if ws_only {
        dead.local_addr().unwrap().port()
    } else {
        s.wt_addr().port()
    };
    let mut c = NativeClient::connect(ClientOptions {
        wt_url: Some(format!("https://127.0.0.1:{wt_port}{PLAY_PATH}")),
        cert_hashes: vec![s.cert_hash()],
        ws_url: Some(format!(
            "ws://127.0.0.1:{}{PLAY_WS_PATH}",
            s.ws_addr().unwrap().port()
        )),
        wt_timeout: WT_TIMEOUT,
        join: Event::Join {
            protocol_version: fate_net::PROTOCOL_VERSION,
            build_hash: 0,
            token: vec![],
        },
    })
    .unwrap();
    wait_join(&mut s);
    // RTT, one in flight.
    let mut rtts = Vec::new();
    for i in 0..2000u16 {
        let t = Instant::now();
        c.send_datagram(&datagram(i));
        loop {
            pump(&mut s);
            if c.poll().iter().any(|x| matches!(x, Incoming::Datagram(_))) {
                break;
            }
            if t.elapsed() > Duration::from_millis(200) {
                break; // lost
            }
            std::hint::spin_loop();
        }
        rtts.push(t.elapsed().as_secs_f64() * 1e6);
    }
    // Throughput, 256 in flight.
    let n = 20_000u32;
    let (mut sent, mut back) = (0u32, 0u32);
    let t = Instant::now();
    let mut idle = Instant::now();
    while back < n {
        while sent < n && sent - back < 256 {
            c.send_datagram(&datagram(sent as u16));
            sent += 1;
        }
        pump(&mut s);
        let got = c
            .poll()
            .iter()
            .filter(|x| matches!(x, Incoming::Datagram(_)))
            .count() as u32;
        back += got;
        if got > 0 {
            idle = Instant::now();
        } else if sent == n && idle.elapsed() > Duration::from_millis(300) {
            break;
        }
    }
    let secs = t.elapsed().as_secs_f64();
    std::thread::sleep(Duration::from_millis(300));
    let st = c.stats();
    let overhead = if st.wire_bytes_out > 0 {
        (st.wire_bytes_out.saturating_sub(st.bytes_out)) as f64 / st.datagrams_out as f64
    } else {
        0.0
    };
    let v = serde_json::json!({
        "transport": label,
        "connect_ms": c.connect_time().as_secs_f64() * 1000.0,
        "rtt_p50_us": pct(&mut rtts.clone(), 0.5),
        "rtt_p99_us": pct(&mut rtts, 0.99),
        "echoed": back,
        "of": n,
        "datagrams_per_s": f64::from(back) / secs,
        "payload_mb_per_s_each_way": f64::from(back) * 1200.0 / secs / 1e6,
        "overhead_bytes_per_datagram": overhead,
        "dropped_at_send": st.datagrams_dropped,
    });
    c.close();
    s.shutdown();
    v
}

fn main() {
    let mut out = None;
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        if x == "--out" {
            out = a.next();
        }
    }
    let json = serde_json::json!({ "webtransport": run("webtransport", false), "websocket": run("websocket", true) });
    let text = serde_json::to_string_pretty(&json).unwrap();
    println!("{text}");
    if let Some(p) = out {
        std::fs::write(p, text).unwrap();
    }
}
