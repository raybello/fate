//! Nest spawn rules (FATE-50, 07a §11), as pure functions so a property test
//! can check them over random worlds:
//!
//! - at most `max_active` live drones within `active_within_m` of any
//!   player; a nest spawns whole or not at all;
//! - a nest wakes only with a player within `active_within_m`;
//! - no drone spawns within `min_player_m` of a player or inside a camera's
//!   view cone;
//! - a cleared nest refills `nest_respawn_s` after its last drone died.
//!
//! A nest draws its size (`nest_min..=nest_max`), its kinds and its spawn
//! points from its own stream, `rng::stream(seed ^ generation, AI)`, so a
//! nest is the same every time it fills in a given generation.

use fate_core::Vec3;
use fate_core::rng::{self, Rng};

use super::{Nest, SpawnRules, ViewCone, hollow, ticks};

/// A horizontal offset uniform in the disc of radius `r` (rejection
/// sampling: no trigonometry).
pub fn scatter<R: Rng>(rng: &mut R, r: f32) -> Vec3 {
    loop {
        let x = crate::scenarios::uniform(rng.next_u64(), -1.0, 1.0);
        let z = crate::scenarios::uniform(rng.next_u64(), -1.0, 1.0);
        if x * x + z * z <= 1.0 {
            return Vec3::new(x * r, 0.0, z * r);
        }
    }
}

/// Is `p` inside `v`'s view?
pub fn in_view(v: &ViewCone, p: Vec3) -> bool {
    let d = p - v.pos;
    let len = d.length();
    if len > v.range_m {
        return false;
    }
    len < 1e-3 || d.dot(v.dir) >= v.cos_half * len
}

/// May a drone spawn at `p`?
pub fn point_allowed(r: &SpawnRules, p: Vec3, players: &[Vec3], views: &[ViewCone]) -> bool {
    players.iter().all(|q| (*q - p).length() >= r.min_player_m)
        && !views.iter().any(|v| in_view(v, p))
}

/// Live drones near a player (`drones` holds their positions).
pub fn active(r: &SpawnRules, drones: &[Vec3], players: &[Vec3]) -> u32 {
    let r2 = r.active_within_m * r.active_within_m;
    drones
        .iter()
        .filter(|d| players.iter().any(|p| (*p - **d).length_squared() <= r2))
        .count() as u32
}

/// How many more drones may spawn near the players.
pub fn room(r: &SpawnRules, drones: &[Vec3], players: &[Vec3]) -> u32 {
    r.max_active.saturating_sub(active(r, drones, players))
}

/// Has a nest cleared at `cleared_at` refilled by `now`?
pub fn refilled(r: &SpawnRules, cleared_at: u32, now: u32) -> bool {
    now.saturating_sub(cleared_at) >= ticks(r.nest_respawn_s)
}

/// Has nest `n`, cleared at `cleared_at`, refilled by `now`? A world area
/// keeps its own respawn time.
pub fn nest_refilled(r: &SpawnRules, n: &Nest, cleared_at: u32, now: u32) -> bool {
    match &n.area {
        Some(a) => now.saturating_sub(cleared_at) >= ticks(a.respawn_s),
        None => refilled(r, cleared_at, now),
    }
}

/// The drones a nest would spawn: `(kind, point)` each, before ground
/// snapping.
pub fn roll_nest(r: &SpawnRules, n: &Nest) -> Vec<(usize, Vec3)> {
    let f = hollow();
    let skitter = f.kind_index("hollow.skitter").unwrap_or(0);
    let wasp = f.kind_index("hollow.wasp").unwrap_or(0);
    let mut g = rng::stream(n.seed ^ n.generation as u64, rng::AI);
    let (lo, hi) = n
        .area
        .as_ref()
        .map_or((r.nest_min, r.nest_max), |a| a.count);
    let span = hi - lo + 1;
    let count = lo + (g.next_u64() % span as u64) as u32;
    (0..count)
        .map(|_| {
            let kind = if crate::scenarios::uniform(g.next_u64(), 0.0, 1.0) < n.wasp_share {
                wasp
            } else {
                skitter
            };
            (kind, n.pos + scatter(&mut g, r.scatter_m))
        })
        .collect()
}

