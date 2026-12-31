//! The activity server binary. Its players are bots in its own process
//! (FATE-56), or real clients with `--listen` (FATE-57).
//!
//! ```text
//! fate-server-activity --activity server.yard30 --ticks 3600             # paced at 60 Hz
//! fate-server-activity --activity activity.yard_skirmish --metrics 127.0.0.1:9100
//! fate-server-activity --unpaced --record yard.fatereplay                # as fast as it runs
//! fate-sim-run --replay yard.fatereplay --check yard.hashes              # check the log
//! fate-server-activity --activity activity.yard_skirmish --match-id 7 --orchestrator-key HEX \
//!     --server-id 4 --key activity.key --meta-url http://127.0.0.1:3010 --meta-db fate-meta
//! ```
//!
//! With `--match-id`, `--server-id` and `--key`, the server reports the
//! match's result at its end (FATE-61): to the meta store with `--meta-url`
//! and `--meta-db`, retrying for 10 minutes, and to the spool in any case
//! until the store has it (`data/match_reports.ron`).

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use clap::Parser;
use fate_game::activity;
use fate_game::replicate::{Detail, PartState};
use fate_meta::{ServerRole, signing};
use fate_meta_spacetime::{ServerKey, SpacetimeStore};
use fate_server_activity::door::Door;
use fate_server_activity::loopback::BotLink;
use fate_server_activity::report::{self, Delivery, SignedReport};
use fate_server_activity::summary::{self, Summary};
use fate_server_activity::{ActivityServer, clock, metrics, upload, version_line};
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
    /// The match this instance hosts, with --orchestrator-key. Its players
    /// need a join token, so no bots fill it unless --bots says so.
    #[arg(long, requires = "orchestrator_key")]
    match_id: Option<u64>,
    /// Public key of the orchestrator that signs the join tokens, 64
    /// hexadecimal digits.
    #[arg(long, value_name = "HEX", requires = "match_id", value_parser = parse_key)]
    orchestrator_key: Option<[u8; 32]>,
    /// Players on their way: the match starts once they are all here.
    #[arg(long)]
    players: Option<usize>,
    /// Bot players; every slot when not given.
    #[arg(long)]
    bots: Option<usize>,
    /// Share of the bots' input packets to lose, %.
    #[arg(long, default_value_t = 0.0)]
    loss_pct: f32,
    /// Run as fast as possible instead of at 60 Hz.
    #[arg(long)]
    unpaced: bool,
    /// When a bot match closes, start the next one in the same process
    /// (seed + 1, + 2, ...) until --ticks have run: the soak of an activity
    /// whose match ends sooner (FATE-67 row 8).
    #[arg(long, requires = "ticks", conflicts_with_all = ["listen", "match_id", "record", "tick_log", "metrics"])]
    rematch: bool,
    /// Write every tick's wall and CPU time in ms and its boosted vehicles.
    #[arg(long, value_name = "FILE")]
    tick_log: Option<PathBuf>,
    /// Write the match as a replay, with its hashes next to it as `.hashes`.
    /// An activity (not a bare scenario) writes a match replay, which also
    /// holds its joins, leaves and checkpoints (FATE-64): check it with
    /// `fate-tools replay verify`.
    #[arg(long, value_name = "REPLAY")]
    record: Option<PathBuf>,
    /// Host real players (FATE-57): WebTransport on this address, the
    /// WebSocket fallback on the next port. With `--bots N`, N in-process
    /// bots take the first slots and players the rest (FATE-63). Only players
    /// with a join token for --match-id get in; without that flag, anyone
    /// does.
    #[arg(long, value_name = "ADDR")]
    listen: Option<std::net::SocketAddr>,
    /// TLS certificate for --listen (PEM; tools/dev/certs.sh makes a dev
    /// one). A fresh self-signed one when not given.
    #[arg(long, value_name = "PEM")]
    cert: Option<PathBuf>,
    /// Its key (PEM).
    #[arg(long, value_name = "PEM", requires = "cert")]
    cert_key: Option<PathBuf>,
    /// This server's `server_key` id, which signs the match report.
    #[arg(long, requires = "key")]
    server_id: Option<u32>,
    /// File holding this server's secret key, 64 hexadecimal digits.
    #[arg(long, value_name = "FILE", requires = "server_id")]
    key: Option<PathBuf>,
    /// The meta store the report goes to (SpacetimeDB's address).
    #[arg(long, value_name = "URL", requires = "meta_db")]
    meta_url: Option<String>,
    /// The meta store's database.
    #[arg(long, value_name = "DB", requires = "meta_url")]
    meta_db: Option<String>,
    /// Where undelivered reports wait (default: data/match_reports.ron's).
    #[arg(long, value_name = "DIR")]
    spool: Option<PathBuf>,
}

