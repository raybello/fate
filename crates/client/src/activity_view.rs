//! The activity HUD from the server's activity record (FATE-62, FATE-63):
//! turns the read-only [`ActivityState`] a networked client holds into the
//! plain [`ActivityHud`] `fate-ui` draws. Presentation only.

use fate_core::TICK_HZ;
use fate_net::activity::{ActivityPhase, ActivityState};
use fate_ui::activity::{
    ActivityHud, BoardRow, KillLine, MatchPhase, RoleLine, TeamLine, WaveLine,
};

/// A player's name on the HUD. The record carries slots only, so a slot
/// reads as "Player N" until FATE-99's display names reach the match.
pub fn player_name(slot: u8) -> String {
    format!("Player {}", u32::from(slot) + 1)
}

/// A role's name from its data id: `"digger"` → "Digger".
pub fn role_name(id: &str) -> String {
    let mut c = id.chars();
    match c.next() {
        Some(f) => f
            .to_uppercase()
            .chain(c.map(|c| if c == '_' { ' ' } else { c }))
            .collect(),
        None => String::new(),
    }
}

/// The result line of an outcome id, and whether it is good news.
pub fn outcome_line(id: &str) -> (String, bool) {
    match id {
        "win" => ("Quota met".into(), true),
        "partial" => ("Partial haul".into(), true),
        "consolation" => ("Quota missed".into(), false),
        other => (role_name(other), true),
    }
}

