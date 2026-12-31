//! The activity-state record (FATE-63): what an activity's HUD shows, sent
//! reliably as [`crate::events::Event::ActivityState`] whenever it changes
//! and to every client that starts again from a full snapshot.
//!
//! It is generic: the match phase and its deadline, team scores, one line
//! per player (team, role, contribution, kills, deaths), quota progress, the
//! wave clock, a short kill feed, and a few activity-specific fields. Times
//! are deadlines in server ticks, not seconds left, so the record changes
//! only when something happens; a client counts down against its own
//! estimate of the server tick.
//!
//! A client keeps the latest record as a read-only view. It never feeds the
//! simulation, so it moves no golden.

use serde::{Deserialize, Serialize};

/// Kill-feed lines a record keeps, newest last.
pub const FEED_LINES: usize = 6;

/// Where the match is.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActivityPhase {
    /// Players join; vehicles hold still.
    #[default]
    Lobby,
    /// Everyone is in; vehicles hold still.
    Countdown,
    /// The match.
    Running,
    /// Over: the result shows.
    Ended,
    /// The instance is closing.
    Closed,
}

/// A team's score.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamScore {
    /// The team.
    pub team: u8,
    /// Its score.
    pub score: i32,
}

/// One player's line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerLine {
    /// The player slot.
    pub slot: u8,
    /// Their team, if the activity has teams.
    pub team: Option<u8>,
    /// The role they play, a data id (`"digger"`), if the activity has roles.
    pub role: Option<String>,
    /// Their contribution or score, rounded.
    pub contribution: i32,
    /// Enemies they wrecked.
    pub kills: u16,
    /// Times they were wrecked.
    pub deaths: u16,
    /// Connected now (a dropped player's slot is held for a while).
    pub connected: bool,
}

/// Progress towards a shared quota.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quota {
    /// Delivered so far, units.
    pub done: u32,
    /// The target, units.
    pub target: u32,
}

impl Quota {
    /// The share done, 0 to 1.
    pub fn fraction(&self) -> f32 {
        if self.target == 0 {
            return 0.0;
        }
        (self.done as f32 / self.target as f32).clamp(0.0, 1.0)
    }
}

/// The wave clock of an activity with enemy waves.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaveClock {
    /// Waves started so far.
    pub started: u16,
    /// The tick the next wave starts, if one is coming.
    pub next_at: Option<u32>,
    /// The tick the warning for it shows from.
    pub warn_from: Option<u32>,
    /// Enemies of the waves alive now.
    pub alive: u16,
}

impl WaveClock {
    /// Whether the warning shows at server tick `tick`.
    pub fn warning(&self, tick: u32) -> bool {
        match (self.warn_from, self.next_at) {
            (Some(w), Some(n)) => tick >= w && tick < n,
            _ => false,
        }
    }
}

/// A kill-feed line.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedLine {
    /// The tick it happened.
    pub tick: u32,
    /// Who earned it, if anybody did.
    pub by: Option<u8>,
    /// Who was wrecked (a player slot).
    pub victim: u8,
}

/// An activity-specific value, for what the generic fields don't cover.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityField {
    /// A data id (`"piles"`).
    pub key: String,
    /// Its value.
    pub value: i32,
}

/// What an activity's HUD shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityState {
    /// The activity's config id.
    pub activity: String,
    /// Where the match is.
    pub phase: ActivityPhase,
    /// The tick the phase ends, if it does.
    pub phase_until: Option<u32>,
    /// Team scores, by team.
    pub teams: Vec<TeamScore>,
    /// Every player slot, by slot.
    pub players: Vec<PlayerLine>,
    /// The shared quota, if there is one.
    pub quota: Option<Quota>,
    /// The wave clock, if there are waves.
    pub wave: Option<WaveClock>,
    /// The latest wrecks, at most [`FEED_LINES`], newest last.
    pub feed: Vec<FeedLine>,
    /// Activity-specific values, by key.
    pub fields: Vec<ActivityField>,
    /// The winning team once the match is decided, if a team won.
    pub winner_team: Option<u8>,
    /// The outcome's id once the match is decided, if the activity has
    /// outcomes.
    pub outcome: Option<String>,
}