/// The run report, one JSON object on stdout.
#[derive(Serialize)]
struct Report {
    activity: String,
    seed: u64,
    phase: String,
    scores: Vec<f32>,
    aim_snaps: u64,
    /// Matches played, one after another with --rematch; the phase, scores,
    /// standings and parts are the last one's, the tick times all of them.
    matches: u32,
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
    /// What each player did, best first: a playtest's balance table.
    standings: Vec<summary::PlayerLine>,
    /// What happened to the match report: delivered, spooled, refused or
    /// none (FATE-61).
    match_report: String,
    /// The replay's size, bytes, with --record.
    replay_bytes: usize,
    /// The match log's checkpoints, µs per tick on average (FATE-64).
    checkpoint_us_per_tick: f64,
    /// Where the match replay went in object storage, or why not (FATE-64).
    replay_upload: String,
    /// Quarry Rush's ledger, in a Quarry Rush scene.
    quarry: Option<QuarryReport>,
}

/// Quarry Rush's ledger at the end of the run.
#[derive(Serialize)]
struct QuarryReport {
    quota: f32,
    delivered: f32,
    dug_m3: f32,
    mined: f32,
    kills: u32,
    waves: u32,
    respawns: u32,
}

fn parse_key(hex: &str) -> Result<[u8; 32], String> {
    let mut key = [0; 32];
    if hex.len() != 64 || !hex.is_ascii() {
        return Err("a key has 64 hexadecimal digits".into());
    }
    for (i, b) in key.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(key)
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
    if let Some(n) = cli.players {
        server.expect_players(n);
    }
    let door = match (cli.match_id, &cli.orchestrator_key) {
        (Some(id), Some(key)) => {
            tracing::info!(match_id = id, "waiting for players with join tokens");
            Some(Door::new(id, key, def.teams > 0).context("--orchestrator-key")?)
        }
        _ => None,
    };
    if cli.record.is_some() && def.min_players > 0 {
        let config = fate_core::hash::state_hash(format!("{def:?}").as_bytes());
        server.record_match(cli.match_id.unwrap_or(0), &def.id, config);
    }
    if let Some(addr) = cli.metrics {
        let shared = metrics::Shared::default();
        let at = metrics::serve(addr, shared.clone())
            .with_context(|| format!("serving metrics on {addr}"))?;
        eprintln!("metrics at http://{at}/metrics");
        server.publish_to(shared);
    }
    if cli.tick_log.is_some() {
        server.times.keep_log();
    }
    if let Some(addr) = cli.listen {
        let dropped = listen(cli, &mut server, &def.scenario, addr, door, ticks)?;
        let sent = send_report(cli, &server);
        eprintln!("match report: {sent}");
        let summary = Summary::new(&server, &cli.activity, cli.seed, dropped, sent);
        println!("{}", serde_json::to_string_pretty(&summary)?);
        // A network match is recorded and uploaded like a bot match (FATE-64).
        let (_, upload) = record(cli, server)?;
        eprintln!("replay upload: {upload}");
        return Ok(());
    }
    let players = server.players();
    let bots = match (cli.bots, cli.match_id) {
        (Some(n), _) => n.min(players),
        (None, Some(_)) => 0,
        (None, None) => players,
    };
    let loss = cli.loss_pct / 100.0;
    let mut link = bot_link(&server, &def.scenario, bots, loss, cli.seed)?;
    // The matches before this one, with --rematch.
    let mut past = clock::TickTimes::default();
    let mut matches = 1u32;
    let mut ticks_dropped = 0;
    loop {
        let left = ticks.saturating_sub(u32::try_from(past.count() + server.times.count())?);
        ticks_dropped += if cli.unpaced {
            for _ in 0..left {
                if server.closed() {
                    break;
                }
                server.poll_tick(&mut link);
            }
            0
        } else {
            clock::run_realtime(&mut server, &mut link, left)
        };
        if !(cli.rematch
            && server.closed()
            && past.count() + server.times.count() < u64::from(ticks))
        {
            break;
        }
        past.merge(&server.times);
        let seed = cli.seed + u64::from(matches);
        matches += 1;
        tracing::info!(
            matches,
            seed,
            ticks = past.count(),
            "match closed: the next one starts"
        );
        server = ActivityServer::new(&cli.activity, seed).map_err(|e| anyhow!(e))?;
        if let Some(n) = cli.players {
            server.expect_players(n);
        }
        link = bot_link(&server, &def.scenario, bots, loss, seed)?;
    }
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
    past.merge(&server.times);
    let t = &past;
    let report = Report {
        activity: cli.activity.clone(),
        seed: cli.seed,
        phase: format!("{:?}", server.phase()),
        scores: server.scores(),
        aim_snaps: server.aim_snaps(),
        matches,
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
        standings: summary::players(&server),
        match_report: String::new(),
        replay_bytes: 0,
        replay_upload: String::new(),
        checkpoint_us_per_tick: round(
            server.checkpoint_time.as_secs_f64() * 1e6 / t.count().max(1) as f64,
        ),
        quarry: server
            .host()
            .app
            .world
            .get_resource::<fate_game::quarry::QuarryRun>()
            .map(|r| {
                let m = r.metrics.values();
                QuarryReport {
                    quota: r.quota,
                    delivered: r.delivered,
                    dug_m3: m.clone().map(|m| m.dug_m3).sum(),
                    mined: m.clone().map(|m| m.mined).sum(),
                    kills: m.map(|m| m.kills).sum(),
                    waves: r.waves,
                    respawns: r.respawns,
                }
            }),
    };
    let mut report = report;
    // The match report goes before the recording ends: finishing consumes the server.
    report.match_report = send_report(cli, &server);
    (report.replay_bytes, report.replay_upload) = record(cli, server)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

/// The bots' link for a server: a scene whose bots read the world lends
/// them to it.
fn bot_link(
    server: &ActivityServer,
    scenario: &str,
    bots: usize,
    loss: f32,
    seed: u64,
) -> Result<BotLink> {
    let live = server
        .host()
        .app
        .world
        .get_resource::<activity::BotInputs>()
        .cloned();
    match live {
        Some(live) => BotLink::live(scenario, live, bots, loss, seed),
        None => BotLink::new(scenario, bots, loss, seed),
    }
    .context("no such activity")
}

/// Writes the tick times to `--tick-log` and the match to `--record`, if
/// given, and uploads the replay of a match. Returns the replay's size, bytes,
/// and what became of the upload.
fn record(cli: &Cli, server: ActivityServer) -> Result<(usize, String)> {
    if let Some(path) = &cli.tick_log {
        let lines: String = server
            .times
            .log()
            .iter()
            .map(|c| {
                let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
                format!("{:.4},{:.4},{}\n", ms(c.wall), ms(c.cpu), c.boosted)
            })
            .collect();
        std::fs::write(path, lines).with_context(|| format!("writing {}", path.display()))?;
    }
    let recorded = match &cli.record {
        Some(_) => {
            let (replay, hashes) = server.finish();
            Some((replay.to_bytes()?, hashes))
        }
        None => None,
    };
    let size = recorded.as_ref().map_or(0, |(b, _)| b.len());
    let def = activity::find(&cli.activity);
    let upload = match (&recorded, upload::ObjectStore::from_env()) {
        (None, _) => "none: no --record".into(),
        (Some(_), _) if def.as_ref().is_none_or(|d| d.min_players == 0) => {
            "none: not a match".into()
        }
        (Some(_), None) => "none: FATE_S3_ENDPOINT is not set".into(),
        (Some((bytes, _)), Some(store)) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let key = upload::replay_key(&cli.activity, now, cli.match_id.unwrap_or(0));
            match store.put(&key, bytes, "application/zstd") {
                Ok(()) => format!("uploaded: {}/{key}", store.bucket),
                Err(e) => {
                    tracing::error!(%key, "replay upload failed: {e}");
                    format!("failed: {e}")
                }
            }
        }
    };
    if let (Some(path), Some((bytes, hashes))) = (&cli.record, recorded) {
        std::fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))?;
        let to = path.with_extension("hashes");
        std::fs::write(&to, fate_replay::format_hashes(&hashes))
            .with_context(|| format!("writing {}", to.display()))?;
        eprintln!("recorded {} and {}", path.display(), to.display());
    }
    Ok((size, upload))
}

