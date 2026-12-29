//! The activity server binary. For now its players are bots in its own
//! process (FATE-56); the network arrives with FATE-54 and FATE-55.
//!
//! ```text
//! fate-server-activity --activity server.yard30 --ticks 3600             # paced at 60 Hz
//! fate-server-activity --activity activity.yard_skirmish --metrics 127.0.0.1:9100
//! fate-server-activity --unpaced --record yard.fatereplay                # as fast as it runs
//! fate-sim-run --replay yard.fatereplay --check yard.hashes              # check the log
//! ```

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use clap::Parser;
use fate_game::activity;
use fate_game::replicate::{Detail, PartState};
use fate_server_activity::loopback::BotLink;
use fate_server_activity::{ActivityServer, clock, metrics, version_line};
use serde::Serialize;

#[derive(Parser)]
#[command(version, about = "Fate activity server", long_about = None)]
struct Cli {
    /// What to host: an activity from data/activities, or a scenario id to
    /// run with no match around it.
    #[arg(long, default_value = "server.yard30")]
    activity: String,
    /// World seed.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Ticks to run (60 are one second). An activity runs to its end when
    /// not given, and a scenario for 1200.
    #[arg(long)]
    ticks: Option<u32>,
    /// Serve Prometheus metrics at http://ADDR/metrics. There is no login, so
    /// keep it on a private address.
    #[arg(long, value_name = "ADDR")]
    metrics: Option<std::net::SocketAddr>,
    /// Bot players; every slot when not given.
    #[arg(long)]
    bots: Option<usize>,
    /// Share of the bots' input packets to lose, %.
    #[arg(long, default_value_t = 0.0)]
    loss_pct: f32,
    /// Run as fast as possible instead of at 60 Hz.
    #[arg(long)]
    unpaced: bool,
    /// Write the match as a replay, with its hashes next to it as `.hashes`.
    #[arg(long, value_name = "REPLAY")]
    record: Option<PathBuf>,
    /// Host real players (FATE-57): WebTransport on this address, the
    /// WebSocket fallback on the next port. No bots.
    #[arg(long, value_name = "ADDR")]
    listen: Option<std::net::SocketAddr>,
    /// TLS certificate for --listen (PEM; tools/dev/certs.sh makes a dev
    /// one). A fresh self-signed one when not given.
    #[arg(long, value_name = "PEM")]
    cert: Option<PathBuf>,
    /// Its key.
    #[arg(long, value_name = "PEM")]
    key: Option<PathBuf>,
}

/// The run report, one JSON object on stdout.
#[derive(Serialize)]
struct Report {
    activity: String,
    seed: u64,
    phase: String,
    scores: Vec<f32>,
    aim_snaps: u64,
    players: usize,
    bots: usize,
    ticks: u64,
    tick_p50_ms: f64,
    tick_p99_ms: f64,
    tick_max_ms: f64,
    ticks_over_budget: u64,
    ticks_dropped: u32,
    core_pct: f64,
    packets: u64,
    packets_lost: u64,
    inputs_repeated: u64,
    snapshots: u64,
    replicas: usize,
    parts_damaged: usize,
    parts_lost: usize,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    eprintln!("{}", version_line());
    // Logs go to stderr, which leaves stdout to the report.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    if !(0.0..=100.0).contains(&cli.loss_pct) {
        bail!("--loss-pct runs from 0 to 100");
    }
    // The simulation has its own thread, so the network can have the rest.
    std::thread::Builder::new()
        .name("sim".into())
        .spawn(move || run(&cli))
        .context("starting the simulation thread")?
        .join()
        .map_err(|_| anyhow!("the simulation thread panicked"))?
}