impl ActivityState {
    /// The line of player `slot`.
    pub fn player(&self, slot: u8) -> Option<&PlayerLine> {
        self.players.iter().find(|p| p.slot == slot)
    }

    /// Team `team`'s score (0 if it has none yet).
    pub fn team_score(&self, team: u8) -> i32 {
        self.teams
            .iter()
            .find(|t| t.team == team)
            .map_or(0, |t| t.score)
    }

    /// The value of field `key`.
    pub fn field(&self, key: &str) -> Option<i32> {
        self.fields.iter().find(|f| f.key == key).map(|f| f.value)
    }

    /// Sets field `key`.
    pub fn set_field(&mut self, key: &str, value: i32) {
        match self.fields.iter_mut().find(|f| f.key == key) {
            Some(f) => f.value = value,
            None => self.fields.push(ActivityField {
                key: key.into(),
                value,
            }),
        }
    }

    /// Seconds left in the phase at server tick `tick`, if it ends.
    pub fn seconds_left(&self, tick: u32, tick_hz: u32) -> Option<f32> {
        self.phase_until
            .map(|u| u.saturating_sub(tick) as f32 / tick_hz.max(1) as f32)
    }

    /// Players in the order a scoreboard lists them: by team, then by
    /// contribution (highest first), then by slot.
    pub fn standings(&self) -> Vec<&PlayerLine> {
        let mut v: Vec<&PlayerLine> = self.players.iter().collect();
        v.sort_by(|a, b| {
            a.team
                .cmp(&b.team)
                .then(b.contribution.cmp(&a.contribution))
                .then(b.kills.cmp(&a.kills))
                .then(a.slot.cmp(&b.slot))
        });
        v
    }
}

/// The client's read-only view of the activity: the latest record, and the
/// server tick it arrived at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActivityView {
    state: Option<ActivityState>,
    received_at: u32,
    updates: u32,
}

impl ActivityView {
    /// Takes a record from the server, received at server tick `tick`.
    pub fn receive(&mut self, state: ActivityState, tick: u32) {
        self.state = Some(state);
        self.received_at = tick;
        self.updates += 1;
    }

    /// The latest record, if one arrived.
    pub fn state(&self) -> Option<&ActivityState> {
        self.state.as_ref()
    }

    /// The server tick the latest record arrived at.
    pub fn received_at(&self) -> u32 {
        self.received_at
    }

    /// Records received.
    pub fn updates(&self) -> u32 {
        self.updates
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standings_go_by_team_then_contribution() {
        let line = |slot, team, contribution| PlayerLine {
            slot,
            team: Some(team),
            contribution,
            ..Default::default()
        };
        let s = ActivityState {
            players: vec![line(0, 1, 5), line(1, 0, 2), line(2, 0, 9), line(3, 1, 5)],
            ..Default::default()
        };
        let order: Vec<u8> = s.standings().iter().map(|p| p.slot).collect();
        assert_eq!(order, [2, 1, 0, 3]);
    }

    #[test]
    fn the_wave_warning_shows_until_the_wave() {
        let w = WaveClock {
            next_at: Some(600),
            warn_from: Some(300),
            ..Default::default()
        };
        assert!(!w.warning(299));
        assert!(w.warning(300));
        assert!(!w.warning(600));
        assert!(!WaveClock::default().warning(0));
    }

    #[test]
    fn fields_are_set_once_by_key() {
        let mut s = ActivityState::default();
        s.set_field("piles", 2);
        s.set_field("piles", 3);
        assert_eq!(s.fields.len(), 1);
        assert_eq!(s.field("piles"), Some(3));
        assert_eq!(s.field("veins"), None);
        assert_eq!(Quota { done: 3, target: 0 }.fraction(), 0.0);
        assert_eq!(Quota { done: 9, target: 6 }.fraction(), 1.0);
    }
}
