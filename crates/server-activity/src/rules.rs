//! What decides a match.

use std::collections::BTreeMap;

use bevy_ecs::prelude::World;
use fate_game::activity::ScoreDef;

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
}

/// Points for wrecking enemies, by player and by team ([`ScoreDef`]).
#[derive(Clone, Debug)]
pub struct WreckRules {
    def: ScoreDef,
    players: BTreeMap<usize, f32>,
    teams: BTreeMap<u8, f32>,
}

impl WreckRules {
    /// No points yet.
    pub fn new(def: ScoreDef) -> Self {
        Self {
            def,
            players: BTreeMap::new(),
            teams: BTreeMap::new(),
        }
    }
}

impl ActivityRules for WreckRules {
    fn on_event(&mut self, event: &ActivityEvent) {
        let ActivityEvent::Wrecked { victim, by } = event;
        let Some(by) = by else { return };
        let friendly = by.team.is_some() && by.team == victim.team;
        let own = by.slot.is_some() && by.slot == victim.slot;
        if friendly || own {
            return;
        }
        if let Some(s) = by.slot {
            *self.players.entry(s).or_default() += self.def.wreck;
        }
        if let Some(t) = by.team {
            *self.teams.entry(t).or_default() += self.def.wreck;
        }
    }

    fn score(&self, slot: usize) -> f32 {
        self.players.get(&slot).copied().unwrap_or(0.0)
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
}