fn run(cli: &Cli) -> Result<()> {
    let def = activity::find(&cli.activity)
        .ok_or_else(|| anyhow!("no activity or scenario {:?}", cli.activity))?;
    let ticks = cli.ticks.unwrap_or(match def.min_players {
        0 => 1200,
        _ => u32::MAX,
    });
    let mut server = ActivityServer::new(&cli.activity, cli.seed).map_err(|e| anyhow!(e))?;
    if let Some(addr) = cli.metrics {
        let shared = metrics::Shared::default();
        let at = metrics::serve(addr, shared.clone())
            .with_context(|| format!("serving metrics on {addr}"))?;
        eprintln!("metrics at http://{at}/metrics");
        server.publish_to(shared);
    }
    if let Some(addr) = cli.listen {
        return listen(cli, &mut server, addr, ticks);
    }
    let players = server.players();
    let bots = cli.bots.unwrap_or(players).min(players);
    let mut link = BotLink::new(&def.scenario, bots, cli.loss_pct / 100.0, cli.seed)
        .context("no such activity")?;
    let ticks_dropped = if cli.unpaced {
        for _ in 0..ticks {
            if server.closed() {
                break;
            }
            server.tick(&mut link);
        }
        0
    } else {
        clock::run_realtime(&mut server, &mut link, ticks)
    };
    let parts: Vec<PartState> = link
        .last
        .iter()
        .flat_map(|s| &s.replicas)
        .filter_map(|r| match &r.detail {
            Detail::Vehicle(v) => Some(v.parts.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    let round = |x: f64| (x * 100.0).round() / 100.0;
    let t = &server.times;
    let report = Report {
        activity: cli.activity.clone(),
        seed: cli.seed,
        phase: format!("{:?}", server.phase()),
        scores: server.scores(),
        aim_snaps: server.aim_snaps(),
        players,
        bots,
        ticks: t.count(),
        tick_p50_ms: round(t.percentile_ms(50.0)),
        tick_p99_ms: round(t.percentile_ms(99.0)),
        tick_max_ms: round(t.max_ms()),
        ticks_over_budget: t.over_budget(),
        ticks_dropped,
        core_pct: round(t.core_pct()),
        packets: link.packets,
        packets_lost: link.lost,
        inputs_repeated: server.input_stats().iter().map(|s| s.repeated).sum(),
        snapshots: link.snapshots,
        replicas: link.last.as_ref().map_or(0, |s| s.replicas.len()),
        parts_damaged: parts
            .iter()
            .filter(|p| p.attached && p.health < 1.0)
            .count(),
        parts_lost: parts.iter().filter(|p| !p.attached).count(),
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    if let Some(path) = &cli.record {
        let (replay, hashes) = server.finish();
        std::fs::write(path, replay.to_bytes()?)
            .with_context(|| format!("writing {}", path.display()))?;
        let to = path.with_extension("hashes");
        std::fs::write(&to, fate_replay::format_hashes(&hashes))
            .with_context(|| format!("writing {}", to.display()))?;
        eprintln!("recorded {} and {}", path.display(), to.display());
    }
    Ok(())
}

/// Hosts real players over the network until the match closes (FATE-57).
fn listen(
    cli: &Cli,
    server: &mut ActivityServer,
    addr: std::net::SocketAddr,
    ticks: u32,
) -> Result<()> {
    use fate_server_activity::netlink::NetLink;
    let identity = match (&cli.cert, &cli.key) {
        (Some(c), Some(k)) => Some(fate_transport::native::load_identity(c, k)?),
        _ => None,
    };
    let ws = std::net::SocketAddr::new(addr.ip(), addr.port() + 1);
    let mut link = NetLink::listen(addr, Some(ws), identity).context("listening")?;
    link.activity = cli.activity.clone();
    link.seed = cli.seed;
    let t = link.transport();
    eprintln!(
        "listening: WebTransport https://{}/play, WebSocket ws://{}/play-ws, certificate SHA-256 {}",
        t.wt_addr(),
        t.ws_addr().map_or("-".into(), |a| a.to_string()),
        fate_transport::native::hash_hex(&t.cert_hash())
    );
    let dropped = clock::run_realtime(server, &mut link, ticks);
    eprintln!(
        "match over: {:?}, {} ticks dropped",
        server.phase(),
        dropped
    );
    Ok(())
}