/// Bots' connections are numbered from here, clear of the transport's.
const BOT_CONNS: u64 = 1 << 48;

/// In-process bots in the first slots, and real players over the network
/// in the rest.
struct WithBots {
    net: fate_server_activity::netlink::NetLink,
    bots: Option<BotLink>,
    scratch: Vec<fate_server_activity::LinkEvent>,
}

impl fate_server_activity::Link for WithBots {
    fn receive(&mut self, out: &mut Vec<fate_server_activity::LinkEvent>) {
        use fate_server_activity::LinkEvent;
        use fate_server_activity::link::ConnId;
        if let Some(b) = &mut self.bots {
            self.scratch.clear();
            b.receive(&mut self.scratch);
            let bot = |c: ConnId| ConnId(c.0 | BOT_CONNS);
            out.extend(self.scratch.drain(..).map(|e| match e {
                LinkEvent::Join { conn, pass } => LinkEvent::Join {
                    conn: bot(conn),
                    pass: fate_server_activity::session::Pass {
                        token: fate_server_activity::session::Token(pass.token.0 | BOT_CONNS),
                        ..pass
                    },
                },
                LinkEvent::Lost(c) => LinkEvent::Lost(bot(c)),
                LinkEvent::Input(c, p) => LinkEvent::Input(bot(c), p),
            }));
        }
        self.net.receive(out);
    }

