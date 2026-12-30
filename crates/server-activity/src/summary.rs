//! What a finished match looked like, as JSON on standard output: the
//! server's tick times and what each player did. The playtest host
//! (`scripts/playtest-host.sh`) makes its balance tables from it.

use serde::Serialize;

use crate::server::ActivityServer;

/// A finished match with real players.
#[derive(Serialize)]
pub struct Summary {
    /// The activity's id.
    pub activity: String,
    /// The world's seed.
    pub seed: u64,
    /// The phase it ended in.
    pub phase: String,
    /// Ticks run.
    pub ticks: u64,
    /// CPU time of a tick, ms.
    pub tick_p50_ms: f64,
    /// Its 99th percentile, ms.
    pub tick_p99_ms: f64,
    /// The longest, ms.
    pub tick_max_ms: f64,
    /// Ticks over 16.67 ms.
    pub ticks_over_budget: u64,
    /// Ticks the server skipped because it was late.
    pub ticks_dropped: u32,
    /// What happened to the match report.
    pub match_report: String,
    /// What each player did.
    pub standings: Vec<PlayerLine>,
}

impl Summary {
    /// Sums `server` up.
    pub fn new(
        server: &ActivityServer,
        activity: &str,
        seed: u64,
        ticks_dropped: u32,
        match_report: String,
    ) -> Self {
        let round = |x: f64| (x * 100.0).round() / 100.0;
        let t = &server.times;
        Self {
            activity: activity.into(),
            seed,
            phase: format!("{:?}", server.phase()),
            ticks: t.count(),
            tick_p50_ms: round(t.percentile_ms(50.0)),
            tick_p99_ms: round(t.percentile_ms(99.0)),
            tick_max_ms: round(t.max_ms()),
            ticks_over_budget: t.over_budget(),
            ticks_dropped,
            match_report,
            standings: players(server),
        }
    }
}

/// One player's line.
#[derive(Serialize)]
pub struct PlayerLine {
    /// Their slot.
    pub slot: usize,
    /// Their account in the meta store.
    pub account: u64,
    /// Their team, if the activity has teams.
    pub team: Option<u8>,
    /// The role they played, if the activity has roles.
    pub role: Option<&'static str>,
    /// The rules' score. In Brawl and Quarry Rush that is the contribution,
    /// before the store's cap.
    pub score: f32,
    /// Still connected at the end.
    pub connected: bool,
    /// Their own vehicle was wrecked.
    pub wrecked: bool,
    /// The numbers behind the score, in the activities that keep them.
    pub metrics: Option<serde_json::Value>,
}

/// Every seated player's line, highest score first.
pub fn players(server: &ActivityServer) -> Vec<PlayerLine> {
    let mut lines: Vec<PlayerLine> = server
        .standings()
        .iter()
        .map(|s| PlayerLine {
            slot: s.slot,
            account: s.token.0,
            team: s.team,
            role: server.role(s.slot),
            score: s.score,
            connected: s.connected,
            wrecked: s.wrecked,
            metrics: server.metrics(s.slot),
        })
        .collect();
    lines.sort_by(|a, b| b.score.total_cmp(&a.score));
    lines
}
