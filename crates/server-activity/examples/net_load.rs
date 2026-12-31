//! What 30 real connections cost the simulation thread (FATE-56): a paced
//! match of `server.yard30` over WebTransport on loopback. Thirty clients in
//! this process play the scenario's script, acknowledge their snapshots and
//! ping. Reports the tick time, and the part of it spent in the link.
//!
//! `cargo run --release -p fate-server-activity --example net_load -- --out net-load.json`
//! The CI perf step checks the JSON against `[net]` in perf-budgets.toml.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fate_core::{App, InputFrame, Tick};
use fate_game::scenarios;
use fate_net::NetConfig;
use fate_net::events::{Event, build_hash};
use fate_net::messages::{Input, PROTOCOL_VERSION, Ping};
use fate_net::session::{ClientConn, ClientIncoming};
use fate_server_activity::link::{ConnId, Reply, Traffic};
use fate_server_activity::netlink::NetLink;
use fate_server_activity::{ActivityServer, Link, LinkEvent, Snapshot, clock};
use fate_transport::native::{ClientOptions, NativeClient, PLAY_PATH, WT_TIMEOUT};
use fate_transport::{Incoming, Transport};

const SCENE: &str = "server.yard30";
const PLAYERS: usize = 30;

/// A [`NetLink`] with a stopwatch. The `cpu` times are the simulation
/// thread's own, which a busy machine does not inflate.
struct Timed {
    link: NetLink,
    send_cpu_us: Vec<f64>,
    receive_us: Vec<f64>,
    send_us: Vec<f64>,
}

fn us(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e6
}

/// CPU time this thread has used.
fn thread_cpu() -> Duration {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::try_from(t).expect("a CPU time")
}

impl Link for Timed {
    fn receive(&mut self, out: &mut Vec<LinkEvent>) {
        let t0 = Instant::now();
        self.link.receive(out);
        self.receive_us.push(us(t0));
    }
    fn reply(&mut self, conn: ConnId, reply: Reply) {
        self.link.reply(conn, reply);
    }
    fn send(&mut self, snapshot: &Arc<Snapshot>) {
        let (t0, cpu) = (Instant::now(), thread_cpu());
        self.link.send(snapshot);
        self.send_us.push(us(t0));
        self.send_cpu_us
            .push((thread_cpu() - cpu).as_secs_f64() * 1e6);
    }
    fn traffic(&self) -> Traffic {
        self.link.traffic()
    }
}

/// One client: its connection, its end of the protocol and its last ping.
struct Client {
    link: NativeClient,
    net: ClientConn,
    slot: Option<usize>,
    pinged: Instant,
}