/// What to show for `state`, for the local player in `me`, at server tick
/// `tick` (the client's estimate).
pub fn activity_hud(
    state: &ActivityState,
    me: Option<u8>,
    tick: f64,
    time: f32,
    board_open: bool,
) -> ActivityHud {
    let hz = TICK_HZ as f64;
    let now = tick.max(0.0);
    let secs = |at: u32| ((f64::from(at) - now) / hz).max(0.0) as f32;
    let mine = me.and_then(|s| state.player(s));
    let my_team = mine.and_then(|p| p.team);
    let friendly = |slot: u8| match (my_team, state.player(slot).and_then(|p| p.team)) {
        (Some(a), Some(b)) => a == b,
        // No teams: everyone else is a rival, you are yourself.
        _ => Some(slot) == me,
    };
    let def = fate_game::activity::find(&state.activity);
    let title = def
        .as_ref()
        .map_or_else(|| state.activity.clone(), |d| d.name.clone());
    // Quarry Rush's quota is ore, and its waves are the Hollow.
    let quarry = def.as_ref().is_some_and(|d| d.quarry.is_some());
    let (quota_unit, enemy) = if quarry {
        ("Ore", "Hollow")
    } else {
        ("Quota", "Enemy")
    };
    let mut roles: Vec<RoleLine> = Vec::new();
    for p in &state.players {
        let Some(role) = &p.role else { continue };
        if my_team.is_some() && p.team != my_team {
            continue;
        }
        match roles.iter_mut().find(|r| r.id == *role) {
            Some(r) => r.count += 1,
            None => roles.push(RoleLine {
                id: role.clone(),
                name: role_name(role),
                count: 1,
                mine: false,
            }),
        }
    }
    if let Some(r) = mine.and_then(|p| p.role.as_ref()) {
        for line in &mut roles {
            line.mine = line.id == *r;
        }
    }
    let result = match state.phase {
        ActivityPhase::Ended | ActivityPhase::Closed => {
            match (state.outcome.as_deref(), state.winner_team, my_team) {
                (Some(o), _, _) => Some(outcome_line(o)),
                (None, Some(w), Some(t)) => Some(if w == t {
                    ("Victory".into(), true)
                } else {
                    ("Defeat".into(), false)
                }),
                (None, None, Some(_)) => Some(("Draw".into(), false)),
                _ => Some(("Match over".into(), true)),
            }
        }
        _ => None,
    };
    ActivityHud {
        title,
        phase: match state.phase {
            ActivityPhase::Lobby => MatchPhase::Lobby,
            ActivityPhase::Countdown => MatchPhase::Countdown,
            ActivityPhase::Running => MatchPhase::Running,
            ActivityPhase::Ended | ActivityPhase::Closed => MatchPhase::Ended,
        },
        seconds_left: state.phase_until.map(secs),
        teams: state
            .teams
            .iter()
            .map(|t| TeamLine {
                team: t.team,
                score: t.score,
                mine: Some(t.team) == my_team,
            })
            .collect(),
        to_win: state.field("to_win"),
        quota: state
            .quota
            .map(|q| (q.done, q.target, quota_unit.to_string())),
        wave: state.wave.map(|w| WaveLine {
            started: w.started,
            next_in_s: w.next_at.map(secs),
            warning: w.warning(now as u32),
            alive: w.alive,
            enemy: enemy.into(),
        }),
        my_score: (!roles.is_empty())
            .then_some(mine.map(|p| p.contribution))
            .flatten(),
        roles,
        feed: state
            .feed
            .iter()
            .map(|k| KillLine {
                by: k.by.map(player_name),
                by_friendly: k.by.is_some_and(friendly),
                victim: player_name(k.victim),
                victim_friendly: friendly(k.victim),
                mine: me.is_some_and(|m| Some(m) == k.by || m == k.victim),
                age_s: ((now - f64::from(k.tick)) / hz).max(0.0) as f32,
            })
            .collect(),
        board: state
            .standings()
            .into_iter()
            .map(|p| BoardRow {
                name: player_name(p.slot),
                team: p.team,
                role: p.role.as_deref().map(role_name),
                kills: p.kills,
                deaths: p.deaths,
                score: p.contribution,
                me: Some(p.slot) == me,
                connected: p.connected,
            })
            .collect(),
        board_open,
        result_good: result.as_ref().is_some_and(|r| r.1),
        result: result.map(|r| r.0),
        time,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_net::activity::{FeedLine, PlayerLine, TeamScore, WaveClock};

    fn brawl() -> ActivityState {
        ActivityState {
            activity: "activity.net_duel".into(),
            phase: ActivityPhase::Running,
            phase_until: Some(3600),
            teams: vec![
                TeamScore { team: 0, score: 3 },
                TeamScore { team: 1, score: 5 },
            ],
            players: (0..4)
                .map(|slot| PlayerLine {
                    slot,
                    team: Some(slot % 2),
                    kills: u16::from(slot),
                    contribution: i32::from(slot),
                    connected: true,
                    ..Default::default()
                })
                .collect(),
            feed: vec![FeedLine {
                tick: 1800,
                by: Some(1),
                victim: 0,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_brawl_record_becomes_scores_a_feed_and_a_board() {
        let h = activity_hud(&brawl(), Some(0), 1860.0, 0.0, true);
        assert_eq!(h.title, "Net duel");
        assert_eq!(h.seconds_left, Some(29.0));
        assert!(h.teams[0].mine && !h.teams[1].mine);
        let k = &h.feed[0];
        assert_eq!(k.by.as_deref(), Some("Player 2"));
        assert!(!k.by_friendly && k.victim_friendly && k.mine);
        assert_eq!(k.age_s, 1.0);
        // Team 0 first, best first.
        let names: Vec<&str> = h.board.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Player 3", "Player 1", "Player 4", "Player 2"]);
        assert!(h.board[1].me);
        assert!(h.roles.is_empty() && h.my_score.is_none() && h.result.is_none());
    }

    #[test]
    fn roles_count_your_side_and_the_wave_warns() {
        let mut s = brawl();
        for p in &mut s.players {
            p.role = Some(if p.slot < 2 { "digger" } else { "hauler" }.into());
            p.team = None;
        }
        s.teams.clear();
        s.wave = Some(WaveClock {
            started: 1,
            next_at: Some(2400),
            warn_from: Some(2100),
            alive: 0,
        });
        let h = activity_hud(&s, Some(2), 2200.0, 0.0, false);
        assert_eq!(h.roles.len(), 2);
        assert!(h.roles[1].mine && h.roles[1].name == "Hauler" && h.roles[1].count == 2);
        assert_eq!(h.my_score, Some(2));
        let w = h.wave.unwrap();
        assert!(w.warning);
        assert!((w.next_in_s.unwrap() - 200.0 / 60.0).abs() < 1e-4);
    }

    #[test]
    fn the_result_follows_the_winner() {
        let mut s = brawl();
        s.phase = ActivityPhase::Ended;
        s.winner_team = Some(1);
        let h = activity_hud(&s, Some(0), 0.0, 0.0, false);
        assert_eq!(h.result.as_deref(), Some("Defeat"));
        assert!(!h.result_good);
        let h = activity_hud(&s, Some(1), 0.0, 0.0, false);
        assert_eq!(h.result.as_deref(), Some("Victory"));
        s.outcome = Some("win".into());
        let h = activity_hud(&s, Some(1), 0.0, 0.0, false);
        assert_eq!(h.result.as_deref(), Some("Quota met"));
        assert_eq!(outcome_line("consolation"), ("Quota missed".into(), false));
        assert_eq!(role_name("deep_vein"), "Deep vein");
    }
}
