//! FATE-44 acceptance on the real data: every table and perk file loads, a
//! 100k-roll simulation lands within ±1 percentage point of the configured
//! odds, a seeded roll is reproducible, and the perk rules hold.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use fate_meta::loot::LootLibrary;
use fate_meta::*;

fn lib() -> (LootLibrary, MetaRules) {
    let data = MetaRules::repo_data_dir();
    let rules = MetaRules::load(&data).expect("rules");
    (
        LootLibrary::load(&data, &rules).expect("data/loot and data/perks load"),
        rules,
    )
}

fn req(source: &str, seed: u64) -> RollRequest {
    RollRequest {
        source: LootSourceId::of(source),
        account: 1,
        seed,
        contribution: 0,
        max_rarity: Rarity::Exotic,
        pity_runs: 0,
        origin: None,
    }
}

fn share(
    lib: &LootLibrary,
    source: &str,
    pity_runs: u16,
    runs: u64,
) -> BTreeMap<Option<Rarity>, f64> {
    let mut n: BTreeMap<Option<Rarity>, u64> = BTreeMap::new();
    let mut total = 0u64;
    for seed in 0..runs {
        let mut r = req(source, seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        r.pity_runs = pity_runs;
        for d in lib.roll(&r) {
            let k = match d {
                Drop::Item { rarity, .. } => Some(rarity),
                Drop::Material { .. } => None,
            };
            *n.entry(k).or_default() += 1;
            total += 1;
        }
    }
    n.into_iter()
        .map(|(k, v)| (k, v as f64 / total as f64))
        .collect()
}

#[test]
fn every_table_and_perk_file_loads() {
    let (lib, _) = lib();
    assert!(lib.tables.len() >= 3, "{} tables", lib.tables.len());
    assert!(lib.perk_files.len() >= 2);
    for t in lib.tables.values() {
        let odds = lib.odds(t, false);
        let sum: f64 = odds.values().sum();
        assert!(
            (sum - 1.0).abs() < 1e-9,
            "{}: odds sum to {sum}",
            t.file.source
        );
    }
}

#[test]
fn simulation_lands_within_one_percent_of_the_configured_odds() {
    let (lib, rules) = lib();
    for t in lib.tables.values() {
        for pity in [0, rules.file.pity_runs] {
            let want = lib.odds(t, pity > 0);
            let got = share(&lib, &t.file.source, pity, 100_000);
            for (k, p) in &want {
                let g = got.get(k).copied().unwrap_or(0.0);
                assert!(
                    (g - p).abs() <= 0.01,
                    "{} {k:?} pity={pity}: simulated {g:.4}, configured {p:.4}",
                    t.file.source
                );
            }
        }
    }
}

#[test]
fn generic_table_matches_the_rarity_weights() {
    let (lib, _) = lib();
    let odds = lib.odds(lib.table("generic.parts").expect("table"), false);
    // data/rarity.ron: Common 60, Uncommon 28, Rare 10, Legendary 2.
    for (r, w) in [
        (Rarity::Common, 0.60),
        (Rarity::Uncommon, 0.28),
        (Rarity::Rare, 0.10),
        (Rarity::Legendary, 0.02),
    ] {
        assert!((odds[&Some(r)] - w).abs() < 1e-9, "{r:?}");
    }
}

#[test]
fn seeded_rolls_are_reproducible() {
    let (lib, _) = lib();
    for seed in [1u64, 42, 0xdead_beef] {
        let r = RollRequest {
            contribution: 900,
            ..req("activity.scrapyard_brawl", seed)
        };
        assert_eq!(lib.roll(&r), lib.roll(&r), "seed {seed}");
    }
    let a: Vec<_> = (0..20)
        .map(|s| lib.roll(&req("activity.scrapyard_brawl", s)))
        .collect();
    let distinct: BTreeSet<String> = a.iter().map(|d| format!("{d:?}")).collect();
    assert!(distinct.len() > 10, "seeds barely change the roll");
}

#[test]
fn drop_count_follows_contribution() {
    let (lib, _) = lib();
    let t = lib.table("activity.scrapyard_brawl").expect("table");
    let d = &t.file.drops;
    for score in [0u32, 399, 400, 800, 100_000] {
        let want = (d.base + score / d.per_drop).min(d.max) as usize;
        let got = lib
            .roll(&RollRequest {
                contribution: score,
                ..req("activity.scrapyard_brawl", 7)
            })
            .len();
        assert_eq!(got, want, "score {score}");
    }
    assert!(lib.roll(&req("no.such.source", 1)).is_empty());
}

#[test]
fn perks_follow_the_tier_rules() {
    let (lib, rules) = lib();
    let mut seen = BTreeSet::new();
    for seed in 0..20_000u64 {
        let mut r = req("generic.parts", seed);
        r.pity_runs = 8;
        for d in lib.roll(&r) {
            let Drop::Item {
                archetype,
                rarity,
                perks,
                ..
            } = d
            else {
                continue;
            };
            seen.insert(rarity);
            let mut ids = BTreeSet::new();
            for p in &perks {
                assert_eq!(
                    p.options.len(),
                    1,
                    "two options from a table without legendary_double_options"
                );
                assert!(ids.insert(p.options[0]), "a perk twice on one item");
            }
            if rarity == Rarity::Common {
                assert_eq!(perks.len(), 1, "Common carries one fixed perk");
            } else {
                assert_eq!(
                    perks.len(),
                    rules.perk_columns[&rarity] as usize,
                    "{rarity:?} columns"
                );
                for p in &perks {
                    assert!(
                        lib.column_perks(archetype, p.column as usize)
                            .contains(&p.options[0]),
                        "perk from another column"
                    );
                }
            }
        }
    }
    assert!(seen.contains(&Rarity::Legendary) && seen.contains(&Rarity::Common));
}

#[test]
fn solo_rolls_never_exceed_the_cap() {
    let (lib, _) = lib();
    for seed in 0..20_000u64 {
        let r = RollRequest {
            max_rarity: Rarity::Uncommon,
            ..req("generic.parts", seed)
        };
        for d in lib.roll(&r) {
            if let Drop::Item { rarity, .. } = d {
                assert!(rarity <= Rarity::Uncommon, "{rarity:?} from a solo roll");
            }
        }
    }
}

#[test]
fn origin_comes_from_the_table() {
    let (lib, _) = lib();
    let origin = Some(OriginId::of("origin.scrap_born"));
    for seed in 0..200 {
        for d in lib.roll(&req("activity.scrapyard_brawl", seed)) {
            if let Drop::Item { origin: o, .. } = d {
                assert_eq!(o, origin);
            }
        }
    }
}

/// FATE-44 budget: a roll takes 20 µs or less (release).
#[test]
fn a_roll_fits_20us() {
    let (lib, _) = lib();
    let n = 50_000u64;
    let t = Instant::now();
    let mut k = 0usize;
    for seed in 0..n {
        k += lib
            .roll(&RollRequest {
                contribution: 800,
                ..req("activity.scrapyard_brawl", seed)
            })
            .len();
    }
    let per = t.elapsed().as_secs_f64() * 1e6 / n as f64;
    println!("loot roll: {per:.2} us ({k} drops)");
    let budget = if cfg!(debug_assertions) { 200.0 } else { 20.0 };
    assert!(per <= budget, "{per:.2} us per roll");
}

/// The SpacetimeDB module embeds `backend/spacetime/content/content.ron`;
/// it must decode to exactly what the data builds.
#[test]
fn the_module_bundle_matches_the_data() {
    let data = MetaRules::repo_data_dir();
    let rules = MetaRules::load(&data).expect("rules");
    let content = fate_meta::content::Content::load(&data, &rules).expect("content");
    let path = data.join("../backend/spacetime/content/content.ron");
    let text = std::fs::read_to_string(&path).expect("bundle (run fate-tools docs-gen)");
    // The module is wasm32: no number in the bundle may need more than 32
    // bits where a usize is read (FATE-51: a usize::MAX broke production).
    assert!(
        !text.contains("18446744073709551615"),
        "a 64-bit value in the bundle"
    );
    let bundle: fate_meta::content::Content = ron::from_str(&text).expect("bundle parses");
    assert!(
        bundle == content,
        "backend/spacetime/content/content.ron is stale: run fate-tools docs-gen"
    );
}

/// FATE-51: a chip's points total lands in its tier's range and is spread
/// over the six stats; chips roll no perks (Exotics only their fixed one).
#[test]
fn chips_roll_points_in_the_tier_range() {
    let (lib, _) = lib();
    let data = MetaRules::repo_data_dir();
    let chips = fate_meta::chips::CoreChipFile::parse(
        &std::fs::read_to_string(data.join("core_chips.ron")).expect("reads"),
    )
    .expect("parses");
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..5000u64 {
        for d in lib.roll(&RollRequest {
            pity_runs: 8,
            ..req("generic.chips", seed)
        }) {
            let Drop::Item {
                rarity,
                perks,
                chip_stats,
                ..
            } = d
            else {
                panic!("a chip table dropped a material")
            };
            let (lo, hi) = chips.total(rarity);
            let total: u32 = chip_stats.iter().map(|x| x.1 as u32).sum();
            assert!(
                (lo as u32..=hi as u32).contains(&total),
                "{rarity:?} chip with {total} points"
            );
            assert!(perks.is_empty(), "a chip rolled perks");
            seen.insert(rarity);
        }
    }
    assert!(seen.len() >= 4, "{seen:?}");
}

/// FATE-51 review: with the slot weights, a chip's primary gets about half
/// its points, and a matched Legendary set can reach the stat cap.
#[test]
fn a_matched_chip_set_can_reach_the_cap() {
    let (lib, _) = lib();
    let mut best: std::collections::BTreeMap<ArchetypeId, u32> = std::collections::BTreeMap::new();
    let mut tops = vec![];
    for seed in 0..20_000u64 {
        for d in lib.roll(&RollRequest {
            pity_runs: 8,
            ..req("generic.chips", seed)
        }) {
            let Drop::Item {
                archetype,
                rarity: Rarity::Legendary,
                chip_stats,
                ..
            } = d
            else {
                continue;
            };
            let total: u32 = chip_stats.iter().map(|x| x.1 as u32).sum();
            let top = chip_stats.iter().map(|x| x.1 as u32).max().unwrap_or(0);
            tops.push(top as f64 / total as f64);
            let res = chip_stats
                .iter()
                .find(|x| x.0 == ChipStat::Resonance)
                .map_or(0, |x| x.1 as u32);
            let e = best.entry(archetype).or_default();
            *e = (*e).max(res);
        }
    }
    let share = tops.iter().sum::<f64>() / tops.len() as f64;
    assert!(
        share > 0.45,
        "the top stat gets {share:.2} of a chip's points"
    );
    let set: u32 = best.values().sum();
    assert_eq!(best.len(), 4, "a Legendary chip of every slot");
    assert!(set >= 100, "the best Resonance set sums to {set}");
}