/// Plays every client until `stop`, with inputs a few ticks ahead of the
/// server. Returns the snapshots they completed.
fn play(mut clients: Vec<Client>, server_tick: &AtomicU64, stop: &AtomicBool) -> u64 {
    let cfg = NetConfig::builtin();
    let mut script = scenarios::make(SCENE).expect("scene");
    script.build(&mut App::new(), 1);
    let mut sent: Vec<Vec<InputFrame>> = Vec::new();
    let mut done = 0u64;
    let mut snapshots = 0;
    while !stop.load(Ordering::Relaxed) {
        let tick = server_tick.load(Ordering::Relaxed);
        if tick == done {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        done = tick;
        let newest = tick as usize + 3;
        while sent.len() <= newest {
            sent.push(script.inputs(Tick(sent.len() as u32)));
        }
        for c in &mut clients {
            for i in c.link.poll() {
                match i {
                    Incoming::Datagram(d) => {
                        if let Ok(ClientIncoming::Snapshot { complete: true, .. }) =
                            c.net.receive(&d, &cfg)
                        {
                            snapshots += 1;
                        }
                    }
                    Incoming::Event(Event::JoinAccepted { player_id, .. }) => {
                        c.slot = Some(usize::from(player_id));
                    }
                    Incoming::Event(_) => {}
                    Incoming::Closed(why) => panic!("a client was dropped: {why}"),
                }
            }
            let Some(slot) = c.slot else { continue };
            if c.pinged.elapsed() > Duration::from_millis(250) {
                c.pinged = Instant::now();
                c.link
                    .send_datagram(&c.net.write_ping(&Ping::default(), &cfg));
            }
            let first = (newest + 1).saturating_sub(8);
            let input = Input {
                first_tick: first as u32,
                frames: sent[first..=newest].iter().map(|f| f[slot]).collect(),
                view_tick: None,
            };
            c.link.send_datagram(&c.net.write_input(&input, &cfg));
        }
    }
    snapshots
}

/// The `p`th percentile of `xs`, 0 to 1.
fn percentile(xs: &[f64], p: f64) -> f64 {
    let mut xs = xs.to_vec();
    xs.sort_by(f64::total_cmp);
    xs[((xs.len() - 1) as f64 * p).round() as usize]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let value = |flag: &str| {
        let i = args.iter().position(|a| a == flag)?;
        args.get(i + 1).cloned()
    };
    let ticks: u32 = value("--ticks").map_or(900, |t| t.parse().expect("--ticks N"));
    let cfg = NetConfig::builtin();

    let mut server = ActivityServer::new(SCENE, 1).expect("scene");
    let local = "127.0.0.1:0".parse().expect("an address");
    let link = NetLink::listen(local, None, None).expect("listens");
    let (port, hash) = (
        link.transport().wt_addr().port(),
        link.transport().cert_hash(),
    );
    let mut link = Timed {
        link,
        receive_us: Vec::new(),
        send_us: Vec::new(),
        send_cpu_us: Vec::new(),
    };
    let clients: Vec<Client> = (0..PLAYERS)
        .map(|n| Client {
            link: NativeClient::connect(ClientOptions {
                wt_url: Some(format!("https://127.0.0.1:{port}{PLAY_PATH}")),
                cert_hashes: vec![hash],
                ws_url: None,
                wt_timeout: 5 * WT_TIMEOUT,
                join: Event::Join {
                    protocol_version: PROTOCOL_VERSION,
                    build_hash: build_hash(&cfg),
                    token: vec![n as u8],
                },
            })
            .expect("connects"),
            net: ClientConn::new(&cfg),
            slot: None,
            pinged: Instant::now(),
        })
        .collect();

    let (tick, stop) = (
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let players = {
        let (tick, stop) = (tick.clone(), stop.clone());
        std::thread::spawn(move || play(clients, &tick, &stop))
    };
    // A free run takes players only at the start: everyone joins on the first
    // tick, which waits for them.
    std::thread::sleep(Duration::from_millis(500));
    let mut tick_cpu_ms = Vec::new();
    let start = Instant::now();
    for t in 0..ticks {
        if let Some(early) = (clock::TICK * t).checked_sub(start.elapsed()) {
            std::thread::sleep(early);
        }
        let cpu = thread_cpu();
        server.tick(&mut link);
        tick_cpu_ms.push((thread_cpu() - cpu).as_secs_f64() * 1e3);
        tick.store(u64::from(t) + 1, Ordering::Relaxed);
    }
    let connected = server.sessions().connected();
    stop.store(true, Ordering::Relaxed);
    let snapshots = players.join().expect("the clients");
    assert_eq!(connected, PLAYERS, "everyone stayed");

    let round = |x: f64| (x * 100.0).round() / 100.0;
    let t = &server.times;
    let json = serde_json::json!({
        "players": PLAYERS,
        "ticks": t.count(),
        "tick_p50_ms": round(t.percentile_ms(50.0)),
        "tick_p99_ms": round(t.percentile_ms(99.0)),
        "tick_cpu_p50_ms": round(percentile(&tick_cpu_ms, 0.5)),
        "tick_cpu_p99_ms": round(percentile(&tick_cpu_ms, 0.99)),
        "ticks_over_budget": t.over_budget(),
        "snapshots_per_client": round(snapshots as f64 / PLAYERS as f64),
        "snapshots_skipped": link.traffic().snapshots_skipped,
        "server_receive30_us": round(percentile(&link.receive_us, 0.5)),
        "server_receive30_p99_us": round(percentile(&link.receive_us, 0.99)),
        "server_send30_us": round(percentile(&link.send_us, 0.5)),
        "server_send30_p99_us": round(percentile(&link.send_us, 0.99)),
        "server_send30_cpu_us": round(percentile(&link.send_cpu_us, 0.5)),
        "server_send30_cpu_p99_us": round(percentile(&link.send_cpu_us, 0.99)),
    });
    let text = serde_json::to_string_pretty(&json).expect("json");
    println!("{text}");
    if let Some(p) = value("--out") {
        std::fs::write(&p, text).expect("write --out");
    }
}
