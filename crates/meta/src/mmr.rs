//! Match-making rating (07b §7, FATE-61): a per-activity Elo, started at
//! `economy.ron`'s `matches.mmr_start` and moved by `mmr_k` after every
//! reported match.
//!
//! A match has many players, so each player rates against every player with
//! a different placement and takes the mean:
//!
//! ```text
//! E(i, j) = 1 / (1 + 10^((r_j - r_i) / 400))
//! S(i, j) = 1 if i placed above j, else 0
//! Δ_i     = round(K · mean_j (S(i, j) − E(i, j)))
//! ```
//!
//! Teammates share a placement, so they never rate against each other; in a
//! 6v6 each player rates against the six opponents. A player alone in their
//! placement (everyone tied, or a solo match) keeps their rating. The maths
//! is `libm`, so the memory store and the SpacetimeDB module (wasm) agree to
//! the bit.

/// The new ratings, in the order given. `players` is (rating, placement),
/// placement 1 best.
pub fn update(players: &[(i32, u16)], k: f64) -> Vec<i32> {
    players
        .iter()
        .map(|&(r, place)| {
            let (mut sum, mut n) = (0.0, 0u32);
            for &(other, other_place) in players {
                if other_place == place {
                    continue;
                }
                let expected = 1.0 / (1.0 + libm::pow(10.0, f64::from(other - r) / 400.0));
                let score = if place < other_place { 1.0 } else { 0.0 };
                sum += score - expected;
                n += 1;
            }
            if n == 0 {
                r
            } else {
                r + libm::round(k * sum / f64::from(n)) as i32
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn even_teams_move_by_half_k() {
        // 3v3 at 1000: the winners gain K/2 = 12, the losers lose 12.
        let p = [
            (1000, 1),
            (1000, 1),
            (1000, 1),
            (1000, 2),
            (1000, 2),
            (1000, 2),
        ];
        assert_eq!(update(&p, 24.0), vec![1012, 1012, 1012, 988, 988, 988]);
    }

    #[test]
    fn an_upset_moves_more() {
        // 1200 loses to 1000: E = 0.76 for the favourite, so it loses
        // round(24 × 0.76) = 18 and the underdog gains 18.
        assert_eq!(update(&[(1000, 1), (1200, 2)], 24.0), vec![1018, 1182]);
    }

    #[test]
    fn ties_and_solo_keep_the_rating() {
        assert_eq!(update(&[(1100, 1), (900, 1)], 24.0), vec![1100, 900]);
        assert_eq!(update(&[(1234, 1)], 24.0), vec![1234]);
    }

    #[test]
    fn a_free_for_all_sums_to_about_zero() {
        let p = [(1000, 1), (1100, 2), (950, 3), (1300, 4)];
        let after = update(&p, 24.0);
        let moved: i32 = after.iter().zip(&p).map(|(a, (b, _))| a - b).sum();
        assert!(moved.abs() <= 2, "{after:?}");
        assert!(after[0] > 1000 && after[3] < 1300);
    }
}
