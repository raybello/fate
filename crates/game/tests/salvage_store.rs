//! FATE-136 part 4b: salvage is rolled by the store. The store tables
//! (`data/loot/scavenge_*.ron`) give the expected units per scavenge of the
//! FATE-34 tables they replace, within 5 %. Those tables' expectations are
//! pinned here, since the tables themselves are retired.

use std::collections::BTreeMap;

use fate_game::meta_bridge;
use fate_meta::LootSourceId;

/// The FATE-34 tables' expected units per scavenge, by material: each
/// line's chance x its mean amount. `last` adds the debris of the last
/// charge.
const FATE34: [(&str, &[(&str, f64)]); 5] = [
    (
        "salvage.ruin",
        &[
            ("mat.cloth", 2.0),
            ("mat.copper_wire", 0.8),
            ("mat.glass", 1.0),
            ("mat.scrap_steel", 4.0),
        ],
    ),
    (
        "salvage.wreck",
        &[
            ("mat.copper_wire", 1.0),
            ("mat.glass", 0.1),
            ("mat.polymer", 1.5),
            ("mat.rubber", 3.5),
            ("mat.scrap_steel", 11.5),
        ],
    ),
    (
        "salvage.wreck.last",
        &[
            ("mat.copper_wire", 1.0),
            ("mat.glass", 0.1),
            ("mat.polymer", 1.5),
            ("mat.rubber", 3.5),
            ("mat.scrap_steel", 12.5),
        ],
    ),
    (
        "salvage.gas_station",
        &[
            ("mat.copper_wire", 0.75),
            ("mat.polymer", 1.4),
            ("mat.rubber", 4.5),
            ("mat.scrap_steel", 6.0),
        ],
    ),
    (
        "salvage.gas_station.last",
        &[
            ("mat.copper_wire", 0.75),
            ("mat.polymer", 1.4),
            ("mat.rubber", 5.25),
            ("mat.scrap_steel", 6.0),
        ],
    ),
];

/// A store table's exact expected units per roll, by material key: `n`
/// picks, each entry with probability weight / total, its amount's mean
/// split evenly over its pool.
fn expected(source: &str) -> BTreeMap<String, f64> {
    assert!(
        fate_game::loot::table(source).is_some(),
        "{source} is a store table"
    );
    fate_game::loot::expected_units(source)
}

/// A table's lines that always dropped in FATE-34 are fixed (given every
/// roll), so a node gives them every time, as it did.
#[test]
fn the_lines_that_always_dropped_still_do() {
    for (source, always) in [
        (
            "salvage.wreck",
            &[
                "mat.copper_wire",
                "mat.polymer",
                "mat.rubber",
                "mat.scrap_steel",
            ][..],
        ),
        (
            "salvage.gas_station",
            &["mat.rubber", "mat.scrap_steel"][..],
        ),
        ("salvage.ruin", &["mat.scrap_steel"][..]),
    ] {
        let t = fate_game::loot::table(source).expect("table");
        let mut fixed: Vec<&str> = t.file.fixed.iter().map(|f| f.material.as_str()).collect();
        fixed.sort();
        assert_eq!(fixed, always, "{source}");
    }
    // And a roll gives them, every time (rubber 2..5 units, 1 kg each).
    for seed in 0..200 {
        let r = fate_game::loot::roll("salvage.wreck", seed, 0, false);
        let rubber = r.iter().find(|x| x.0 == "mat.rubber").map_or(0, |x| x.1);
        assert!((2000..=5000).contains(&rubber), "seed {seed}: {rubber} g");
    }
}

#[test]
fn the_store_salvage_tables_match_fate_34_within_5_percent() {
    for (source, want) in FATE34 {
        let got = expected(source);
        let keys: Vec<&String> = got.keys().collect();
        let want_keys: Vec<&str> = want.iter().map(|w| w.0).collect();
        assert_eq!(keys, want_keys, "{source}: materials");
        for (m, w) in want {
            let g = got[*m];
            assert!(
                (g - w).abs() <= 0.05 * w,
                "{source} {m}: {g:.3} units per scavenge, FATE-34 gave {w}"
            );
        }
    }
}

#[test]
fn the_salvage_claim_rate_follows_the_hold_time() {
    let (rules, catalog, _) = meta_bridge::solo_parts();
    let (_, rate) =
        fate_meta::rules::claim_rate(&rules, &catalog, LootSourceId::of("salvage.ruin"));
    let hold = fate_game::items::ScavengeRules::builtin().scavenge_hold_s;
    assert_eq!(rate, 60.0 / hold);
}