    fn reply(
        &mut self,
        conn: fate_server_activity::link::ConnId,
        reply: fate_server_activity::link::Reply,
    ) {
        if conn.0 & BOT_CONNS == 0 {
            self.net.reply(conn, reply);
        } else if let Some(b) = &mut self.bots {
            // A bot learns its slot here: teams may seat it anywhere.
            let conn = fate_server_activity::link::ConnId(conn.0 & !BOT_CONNS);
            b.reply(conn, reply);
        }
    }

    fn send(&mut self, snapshot: &std::sync::Arc<fate_server_activity::Snapshot>) {
        if let Some(b) = &mut self.bots {
            b.send(snapshot);
        }
        self.net.send(snapshot);
    }

    fn traffic(&self) -> fate_server_activity::link::Traffic {
        self.net.traffic()
    }
}

/// Hosts real players over the network until the match closes (FATE-57), and
/// returns the ticks it dropped.
fn listen(
    cli: &Cli,
    server: &mut ActivityServer,
    scenario: &str,
    addr: std::net::SocketAddr,
    door: Option<Door>,
    ticks: u32,
) -> Result<u32> {
    use fate_server_activity::netlink::NetLink;
    let identity = match (&cli.cert, &cli.cert_key) {
        (Some(c), Some(k)) => Some(fate_transport::native::load_identity(c, k)?),
        _ => None,
    };
    // Any free port for both when the port is 0.
    let ws_port = match addr.port() {
        0 => 0,
        p => p
            .checked_add(1)
            .context("--listen needs a port below 65535")?,
    };
    let ws = std::net::SocketAddr::new(addr.ip(), ws_port);
    let mut link = NetLink::listen(addr, Some(ws), identity).context("listening")?;
    link.activity = cli.activity.clone();
    link.seed = cli.seed;
    match door {
        Some(d) => link.set_door(d),
        None => tracing::warn!("no --match-id: anyone who reaches this address can play"),
    }
    let t = link.transport();
    eprintln!(
        "listening: WebTransport https://{}/play, WebSocket ws://{}/play-ws, certificate SHA-256 {}",
        t.wt_addr(),
        t.ws_addr().map_or("-".into(), |a| a.to_string()),
        fate_transport::native::hash_hex(&t.cert_hash())
    );
    // Bots join first, so they take slots 0..N; players get the rest.
    let bots = cli
        .bots
        .unwrap_or(0)
        .min(server.players().saturating_sub(1));
    let live = server
        .host()
        .app
        .world
        .get_resource::<activity::BotInputs>()
        .cloned();
    let bots = (bots > 0)
        .then(|| match live {
            Some(live) => BotLink::live(scenario, live, bots, cli.loss_pct / 100.0, cli.seed),
            None => BotLink::new(scenario, bots, cli.loss_pct / 100.0, cli.seed),
        })
        .flatten();
    if let Some(b) = &bots {
        eprintln!("{} bots in the first slots", b.bots());
    }
    let mut both = WithBots {
        net: link,
        bots,
        scratch: Vec::new(),
    };
    let dropped = clock::run_realtime(server, &mut both, ticks);
    let link = both.net;
    eprintln!(
        "match over: {:?}, {} ticks dropped",
        server.phase(),
        dropped
    );
    link.close("match over");
    Ok(dropped)
}

