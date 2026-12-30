//! What decides a match.

use std::collections::BTreeMap;

use bevy_ecs::prelude::World;
use fate_game::activity::ScoreDef;
use fate_net::activity::{ActivityState, FEED_LINES, FeedLine, TeamScore};

/// Something the rules may score.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ActivityEvent {
    /// A vehicle was wrecked.
    Wrecked {
        /// Its player and team.
        victim: Party,
        /// Who gets the credit, if a recent hit earned it.
        by: Option<Party>,
    },
}

/// A vehicle's player slot and team.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Party {
    /// The player driving it.
    pub slot: Option<usize>,
    /// Its team.
    pub team: Option<u8>,
}

/// One activity's rules. The server calls them only while the match runs.
/// They must be deterministic: they see simulation state and nothing else.
pub trait ActivityRules: Send {
    /// Something happened this tick.
    fn on_event(&mut self, event: &ActivityEvent);
    /// After the tick's events.
    fn on_tick(&mut self, _tick: u32, _world: &World) {}
    /// The score of the player in `slot`.
    fn score(&self, slot: usize) -> f32;
    /// Whether the match is decided.
    fn is_over(&self) -> bool;
    /// Adds what the HUD shows to `state` (FATE-63). The server has filled
    /// the phase, and a line per player with their team, score and
    /// connection; the rules add team scores, roles, kills, the quota, the
    /// wave clock, the feed and their own fields. Called on snapshot ticks;
    /// it must not change the rules.
    fn hud_state(&self, _state: &mut ActivityState) {}
}

/// Points for wrecking enemies, by player and by team ([`ScoreDef`]).
#[derive(Clone, Debug)]
pub struct WreckRules {
    def: ScoreDef,
    players: BTreeMap<usize, f32>,
    teams: BTreeMap<u8, f32>,
    kills: BTreeMap<usize, u16>,
    deaths: BTreeMap<usize, u16>,
    /// Wrecks of players this tick, stamped in `on_tick`: (by, victim).
    pending: Vec<(Option<u8>, u8)>,
    feed: Vec<FeedLine>,
}

impl WreckRules {
    /// No points yet.
    pub fn new(def: ScoreDef) -> Self {
        Self {
            def,
            players: BTreeMap::new(),
            teams: BTreeMap::new(),
            kills: BTreeMap::new(),
            deaths: BTreeMap::new(),
            pending: Vec::new(),
            feed: Vec::new(),
        }
    }
}

impl ActivityRules for WreckRules {
    fn on_event(&mut self, event: &ActivityEvent) {
        let ActivityEvent::Wrecked { victim, by } = event;
        if let Some(v) = victim.slot {
            *self.deaths.entry(v).or_default() += 1;
            self.pending
                .push((by.and_then(|b| b.slot).map(|s| s as u8), v as u8));
        }
        let Some(by) = by else { return };
        let friendly = by.team.is_some() && by.team == victim.team;
        let own = by.slot.is_some() && by.slot == victim.slot;
        if friendly || own {
            return;
        }
        if let Some(s) = by.slot {
            *self.players.entry(s).or_default() += self.def.wreck;
            *self.kills.entry(s).or_default() += 1;
        }
        if let Some(t) = by.team {
            *self.teams.entry(t).or_default() += self.def.wreck;
        }
    }

    fn on_tick(&mut self, tick: u32, _world: &World) {
        for (by, victim) in self.pending.drain(..) {
            self.feed.push(FeedLine { tick, by, victim });
        }
        let over = self.feed.len().saturating_sub(FEED_LINES);
        self.feed.drain(..over);
    }

    fn score(&self, slot: usize) -> f32 {
        self.players.get(&slot).copied().unwrap_or(0.0)
    }

    fn hud_state(&self, state: &mut ActivityState) {
        for (team, score) in &self.teams {
            state.teams.push(TeamScore {
                team: *team,
                score: score.round() as i32,
            });
        }
        for p in &mut state.players {
            let slot = usize::from(p.slot);
            p.kills = self.kills.get(&slot).copied().unwrap_or(0);
            p.deaths = self.deaths.get(&slot).copied().unwrap_or(0);
        }
        state.feed.clone_from(&self.feed);
        if let Some(w) = self.def.to_win {
            state.set_field("to_win", w.round() as i32);
        }
    }

    fn is_over(&self) -> bool {
        self.def
            .to_win
            .is_some_and(|w| self.teams.values().any(|t| *t >= w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn party(slot: usize, team: u8) -> Party {
        Party {
            slot: Some(slot),
            team: Some(team),
        }
    }

    #[test]
    fn a_team_wins_on_its_players_wrecks_of_enemies() {
        let mut r = WreckRules::new(ScoreDef {
            wreck: 1.0,
            to_win: Some(2.0),
        });
        let mut wreck = |by: Option<Party>, victim: Party| {
            r.on_event(&ActivityEvent::Wrecked { victim, by });
            (r.score(0), r.is_over())
        };
        assert_eq!(wreck(None, party(3, 1)), (0.0, false), "nobody's kill");
        assert_eq!(wreck(Some(party(0, 0)), party(1, 0)), (0.0, false), "ally");
        assert_eq!(wreck(Some(party(0, 0)), party(3, 1)), (1.0, false));
        assert_eq!(wreck(Some(party(1, 0)), party(3, 1)), (1.0, true));
    }

    #[test]
    fn the_hud_gets_team_scores_kills_deaths_and_the_feed() {
        let mut r = WreckRules::new(ScoreDef {
            wreck: 1.0,
            to_win: Some(25.0),
        });
        for t in 0..8u32 {
            r.on_event(&ActivityEvent::Wrecked {
                victim: party(1, 1),
                by: Some(party(0, 0)),
            });
            r.on_tick(t, &World::new());
        }
        r.on_event(&ActivityEvent::Wrecked {
            victim: party(0, 0),
            by: None,
        });
        r.on_tick(9, &World::new());
        let mut s = ActivityState {
            players: (0..2)
                .map(|slot| fate_net::activity::PlayerLine {
                    slot,
                    team: Some(slot),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        r.hud_state(&mut s);
        assert_eq!(s.team_score(0), 8);
        assert_eq!(s.team_score(1), 0);
        let p0 = s.player(0).unwrap();
        assert_eq!((p0.kills, p0.deaths), (8, 1));
        assert_eq!(s.player(1).unwrap().deaths, 8);
        assert_eq!(s.feed.len(), FEED_LINES);
        let last = s.feed.last().unwrap();
        assert_eq!((last.tick, last.by, last.victim), (9, None, 0));
        assert_eq!(s.field("to_win"), Some(25));
    }
}