/// The drones an asleep nest spawns now, or `None` if a rule says wait:
/// no player within `active_within_m`, fewer than its size of `room`, or a
/// point too close to a player or in view.
pub fn plan_nest(
    r: &SpawnRules,
    n: &Nest,
    players: &[Vec3],
    views: &[ViewCone],
    room: u32,
) -> Option<Vec<(usize, Vec3)>> {
    if !players
        .iter()
        .any(|p| (*p - n.pos).length() <= r.active_within_m)
    {
        return None;
    }
    let points = roll_nest(r, n);
    (points.len() as u32 <= room
        && points
            .iter()
            .all(|(_, p)| point_allowed(r, *p, players, views)))
    .then_some(points)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::NestState;
    use crate::scenarios::uniform;

    /// 10 000 random ticks of a toy world: players wander, cameras look
    /// around, drones die at random. Every spawn obeys the rules.
    #[test]
    fn spawns_obey_the_rules_over_10k_random_ticks() {
        let r = hollow().spawn;
        let mut g = rng::stream(7, rng::SCENARIO);
        let mut nests: Vec<Nest> = (0..12)
            .map(|i| Nest {
                pos: Vec3::new(
                    uniform(g.next_u64(), -600.0, 600.0),
                    0.0,
                    uniform(g.next_u64(), -600.0, 600.0),
                ),
                seed: i,
                wasp_share: 0.3,
                state: NestState::Asleep,
                generation: 0,
                area: None,
            })
            .collect();
        // Live drones: (nest, position).
        let mut drones: Vec<(usize, Vec3)> = Vec::new();
        let mut players = vec![Vec3::ZERO, Vec3::new(200.0, 0.0, 0.0)];
        let respawn = ticks(r.nest_respawn_s);
        let mut spawned = 0;
        let mut refills = 0;
        // Each step stands for 60 ticks, so 10 000 steps cover the refill time.
        for step in 0..10_000u32 {
            let now = step * 60;
            for p in &mut players {
                p.x = (p.x + uniform(g.next_u64(), -40.0, 40.0)).clamp(-700.0, 700.0);
                p.z = (p.z + uniform(g.next_u64(), -40.0, 40.0)).clamp(-700.0, 700.0);
            }
            let views: Vec<ViewCone> = players
                .iter()
                .map(|p| {
                    let h = super::scatter(&mut g, 1.0);
                    let len = h.length().max(1e-3);
                    ViewCone {
                        pos: *p,
                        dir: h / len,
                        cos_half: 0.5,
                        range_m: 400.0,
                    }
                })
                .collect();
            // Random deaths.
            drones.retain(|_| uniform(g.next_u64(), 0.0, 1.0) > 0.05);
            for (i, n) in nests.iter_mut().enumerate() {
                if matches!(n.state, NestState::Awake(_)) && !drones.iter().any(|d| d.0 == i) {
                    n.state = NestState::Cleared(now);
                }
            }
            let positions: Vec<Vec3> = drones.iter().map(|d| d.1).collect();
            let before = active(&r, &positions, &players);
            let mut left = room(&r, &positions, &players);
            for (i, n) in nests.iter_mut().enumerate() {
                match n.state {
                    NestState::Cleared(at) => {
                        if refilled(&r, at, now) {
                            assert!(now - at >= respawn);
                            n.state = NestState::Asleep;
                            n.generation += 1;
                            refills += 1;
                        }
                    }
                    NestState::Asleep => {
                        if let Some(pts) = plan_nest(&r, n, &players, &views, left) {
                            assert!(!pts.is_empty());
                            assert!(
                                pts.len() as u32 >= r.nest_min && pts.len() as u32 <= r.nest_max
                            );
                            for (_, p) in &pts {
                                for q in &players {
                                    assert!((*q - *p).length() >= r.min_player_m);
                                }
                                for v in &views {
                                    assert!(!in_view(v, *p));
                                }
                                assert!((*p - n.pos).length() <= r.scatter_m + 1e-3);
                                drones.push((i, *p));
                            }
                            left -= pts.len() as u32;
                            spawned += pts.len();
                            n.state = NestState::Awake(Vec::new());
                        }
                    }
                    NestState::Awake(_) => {}
                }
            }
            let positions: Vec<Vec3> = drones.iter().map(|d| d.1).collect();
            // Players walking up to drones can pass the cap; spawning never does.
            let after = active(&r, &positions, &players);
            assert!(after <= before.max(r.max_active), "step {step}");
        }
        assert!(spawned > 100, "{spawned}");
        assert!(refills > 0);
    }

    #[test]
    fn a_nest_rolls_the_same_set_each_generation() {
        let r = hollow().spawn;
        let mut n = Nest {
            pos: Vec3::ZERO,
            seed: 42,
            wasp_share: 0.5,
            state: NestState::Asleep,
            generation: 0,
            area: None,
        };
        let a = roll_nest(&r, &n);
        assert_eq!(a, roll_nest(&r, &n));
        n.generation = 1;
        assert_ne!(a, roll_nest(&r, &n));
    }
}
