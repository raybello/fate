//! A local dev server (FATE-55): WebTransport on `--port` and the WebSocket
//! fallback on `--ws-port`, running the fate-net protocol at 60 Hz over a
//! synthetic match (`fate_net::synth`). It checks each `Join`, answers pings
//! with `TimeSync`, queues inputs and sends each client its own snapshots.
//! The activity server (FATE-56) swaps the synthetic world for its
//! replicated view and keeps the rest.
//!
//! ```text
//! fate-dev-server [--port 4433] [--ws-port 4434] [--vehicles 30]
//!                 [--cert cert.pem --key key.pem] [--seconds N]
//! ```

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fate_net::events::{Event, check_join};
use fate_net::messages::TimeSync;
use fate_net::session::{ServerConn, ServerIncoming};
use fate_net::{NetConfig, NetId, synth};
use fate_transport::Incoming;
use fate_transport::native::{Server, ServerEvent, ServerOptions, hash_hex, load_identity};

struct Client {
    conn: ServerConn,
    slot: Option<u8>,
}

fn arg<T: std::str::FromStr>(args: &[String], name: &str, default: T) -> T {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port: u16 = arg(&args, "--port", 4433);
    let ws_port: u16 = arg(&args, "--ws-port", 4434);
    let vehicles: u32 = arg(&args, "--vehicles", 30);
    let seconds: u64 = arg(&args, "--seconds", 0);
    let cert: Option<PathBuf> = args
        .iter()
        .position(|a| a == "--cert")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let key: Option<PathBuf> = args
        .iter()
        .position(|a| a == "--key")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let identity = match (cert, key) {
        (Some(c), Some(k)) => Some(load_identity(&c, &k)?),
        _ => None,
    };
    let any = |p: u16| -> SocketAddr { SocketAddr::from(([0, 0, 0, 0], p)) };
    let mut server = Server::start(ServerOptions {
        wt_addr: any(port),
        ws_addr: Some(any(ws_port)),
        identity,
    })?;
    println!(
        "fate-dev-server: WebTransport https://localhost:{}/play",
        server.wt_addr().port()
    );
    println!(
        "fate-dev-server: WebSocket    ws://localhost:{}/play-ws",
        server.ws_addr().map_or(0, |a| a.port())
    );
    println!(
        "fate-dev-server: certificate SHA-256 {}",
        hash_hex(&server.cert_hash())
    );

    let cfg = NetConfig::builtin();
    let mut clients: BTreeMap<u64, Client> = BTreeMap::new();
    let start = Instant::now();
    let mut next = start;
    let mut out = Vec::new();
    let mut report = start;
    for tick in 0u32.. {
        if seconds > 0 && start.elapsed() > Duration::from_secs(seconds) {
            break;
        }
        for e in server.poll() {
            match e {
                ServerEvent::Connected { id, kind, addr } => {
                    println!("connect {id} from {addr} over {kind:?}");
                    clients.insert(
                        id,
                        Client {
                            conn: ServerConn::new(&cfg),
                            slot: None,
                        },
                    );
                }
                ServerEvent::Incoming(id, Incoming::Event(join @ Event::Join { .. })) => {
                    match check_join(&join, &cfg) {
                        Ok(()) => {
                            let used: Vec<u8> = clients.values().filter_map(|c| c.slot).collect();
                            let slot = (0..vehicles.min(255) as u8).find(|s| !used.contains(s));
                            match (slot, clients.get_mut(&id)) {
                                (Some(slot), Some(c)) => {
                                    c.slot = Some(slot);
                                    server.send_reliable(
                                        id,
                                        &Event::JoinAccepted {
                                            player_id: slot,
                                            own_net_id: NetId(u32::from(slot)),
                                            tick,
                                            world_seed: 0,
                                            activity_cfg: "dev.synth".into(),
                                        },
                                    );
                                }
                                _ => server.kick(id, "full"),
                            }
                        }
                        Err(kick) => {
                            server.send_reliable(id, &kick);
                            server.kick(id, "version mismatch");
                        }
                    }
                }
                ServerEvent::Incoming(id, Incoming::Datagram(d)) => {
                    if let Some(c) = clients.get_mut(&id)
                        && let Ok(ServerIncoming::Ping(p)) = c.conn.receive(&d, &cfg)
                    {
                        let ts = TimeSync {
                            server_tick: tick,
                            server_time_us: start.elapsed().as_micros() as u64,
                            echo_client_time_us: p.client_time_us,
                        };
                        let b = c.conn.write_time_sync(&ts, &cfg);
                        server.send_datagram(id, &b);
                    }
                }
                ServerEvent::Incoming(id, Incoming::Closed(why)) => {
                    println!("leave {id}: {why}");
                    clients.remove(&id);
                }
                ServerEvent::Incoming(_, Incoming::Event(_)) => {}
            }
        }
        for c in clients.values_mut().filter(|c| c.slot.is_some()) {
            let _ = c.conn.inputs.take(tick);
        }
        if tick % cfg.snapshot_every_ticks == 0 {
            let world = synth::world(vehicles, tick, &cfg);
            for (id, c) in clients.iter_mut() {
                let Some(slot) = c.slot else { continue };
                out.clear();
                let obs = synth::observer(&world, u32::from(slot) % vehicles.max(1));
                c.conn.write_snapshot(tick, &world, &obs, &cfg, &mut out);
                for d in &out {
                    server.send_datagram(*id, d);
                }
            }
        }
        if report.elapsed() >= Duration::from_secs(5) {
            report = Instant::now();
            for id in clients.keys() {
                if let Some(s) = server.stats(*id) {
                    println!(
                        "client {id}: {:?} rtt {:.1} ms, loss {:.1} %, jitter {:.1} ms, out {} KB, in {} KB",
                        s.kind,
                        s.rtt_ms,
                        s.loss * 100.0,
                        s.jitter_ms,
                        s.bytes_out / 1000,
                        s.bytes_in / 1000
                    );
                }
            }
        }
        next += Duration::from_micros(16_667);
        if let Some(wait) = next.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
    }
    server.shutdown();
    Ok(())
}
