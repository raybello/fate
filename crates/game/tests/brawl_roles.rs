//! Scrapyard Brawl's bots by role (FATE-62): the seed decides who plays what,
//! and over full matches every role earns about the same.

use std::collections::BTreeMap;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::activity::MatchClock;
use fate_game::brawl::{BrawlMetrics, BrawlRole, BrawlRun};
use fate_game::scenarios::{self, SCRAPYARD_BRAWL, brawl_def};

/// Plays the activity's scene with its 12 bots for `ticks` or to its end.
fn play(seed: u64, ticks: u32) -> BrawlRun {
    let mut s = scenarios::make(SCRAPYARD_BRAWL).expect("the scene");
    let mut app = App::new();
    s.build(&mut app, seed);
    for t in 0..ticks.min(s.default_ticks()) {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        if app.world.resource::<MatchClock>().over {
            break;
        }
    }
    app.world.resource::<BrawlRun>().clone()
}

/// The most the store takes for a match (`max_contribution` in
/// `data/economy.ron`).
const CAP: f32 = 1000.0;

/// The seed deals the roles, two of each a side, and the same way each time.
#[test]
fn the_seed_deals_the_roles() {
    let (def, _) = brawl_def();
    let sheet = |seed| -> Vec<BrawlRole> { (0..12).map(|s| def.bot_role(seed, s)).collect() };
    for seed in 1..=3 {
        let roles = sheet(seed);
        assert_eq!(roles, sheet(seed));
        for team in roles.chunks(6) {
            for role in BrawlRole::ALL {
                assert_eq!(team.iter().filter(|r| **r == role).count(), 2, "{roles:?}");
            }
        }
    }
    assert_ne!(sheet(1), sheet(2));
    assert_ne!(sheet(2), sheet(3));
}

/// Different seeds are different matches, and a seed is always the same one.
/// The first shots land in the first 25 s.
#[test]
fn different_seeds_play_different_matches() {
    let runs = std::thread::scope(|s| {
        [1, 2, 1]
            .map(|seed| s.spawn(move || play(seed, 1500)))
            .map(|r| r.join().expect("a match").metrics)
    });
    assert!(runs[0].values().any(|m| m.damage > 0.0), "nobody fired");
    assert_ne!(runs[0], runs[1], "seeds 1 and 2 play the same match");
    assert_eq!(runs[0], runs[2], "seed 1 plays the same match twice");
}

/// Spec 07b §10: every role earns the same. Three full matches, in each of
/// which every role is played by four of the twelve bots.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: three matches of 36,000 ticks"
)]
fn every_role_earns_about_the_same() {
    let matches: Vec<(u64, BrawlRun)> = std::thread::scope(|s| {
        let runs: Vec<_> = [1, 2, 3]
            .map(|seed| (seed, s.spawn(move || play(seed, u32::MAX))))
            .into_iter()
            .collect();
        runs.into_iter()
            .map(|(seed, r)| (seed, r.join().expect("a match")))
            .collect()
    });
    let mut roles: BTreeMap<BrawlRole, Vec<(f32, BrawlMetrics)>> = BTreeMap::new();
    for (seed, run) in &matches {
        eprintln!("seed {seed}: {:.2} to {:.2}", run.points[0], run.points[1]);
        for slot in 0..2 * run.def.team_size {
            let m = run.metrics.get(&slot).copied().unwrap_or_default();
            let role = run.def.bot_role(*seed, slot);
            let c = run.contribution(slot);
            eprintln!("  {slot:>2} {:<6} {c:>5.0} {m:?}", role.name());
            let damage = m.damage / run.def.contribution.damage_per_point;
            assert!(damage < CAP, "slot {slot}: {damage} from damage alone");
            roles.entry(role).or_default().push((c, m));
        }
    }
    // As earned, and as the store takes it.
    let (mut means, mut stored) = (Vec::new(), Vec::new());
    for (role, all) in &roles {
        let n = all.len() as f32;
        let mean = |f: &dyn Fn(&(f32, BrawlMetrics)) -> f32| all.iter().map(f).sum::<f32>() / n;
        let c = mean(&|x| x.0);
        eprintln!(
            "{:<6} x{n}: {c:.0} = kills {:.2} assists {:.2} damage {:.0} holds {:.2}; deaths {:.2}; as stored {:.0}",
            role.name(),
            mean(&|x| x.1.kills as f32),
            mean(&|x| x.1.assists as f32),
            mean(&|x| x.1.damage),
            mean(&|x| x.1.holds as f32),
            mean(&|x| x.1.deaths as f32),
            mean(&|x| x.0.min(CAP)),
        );
        means.push(c);
        stored.push(mean(&|x| x.0.min(CAP)));
    }
    assert_eq!(means.len(), BrawlRole::ALL.len(), "every role is played");
    for all in [means, stored] {
        let mean = all.iter().sum::<f32>() / all.len() as f32;
        for m in &all {
            assert!((m - mean).abs() <= 0.15 * mean, "{all:?}");
        }
    }
}
