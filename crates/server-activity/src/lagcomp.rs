//! Lag compensation (FATE-59, spec 07b §6): judge each shot against the
//! vehicles as the shooter saw them, up to 200 ms back.
//!
//! The client's input packets carry its view tick (the server tick it was
//! drawing, which already counts its interpolation delay). [`LagComp`]
//! keeps each player's lag from that and gives the tick to rewind to for
//! the tick being simulated, clamped to [`HISTORY_TICKS`] back.
//! [`fate_game::lag_comp::LagRewind`] carries it into the weapons step, which
//! tests the round's flight against [`fate_game::lag_comp::LagHistory`].
//!
//! The view lag is about a whole RTT plus a tick plus the interpolation
//! delay (the client sends ahead by RTT/2 and draws RTT/2 behind), so above
//! about 130 ms RTT the clamp bites and a shot is judged at most 200 ms
//! back.
//!
//! The abuse guard: a lag more than [`GUARD_SLACK_TICKS`] beyond what the
//! player's measured RTT and the longest interpolation delay allow, for over
//! [`GUARD_SECONDS`], cuts that player's rewind to RTT/2 and logs it.

use fate_core::TICK_HZ;
use fate_game::lag_comp::HISTORY_TICKS;

/// Ticks of lag beyond what the RTT explains that the guard tolerates.
pub const GUARD_SLACK_TICKS: u32 = 2;
/// How long the lag may stay beyond that before the guard acts, s.
pub const GUARD_SECONDS: u32 = 5;
/// The longest interpolation delay a client draws with (FATE-58: 4
/// snapshot intervals of 2 ticks).
pub const MAX_INTERP_TICKS: u32 = 8;

/// One player's lag.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerLag {
    /// Newest frame tick minus view tick, from the newest packet.
    pub lag_ticks: Option<u32>,
    /// The link's measured RTT, ms.
    pub rtt_ms: Option<f32>,
    over_since: Option<u32>,
    /// The guard has cut this player's rewind to RTT/2.
    pub capped: bool,
    /// Times the guard acted.
    pub guard_trips: u32,
}

impl PlayerLag {
    /// The lag the RTT explains. The client sends input half an RTT plus a
    /// tick ahead of the server, and draws what arrived half an RTT ago less
    /// its interpolation delay: a whole RTT, a tick and that delay.
    fn plausible_ticks(&self) -> Option<u32> {
        let rtt = self.rtt_ms?;
        Some(2 * half_rtt_ticks(rtt) + 1 + MAX_INTERP_TICKS)
    }
}

fn half_rtt_ticks(rtt_ms: f32) -> u32 {
    (rtt_ms / 2.0 / 1000.0 * TICK_HZ as f32).round().max(0.0) as u32
}

/// Every player's lag.
#[derive(Clone, Debug, Default)]
pub struct LagComp {
    players: Vec<PlayerLag>,
}

impl LagComp {
    /// For `players` slots.
    pub fn new(players: usize) -> Self {
        Self {
            players: vec![PlayerLag::default(); players],
        }
    }

    /// Forgets a slot (a new or returning player).
    pub fn reset(&mut self, slot: usize) {
        if let Some(p) = self.players.get_mut(slot) {
            *p = PlayerLag::default();
        }
    }

    /// Notes an input packet: frames from `first_tick`, `count` of them,
    /// drawn at `view_tick`, over a link with `rtt_ms`.
    pub fn note(
        &mut self,
        slot: usize,
        first_tick: u32,
        count: usize,
        view_tick: Option<u32>,
        rtt_ms: Option<f32>,
    ) {
        let Some(p) = self.players.get_mut(slot) else {
            return;
        };
        if rtt_ms.is_some() {
            p.rtt_ms = rtt_ms;
        }
        if let Some(v) = view_tick {
            let newest = first_tick + count.max(1) as u32 - 1;
            p.lag_ticks = Some(newest.saturating_sub(v));
        }
    }

    /// The history tick to judge `slot`'s shots on tick `t` against, or
    /// `None` without a view tick. Runs the abuse guard.
    pub fn rewind_tick(&mut self, slot: usize, t: u32) -> Option<u32> {
        let p = self.players.get_mut(slot)?;
        let mut lag = p.lag_ticks?;
        if let Some(plausible) = p.plausible_ticks() {
            if lag > plausible + GUARD_SLACK_TICKS {
                let since = *p.over_since.get_or_insert(t);
                if !p.capped && t.saturating_sub(since) > GUARD_SECONDS * TICK_HZ {
                    p.capped = true;
                    p.guard_trips += 1;
                    tracing::warn!(
                        slot,
                        lag,
                        plausible,
                        "lag compensation: view lag beyond the RTT; rewind cut to RTT/2"
                    );
                }
            } else {
                p.over_since = None;
                p.capped = false;
            }
            if p.capped {
                lag = lag.min(half_rtt_ticks(p.rtt_ms.unwrap_or(0.0)));
            }
        }
        Some(t.saturating_sub(lag.min(HISTORY_TICKS)))
    }

    /// One player's lag state.
    pub fn player(&self, slot: usize) -> Option<&PlayerLag> {
        self.players.get(slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rewind_beyond_200_ms_is_clamped() {
        let mut l = LagComp::new(2);
        // 250 ms: 15 ticks behind.
        l.note(0, 1000, 8, Some(1007 - 15), Some(300.0));
        assert_eq!(l.rewind_tick(0, 1000), Some(1000 - 12));
        l.note(0, 1000, 8, Some(1007 - 5), Some(100.0));
        assert_eq!(l.rewind_tick(0, 1000), Some(995));
        assert_eq!(l.rewind_tick(1, 1000), None, "no view tick, no rewind");
    }

    #[test]
    fn the_abuse_guard_cuts_a_lag_the_rtt_cannot_explain() {
        let mut l = LagComp::new(1);
        // RTT 30 ms explains 2 + 1 + 8 = 11 ticks; the client claims 12,
        // within the 2 ticks of slack.
        l.note(0, 100, 1, Some(100 - 12), Some(30.0));
        for t in 100..500 {
            assert_eq!(l.rewind_tick(0, t), Some(t - 12));
        }
        assert_eq!(l.player(0).unwrap().guard_trips, 0);
        // On a LAN (RTT 2 ms) 9 ticks are explained: 12 is beyond the slack.
        let mut l = LagComp::new(1);
        l.note(0, 100, 1, Some(100 - 12), Some(2.0));
        let mut cut_at = None;
        for t in 100..800 {
            let r = l.rewind_tick(0, t).unwrap();
            if r != t - 12 && cut_at.is_none() {
                cut_at = Some(t);
                assert_eq!(r, t, "cut to RTT/2, 0 ticks");
            }
        }
        let cut = cut_at.expect("the guard acts");
        assert!(
            cut > 100 + 5 * 60 && cut <= 100 + 5 * 60 + 2,
            "after 5 s: {cut}"
        );
        assert_eq!(l.player(0).unwrap().guard_trips, 1);
        // An honest lag again lifts the cap.
        l.note(0, 900, 1, Some(900 - 3), Some(2.0));
        assert_eq!(l.rewind_tick(0, 900), Some(897));
    }
}