/// Builds, signs and delivers the match report (FATE-61), and says what
/// became of it.
fn send_report(cli: &Cli, server: &ActivityServer) -> String {
    let Some(match_id) = cli.match_id else {
        return "none: no match".into();
    };
    let Some(def) = activity::find(&cli.activity) else {
        return "none: no activity".into();
    };
    let Some(report) = report::build(match_id, &def, server.played_s(), &server.standings()) else {
        return "none: nothing to report".into();
    };
    let (Some(server_id), Some(key)) = (cli.server_id, &cli.key) else {
        tracing::warn!(
            match_id,
            "no --server-id and --key: the match report is not sent"
        );
        return "none: no server key".into();
    };
    let secret = match std::fs::read_to_string(key)
        .map_err(|e| e.to_string())
        .and_then(|t| parse_key(t.trim()))
    {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(match_id, "--key {}: {e}", key.display());
            return format!("none: bad key ({e})");
        }
    };
    let key = ServerKey::from_secret(server_id, ServerRole::Activity, secret);
    let signed = SignedReport {
        auth: key.sign(&signing::report_match_result(&report)),
        report,
    };
    let delivery = match Delivery::load() {
        Ok(d) => d,
        Err(e) => return format!("none: {e}"),
    };
    let spool = cli
        .spool
        .clone()
        .unwrap_or_else(|| delivery.spool_dir.clone());
    let (Some(url), Some(db)) = (&cli.meta_url, &cli.meta_db) else {
        return match std::fs::create_dir_all(&spool)
            .and_then(|_| std::fs::write(signed.path_in(&spool), signed.to_bytes()))
        {
            Ok(()) => format!("spooled: {}", signed.path_in(&spool).display()),
            Err(e) => format!("none: spool {}: {e}", spool.display()),
        };
    };
    let store = SpacetimeStore::new(url, db);
    let sent = report::deliver(
        &store,
        &signed,
        Some(&spool),
        &delivery,
        &mut std::thread::sleep,
    );
    match sent {
        Ok(r) => format!("delivered: {} players", r.len()),
        Err(e) if report::retryable(&e) => {
            format!("spooled: {} ({e})", signed.path_in(&spool).display())
        }
        Err(e) => format!("refused: {e}"),
    }
}
