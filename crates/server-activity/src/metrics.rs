//! `/metrics` in the Prometheus text format, on a thread of its own.
//!
//! The simulation publishes a [`Sample`] once a second and never waits for a
//! reader.

use std::fmt::Write as _;
use std::io::{self, Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::clock::TickTimes;
use crate::link::Traffic;

/// What the server reports.
#[derive(Clone, Debug, Default)]
pub struct Sample {
    /// The phase's name.
    pub phase: &'static str,
    /// Players connected.
    pub players: usize,
    /// Slots kept for players who dropped.
    pub held: usize,
    /// Tick times so far.
    pub times: TickTimes,
    /// Bytes on the wire so far.
    pub traffic: Traffic,
    /// Inputs that missed their tick.
    pub inputs_late: u64,
    /// Ticks run on a repeated input.
    pub inputs_repeated: u64,
    /// Aim snaps logged.
    pub aim_snaps: u64,
}

/// Where the simulation leaves its latest sample.
#[derive(Clone, Default)]
pub struct Shared(Arc<Mutex<Sample>>);

impl Shared {
    /// Publishes `s`, unless a reader is copying the last one right now.
    pub fn publish(&self, s: Sample) {
        if let Ok(mut to) = self.0.try_lock() {
            *to = s;
        }
    }

    fn read(&self) -> Sample {
        self.0.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// Upper edges of the tick-time histogram, ms.
const EDGES_MS: [f64; 9] = [1.0, 2.0, 4.0, 6.0, 8.0, 10.0, 12.0, 16.6, 33.3];

/// `s` as a Prometheus page.
pub fn render(s: &Sample) -> String {
    let mut o = String::new();
    let mut one = |name: &str, kind: &str, help: &str, value: &dyn std::fmt::Display| {
        let _ = writeln!(
            o,
            "# HELP {name} {help}\n# TYPE {name} {kind}\n{name} {value}"
        );
    };
    let t = &s.times;
    one("fate_players", "gauge", "Players connected.", &s.players);
    one(
        "fate_players_held",
        "gauge",
        "Slots kept for players who dropped.",
        &s.held,
    );
    one(
        "fate_tick_p50_ms",
        "gauge",
        "Median tick time since the start.",
        &t.percentile_ms(50.0),
    );
    one(
        "fate_tick_p99_ms",
        "gauge",
        "99th percentile tick time since the start.",
        &t.percentile_ms(99.0),
    );
    one(
        "fate_ticks_over_budget_total",
        "counter",
        "Ticks longer than 1/60 s.",
        &t.over_budget(),
    );
    one(
        "fate_sim_cpu_ratio",
        "gauge",
        "Simulation thread time as a share of one core at 60 Hz.",
        &(t.core_pct() / 100.0),
    );
    if let Some(cpu) = process_cpu_seconds() {
        one(
            "process_cpu_seconds_total",
            "counter",
            "User and system CPU time of the process.",
            &cpu,
        );
    }
    one(
        "fate_bytes_in_total",
        "counter",
        "Bytes received from players.",
        &s.traffic.bytes_in,
    );
    one(
        "fate_bytes_out_total",
        "counter",
        "Bytes sent to players.",
        &s.traffic.bytes_out,
    );
    one(
        "fate_snapshots_skipped_total",
        "counter",
        "Snapshots not sent because the player's last one was still being written.",
        &s.traffic.snapshots_skipped,
    );
    one(
        "fate_inputs_late_total",
        "counter",
        "Input frames that arrived after their tick, repeats included.",
        &s.inputs_late,
    );
    one(
        "fate_inputs_repeated_total",
        "counter",
        "Player ticks run on a repeated input.",
        &s.inputs_repeated,
    );
    one(
        "fate_aim_snaps_total",
        "counter",
        "Aims logged for turning too fast.",
        &s.aim_snaps,
    );
    let _ = writeln!(
        o,
        "# HELP fate_phase The match's phase.\n# TYPE fate_phase gauge\nfate_phase{{phase=\"{}\"}} 1",
        s.phase
    );
    let name = "fate_tick_seconds";
    let _ = writeln!(o, "# HELP {name} Tick time.\n# TYPE {name} histogram");
    for e in EDGES_MS {
        let _ = writeln!(
            o,
            "{name}_bucket{{le=\"{}\"}} {}",
            (e * 10.0).round() / 1e4,
            t.count_within_ms(e)
        );
    }
    let _ = writeln!(
        o,
        "{name}_bucket{{le=\"+Inf\"}} {}\n{name}_sum {}\n{name}_count {}",
        t.count(),
        t.total_s(),
        t.count()
    );
    o
}

/// CPU time of this process. Linux only: it reads `/proc`, where times are
/// in the kernel's fixed 1/100 s units.
fn process_cpu_seconds() -> Option<f64> {
    parse_stat(&std::fs::read_to_string("/proc/self/stat").ok()?)
}

fn parse_stat(stat: &str) -> Option<f64> {
    // The second field is the program's name in brackets and may hold
    // spaces. After it, user and system time are the 12th and 13th.
    let mut f = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let user: u64 = f.next()?.parse().ok()?;
    let system: u64 = f.next()?.parse().ok()?;
    Some((user + system) as f64 / 100.0)
}

/// Serves `shared` at `http://<addr>/metrics` until the process exits.
/// Returns the address bound, which matters for port 0.
pub fn serve(addr: impl ToSocketAddrs, shared: Shared) -> io::Result<SocketAddr> {
    let listener = TcpListener::bind(addr)?;
    let bound = listener.local_addr()?;
    std::thread::Builder::new()
        .name("metrics".into())
        .spawn(move || {
            for conn in listener.incoming().flatten() {
                // A scraper that hangs up early is no problem of ours.
                let _ = answer(conn, &shared);
            }
        })?;
    Ok(bound)
}

/// Longest request read, bytes. A scraper's is a few hundred.
const MAX_REQUEST: usize = 8192;

fn answer(mut conn: TcpStream, shared: &Shared) -> io::Result<()> {
    // One slow client must not keep the others waiting for long.
    let limit = Some(Duration::from_secs(1));
    conn.set_read_timeout(limit)?;
    conn.set_write_timeout(limit)?;
    let mut request = Vec::new();
    let mut chunk = [0; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = conn.read(&mut chunk)?;
        if n == 0 || request.len() + n > MAX_REQUEST {
            return Ok(());
        }
        request.extend_from_slice(&chunk[..n]);
    }
    let (status, body) = if request.starts_with(b"GET /metrics ") {
        ("200 OK", render(&shared.read()))
    } else {
        ("404 Not Found", "see /metrics\n".to_string())
    };
    write!(
        conn,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; version=0.0.4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(addr: SocketAddr, path: &str) -> String {
        let mut c = TcpStream::connect(addr).expect("connects");
        write!(c, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").expect("asks");
        let mut s = String::new();
        c.read_to_string(&mut s).expect("answers");
        s
    }

    #[test]
    fn a_scraper_reads_the_latest_sample() {
        let shared = Shared::default();
        let addr = serve("127.0.0.1:0", shared.clone()).expect("binds");
        let mut s = Sample {
            phase: "running",
            players: 7,
            traffic: Traffic {
                bytes_in: 11,
                bytes_out: 22,
                snapshots_skipped: 3,
            },
            ..Default::default()
        };
        s.times.record(Duration::from_micros(4_050).into());
        s.times.record(Duration::from_millis(20).into());
        shared.publish(s);
        let page = get(addr, "/metrics");
        assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
        for line in [
            "fate_players 7",
            "fate_phase{phase=\"running\"} 1",
            "fate_bytes_in_total 11",
            "fate_bytes_out_total 22",
            "fate_snapshots_skipped_total 3",
            "fate_ticks_over_budget_total 1",
            "fate_tick_seconds_bucket{le=\"0.006\"} 1",
            "fate_tick_seconds_bucket{le=\"+Inf\"} 2",
            "fate_tick_seconds_count 2",
        ] {
            assert!(page.lines().any(|l| l == line), "no {line:?} in\n{page}");
        }
        assert!(get(addr, "/").starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn cpu_time_is_read_past_a_program_name_with_spaces() {
        let stat = "42 (a b) c) S 1 1 1 0 -1 4 10 0 0 0 250 50 0 0 20 0 3 0 9";
        assert_eq!(parse_stat(stat), Some(3.0));
    }
}
