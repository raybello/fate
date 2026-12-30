//! The match report (07b §8, FATE-61): what a finished match sends the meta
//! store, and how it gets there.
//!
//! [`build`] turns the server's [`Standing`]s into a
//! [`MatchResultReport`]. [`deliver`] signs nothing itself. It writes the
//! [`SignedReport`] to the spool, sends it, and retries with exponential
//! backoff while the store cannot be reached ([`Delivery`],
//! `data/match_reports.ron`). Sending twice is safe, because the store keys
//! the report by its match id. So a server killed mid-report, or a store
//! that took the report but lost the reply, needs nothing more than
//! another send, and `fate-tools admin replay-report` makes it from the
//! spool.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use fate_game::activity::ActivityDef;
pub use fate_meta::SignedReport;
use fate_meta::{
    ActivityId, GrantReceipt, LootSourceId, MatchResultReport, MetaError, MetaStore, OriginId,
    PlayerResult,
};
use serde::Deserialize;

use crate::server::Standing;

/// `data/match_reports.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    /// Format version (1).
    pub version: u32,
    /// The wait before the first retry, s.
    pub first_retry_s: f32,
    /// The longest wait between retries, s.
    pub longest_retry_s: f32,
    /// How long to keep trying, s.
    pub give_up_s: f32,
    /// Where reports wait until the store has them.
    pub spool_dir: PathBuf,
}

impl Delivery {
    /// The compiled-in file.
    pub fn load() -> Result<Self, String> {
        let d: Self = ron::from_str(include_str!("../../../data/match_reports.ron"))
            .map_err(|e| format!("data/match_reports.ron: {e}"))?;
        let times = [d.first_retry_s, d.longest_retry_s, d.give_up_s];
        if d.version != 1 || times.iter().any(|t| !t.is_finite() || *t <= 0.0) {
            return Err("data/match_reports.ron: version 1, and times above 0".into());
        }
        Ok(d)
    }

    /// The waits between tries: doubling from `first_retry_s` up to
    /// `longest_retry_s`, while they add up to `give_up_s` or less.
    pub fn waits(&self) -> Vec<Duration> {
        let (mut wait, mut total, mut out) = (self.first_retry_s, 0.0, vec![]);
        while total + wait <= self.give_up_s {
            out.push(Duration::from_secs_f32(wait));
            total += wait;
            wait = (wait * 2.0).min(self.longest_retry_s);
        }
        out
    }
}

/// The report a finished match sends, or `None` if its activity reports
/// nothing (no `results` in its file) or nobody played.
///
/// - **Contribution** is the score times `contribution_per_point`, rounded,
///   and at most `economy.ron`'s `matches.max_contribution`: the store
///   refuses a report with more.
/// - **Placement** is the rules' own if they rank players, else by team
///   score in a team activity (the sum of its
///   players'), else by player score. Equal scores share a placement, and
///   the next one skips: 1, 1, 3.
/// - **Completed** means still connected at the end.
///
/// The vehicle is the one in the player's join token, so the store can mark
/// it wrecked. Part damage is left empty until the server loads players'
/// loadouts from the store. Until then it cannot name the store's items.
pub fn build(
    match_id: u64,
    def: &ActivityDef,
    played_s: u32,
    standings: &[Standing],
) -> Option<MatchResultReport> {
    let results = def.results.as_ref()?;
    if standings.is_empty() {
        return None;
    }
    let team_score = |t: Option<u8>| -> f32 {
        standings
            .iter()
            .filter(|s| s.team == t)
            .map(|s| s.score)
            .sum()
    };
    // Competition ranking: one more than the teams (or players) above.
    let placement = |s: &Standing| -> u16 {
        let above = if def.teams > 0 {
            let mine = team_score(s.team);
            standings
                .iter()
                .filter(|o| team_score(o.team) > mine)
                .map(|o| o.team)
                .collect::<BTreeSet<_>>()
                .len()
        } else {
            standings.iter().filter(|o| o.score > s.score).count()
        };
        1 + above as u16
    };
    let players = standings
        .iter()
        .map(|s| PlayerResult {
            role: s.role.unwrap_or("driver").into(),
            vehicle: s.vehicle,
            team: s.team.unwrap_or(0),
            contribution: ((s.score.max(0.0) * results.contribution_per_point).round() as u32)
                .min(max_contribution()),
            placement: s.placement.map_or_else(|| placement(s), |p| p as u16),
            completed: s.connected,
            wrecked: s.wrecked,
            ..PlayerResult::new(s.token.0, 0)
        })
        .collect();
    Some(MatchResultReport {
        match_id,
        activity: ActivityId::of(&def.id),
        source: LootSourceId::of(&results.loot),
        origin: results.origin.as_deref().map(OriginId::of),
        duration_s: played_s,
        players,
    })
}

/// The most contribution the store takes for one player.
fn max_contribution() -> u32 {
    static MAX: OnceLock<u32> = OnceLock::new();
    *MAX.get_or_init(|| {
        ron::from_str::<fate_meta::EconomyFile>(include_str!("../../../data/economy.ron"))
            .expect("embedded data/economy.ron")
            .matches
            .max_contribution
    })
}

/// Whether trying again could help: the store could not be reached or
/// failed inside. Every other error is the store's answer, and repeating
/// the same report gets the same one.
pub fn retryable(e: &MetaError) -> bool {
    matches!(e, MetaError::Backend(_))
}

/// Where a report goes: any [`MetaStore`], or a test's stand-in that fails
/// on purpose.
pub trait ReportSink {
    /// Sends the report once.
    fn send(&self, signed: &SignedReport) -> Result<Vec<GrantReceipt>, MetaError>;
}

