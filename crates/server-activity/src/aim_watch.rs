//! Logs aims that turn faster than a hand can (07b §3, anti-cheat basics).
//! It only reports; nothing here changes what a player may do.

use std::collections::VecDeque;

use fate_core::{InputFrame, TICK_HZ, Vec3};
use fate_game::activity::AimSnapDef;
use fate_game::weapons::aim_dir;

/// A player's aim held a turn rate over the limit for a whole window.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AimSnap {
    /// Player slot.
    pub slot: usize,
    /// The tick the window ended on.
    pub tick: u32,
    /// The mean turn rate over it, °/s.
    pub deg_per_s: f32,
}

#[derive(Clone, Debug, Default)]
struct Aim {
    last: Option<Vec3>,
    /// Degrees turned on each tick of the window, oldest first.
    turned: VecDeque<f32>,
    over: bool,
}

/// Watches every player's aim.
#[derive(Clone, Debug)]
pub struct AimWatch {
    def: AimSnapDef,
    aims: Vec<Aim>,
}

impl AimWatch {
    /// Watches `players` slots.
    pub fn new(def: AimSnapDef, players: usize) -> Self {
        Self {
            def,
            aims: vec![Aim::default(); players],
        }
    }

    /// Forgets `slot`'s aim: a new or returning player's first aim is not a
    /// turn.
    pub fn reset(&mut self, slot: usize) {
        if let Some(a) = self.aims.get_mut(slot) {
            *a = Aim::default();
        }
    }

    /// Notes the input `slot` used on `tick`. Returns a report on the tick
    /// its aim goes over the limit, and none again until it has slowed down.
    pub fn note(&mut self, slot: usize, tick: u32, input: &InputFrame) -> Option<AimSnap> {
        let window = self.def.window_ticks as usize;
        let a = self.aims.get_mut(slot)?;
        let dir = aim_dir(input.aim_yaw, input.aim_pitch);
        if let Some(last) = a.last.replace(dir) {
            a.turned
                .push_back(last.dot(dir).clamp(-1.0, 1.0).acos().to_degrees());
        }
        while a.turned.len() > window {
            a.turned.pop_front();
        }
        if a.turned.len() < window {
            return None;
        }
        let rate = a.turned.iter().sum::<f32>() * TICK_HZ as f32 / window as f32;
        let was = std::mem::replace(&mut a.over, rate > self.def.deg_per_s);
        (a.over && !was).then_some(AimSnap {
            slot,
            tick,
            deg_per_s: rate,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch() -> AimWatch {
        AimWatch::new(
            AimSnapDef {
                deg_per_s: 720.0,
                window_ticks: 12,
            },
            1,
        )
    }

    /// Feeds 60 ticks of an aim turning `deg` a tick for the first `n`.
    fn turn(w: &mut AimWatch, deg: f32, n: u32) -> Vec<AimSnap> {
        (0..60)
            .filter_map(|t| {
                let yaw = deg * t.min(n) as f32 * 65536.0 / 360.0;
                let f = InputFrame {
                    aim_yaw: yaw.round() as i32 as i16,
                    ..Default::default()
                };
                w.note(0, t, &f)
            })
            .collect()
    }

    #[test]
    fn a_sustained_spin_is_reported_once() {
        // 20° a tick is 1,200°/s.
        let seen = turn(&mut watch(), 20.0, 60);
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].tick, 12);
        assert!((seen[0].deg_per_s - 1200.0).abs() < 2.0, "{seen:?}");
    }

    #[test]
    fn a_flick_and_a_fast_turn_are_not() {
        assert!(turn(&mut watch(), 90.0, 1).is_empty(), "one 90° jump");
        assert!(turn(&mut watch(), 11.0, 60).is_empty(), "660°/s");
    }

    #[test]
    fn a_returning_players_first_aim_is_not_a_turn() {
        let mut w = watch();
        turn(&mut w, 0.0, 0);
        w.reset(0);
        let f = InputFrame {
            aim_yaw: i16::MIN,
            ..Default::default()
        };
        assert!((0..60).all(|t| w.note(0, t, &f).is_none()));
    }
}
