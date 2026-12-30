//! A headless dev client (FATE-55): connects to `fate-dev-server` over
//! WebTransport, or the WebSocket fallback, joins, sends inputs at 60 Hz and
//! a ping a second, decodes snapshots and prints the link stats.
//!
//! ```text
//! fate-dev-client --hash <sha256 from the server> [--host 127.0.0.1]
//!                 [--port 4433] [--ws-port 4434] [--seconds 10]
//!                 [--ws-url wss://fate-play.example/m/4434/play-ws]
//! ```
//!
//! `--ws-url` connects only to that WebSocket address, as a tester does
//! through the playtest tunnel (ADR 0017); a `wss://` certificate must
//! chain to the platform roots, or to `SSL_CERT_FILE` for a dev CA.

use std::time::{Duration, Instant};

use fate_core::InputFrame;
use fate_net::events::{Event, build_hash};
use fate_net::messages::{Input, Ping};
use fate_net::session::{ClientConn, ClientIncoming};
use fate_net::{NetConfig, PROTOCOL_VERSION};
use fate_transport::native::{ClientOptions, NativeClient, WT_TIMEOUT, parse_hash};
use fate_transport::{Incoming, Transport};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let host = arg(&args, "--host").unwrap_or_else(|| "127.0.0.1".into());
    let port = arg(&args, "--port").unwrap_or_else(|| "4433".into());
    let ws_port = arg(&args, "--ws-port").unwrap_or_else(|| "4434".into());
    let seconds: u64 = arg(&args, "--seconds")
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let hashes = arg(&args, "--hash")
        .and_then(|h| parse_hash(&h))
        .into_iter()
        .collect();
    let cfg = NetConfig::builtin();
    let ws_url = arg(&args, "--ws-url");
    let mut link = NativeClient::connect(ClientOptions {
        wt_url: ws_url
            .is_none()
            .then(|| format!("https://{host}:{port}/play")),
        cert_hashes: hashes,
        ws_url: Some(ws_url.unwrap_or_else(|| format!("ws://{host}:{ws_port}/play-ws"))),
        wt_timeout: WT_TIMEOUT,
        join: Event::Join {
            protocol_version: PROTOCOL_VERSION,
            build_hash: build_hash(&cfg),
            token: b"dev".to_vec(),
        },
    })
    .unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    println!(
        "connected over {:?} in {:?}",
        link.kind(),
        link.connect_time()
    );
    let mut conn = ClientConn::new(&cfg);
    let start = Instant::now();
    let mut next = start;
    let mut frames: Vec<InputFrame> = Vec::new();
    let (mut snapshots, mut rtt_ms) = (0u32, 0.0f32);
    for tick in 0u32.. {
        if start.elapsed() > Duration::from_secs(seconds) {
            break;
        }
        for i in link.poll() {
            match i {
                Incoming::Datagram(d) => match conn.receive(&d, &cfg) {
                    Ok(ClientIncoming::Snapshot { complete: true, .. }) => snapshots += 1,
                    Ok(ClientIncoming::TimeSync(t)) => {
                        let now = start.elapsed().as_micros() as u32;
                        rtt_ms = now.wrapping_sub(t.echo_client_time_us) as f32 / 1000.0;
                    }
                    _ => {}
                },
                Incoming::Event(e) => println!("event: {e:?}"),
                Incoming::Closed(why) => {
                    println!("closed: {why}");
                    return;
                }
            }
        }
        frames.push(InputFrame {
            throttle: 100,
            steer: ((tick / 30) % 50) as i8 - 25,
            ..Default::default()
        });
        if frames.len() > 8 {
            frames.remove(0);
        }
        let first_tick = tick + 1 - frames.len() as u32;
        let d = conn.write_input(
            &Input {
                view_tick: None,
                first_tick,
                frames: frames.clone(),
            },
            &cfg,
        );
        link.send_datagram(&d);
        if tick % 60 == 0 {
            let p = conn.write_ping(
                &Ping {
                    client_time_us: start.elapsed().as_micros() as u32,
                },
                &cfg,
            );
            link.send_datagram(&p);
        }
        if tick % 300 == 299 {
            let s = link.stats();
            let held = conn.latest().map_or(0, |(_, v)| v.len());
            println!(
                "{:?}: {snapshots} snapshots, {held} entities held, ping {rtt_ms:.1} ms, transport rtt {:.1} ms, loss {:.1} %, in {} KB",
                s.kind,
                s.rtt_ms,
                s.loss * 100.0,
                s.bytes_in / 1000
            );
        }
        next += Duration::from_micros(16_667);
        if let Some(w) = next.checked_duration_since(Instant::now()) {
            std::thread::sleep(w);
        }
    }
    link.close();
}