impl<S: MetaStore + ?Sized> ReportSink for S {
    fn send(&self, signed: &SignedReport) -> Result<Vec<GrantReceipt>, MetaError> {
        pollster::block_on(self.report_match_result(&signed.auth, signed.report.clone()))
    }
}

/// Writes `signed` to the spool in `dir` (if any), then sends it, waiting
/// `delivery.waits()` between tries while [`retryable`]. On success the
/// spool file is removed. On failure it stays for
/// `fate-tools admin replay-report`. `sleep` waits; tests pass one that
/// does not.
pub fn deliver(
    store: &dyn ReportSink,
    signed: &SignedReport,
    spool: Option<&Path>,
    delivery: &Delivery,
    sleep: &mut dyn FnMut(Duration),
) -> Result<Vec<GrantReceipt>, MetaError> {
    let file = spool.map(|d| signed.path_in(d));
    if let Some(f) = &file {
        write_atomically(f, &signed.to_bytes())
            .map_err(|e| MetaError::Backend(format!("spool {}: {e}", f.display())))?;
    }
    let mut waits = delivery.waits().into_iter();
    loop {
        match store.send(signed) {
            Ok(receipts) => {
                if let Some(f) = &file {
                    let _ = std::fs::remove_file(f);
                }
                tracing::info!(
                    match_id = signed.report.match_id,
                    players = receipts.len(),
                    "match report delivered"
                );
                return Ok(receipts);
            }
            Err(e) if retryable(&e) => match waits.next() {
                Some(w) => {
                    tracing::warn!(match_id = signed.report.match_id, error = %e, wait_s = w.as_secs_f32(), "match report failed; trying again");
                    sleep(w);
                }
                None => {
                    tracing::error!(match_id = signed.report.match_id, error = %e, "match report undelivered; it stays in the spool");
                    return Err(e);
                }
            },
            Err(e) => {
                tracing::error!(match_id = signed.report.match_id, error = %e, "the store refused the match report");
                return Err(e);
            }
        }
    }
}

fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("bin.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Token;
    use fate_meta::ServerAuth;

    fn standing(slot: usize, team: Option<u8>, score: f32) -> Standing {
        Standing {
            slot,
            token: Token(100 + slot as u64),
            team,
            score,
            connected: slot != 3,
            wrecked: slot == 1,
            vehicle: None,
            role: None,
            placement: None,
        }
    }

    fn def(teams: u8) -> ActivityDef {
        let mut d = fate_game::activity::find("activity.yard_skirmish").expect("yard skirmish");
        d.teams = teams;
        d
    }

    #[test]
    fn teams_place_by_their_total_and_players_by_their_own() {
        let s = [
            standing(0, Some(0), 3.0),
            standing(1, Some(0), 0.0),
            standing(2, Some(1), 2.0),
            standing(3, Some(1), 2.0),
        ];
        let r = build(7, &def(2), 600, &s).expect("a report");
        let places: Vec<u16> = r.players.iter().map(|p| p.placement).collect();
        // Team 1 has 4 points, team 0 has 3.
        assert_eq!(places, [2, 2, 1, 1]);
        let r = build(7, &def(0), 600, &s).expect("a report");
        let places: Vec<u16> = r.players.iter().map(|p| p.placement).collect();
        assert_eq!(places, [1, 4, 2, 2]);
        let p = &r.players[0];
        assert_eq!((p.account, p.contribution, p.completed), (100, 300, true));
        assert!(r.players[1].wrecked && !r.players[3].completed);
        assert_eq!(r.source, LootSourceId::of("activity.scrapyard_brawl"));
        assert_eq!(r.duration_s, 600);
    }

    #[test]
    fn quarry_reports_its_own_loot_and_unscaled_contribution() {
        let quarry = fate_game::activity::find("activity.quarry_rush").expect("Quarry Rush");
        let report = build(7, &quarry, 60, &[standing(0, None, 300.0)]).expect("online result");
        assert_eq!(report.source, LootSourceId::of("activity.quarry_rush"));
        assert_eq!(report.origin, Some(OriginId::of("origin.quarry_born")));
        assert_eq!(report.players[0].contribution, 300);
    }

    #[test]
    fn nothing_to_report_without_results_or_players() {
        let mut d = def(2);
        assert!(build(7, &d, 60, &[]).is_none());
        d.results = None;
        assert!(build(7, &d, 60, &[standing(0, Some(0), 1.0)]).is_none());
    }

    #[test]
    fn retries_double_up_to_the_longest_and_stop_at_ten_minutes() {
        let d = Delivery::load().expect("data/match_reports.ron");
        let w: Vec<f32> = d.waits().iter().map(Duration::as_secs_f32).collect();
        assert_eq!(&w[..7], &[1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 60.0]);
        let total: f32 = w.iter().sum();
        assert!(total <= 600.0 && total > 540.0, "{total} s of waiting");
    }

    #[test]
    fn a_spooled_report_reads_back() {
        let r = build(9, &def(2), 60, &[standing(0, Some(0), 1.0)]).unwrap();
        let s = SignedReport {
            auth: ServerAuth {
                server_id: 4,
                signature: vec![1; 64],
            },
            report: r,
        };
        assert_eq!(SignedReport::from_bytes(&s.to_bytes()), Ok(s.clone()));
        assert!(SignedReport::from_bytes(b"something else").is_err());
        let mut v2 = s.to_bytes();
        v2[8] = 2;
        assert!(
            SignedReport::from_bytes(&v2)
                .unwrap_err()
                .contains("version 2")
        );
    }
}
