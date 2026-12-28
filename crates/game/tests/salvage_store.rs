//! FATE-136 part 4b: salvage is rolled by the store. The store tables
//! (`data/loot/scavenge_*.ron`) give the expected units per scavenge of the
//! FATE-34 tables they replace, within 5 %. Those tables' expectations are
//! pinned here, since the tables themselves are retired.

use std::collections::BTreeMap;

use fate_game::meta_bridge;
use fate_meta::{LootSourceId, Rarity};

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

/// FATE-136: the debris rate classes are what a player can break in a
/// minute: every part of the largest vehicle they can own (garageable), its
/// count and, per material, `salvage_fraction` of its FATE-31 bill. And the
/// store's `salvage_fraction` is damage.ron's.
#[test]
fn the_debris_rates_follow_the_largest_garageable_vehicle() {
    use fate_sim::vehicle::{PartKind, VehicleDef};
    let (rules, _, _) = meta_bridge::solo_parts();
    let e = &rules.economy;
    let damage = fate_game::damage::DamageRules::builtin();
    assert_eq!(e.salvage_fraction, damage.salvage_fraction);
    let lib = fate_game::garage::library();
    let garage = fate_game::garage::GarageRules::builtin();
    let mut max_parts = 0usize;
    let mut max_g: BTreeMap<String, u32> = BTreeMap::new();
    for (path, text) in fate_game::content::VEHICLES {
        let def = VehicleDef::parse(text, path).expect("vehicle");
        if !garage.garageable(&def) {
            continue;
        }
        let mut n = 0;
        let mut g: BTreeMap<String, u32> = BTreeMap::new();
        for m in &def.mounts {
            let Some(p) = lib.part(&m.part) else { continue };
            if p.kind == PartKind::Frame {
                continue;
            }
            n += 1;
            for (mat, grams) in damage.salvage(p.kind, p.mass) {
                *g.entry(mat).or_default() += grams;
            }
        }
        max_parts = max_parts.max(n);
        for (m, v) in g {
            let x = max_g.entry(m).or_default();
            *x = (*x).max(v);
        }
    }
    assert_eq!(e.debris_claims_per_min, max_parts as f32, "claims a minute");
    for (m, want) in &max_g {
        let have = e
            .debris_grams_per_min
            .iter()
            .find(|(k, _)| k == m)
            .map_or(0.0, |r| r.1);
        // Rounded up to the next kilogram.
        assert!(
            have >= *want as f32 && have <= *want as f32 + 1000.0,
            "{m}: {have} g a minute, the largest vehicle's parts give {want}"
        );
    }
}

/// FATE-136: no loop makes material. Salvaging an own part gives
/// `salvage_fraction` of one item's bill, rounded down; that is below what
/// crafting the item costs, and at most what repairing it from empty costs
/// (rounded up), for every archetype at every rarity. Salvage destroys the
/// item, so a repair-then-salvage loop can only lose material.
#[test]
fn salvage_never_pays_more_than_the_part_costs() {
    let (rules, catalog, _) = meta_bridge::solo_parts();
    let mut checked = 0;
    let mut equal_to_repair = 0;
    for def in catalog.archetypes.values() {
        for rarity in [
            Rarity::Common,
            Rarity::Uncommon,
            Rarity::Rare,
            Rarity::Legendary,
        ] {
            let (bill, craft): (Vec<(fate_meta::MaterialId, f64)>, bool) =
                if !def.base_cost.is_empty() {
                    (
                        rules
                            .craft_cost(&catalog, def, rarity)
                            .into_iter()
                            .map(|(m, g)| (m, f64::from(g) / f64::from(def.craft_count.max(1))))
                            .collect(),
                        true,
                    )
                } else if !def.repair_bill.is_empty() {
                    let as_recipe = fate_meta::ArchetypeDef {
                        base_cost: def.repair_bill.clone(),
                        craft_count: 1,
                        ..def.clone()
                    };
                    (
                        rules
                            .craft_cost(&catalog, &as_recipe, rarity)
                            .into_iter()
                            .map(|(m, g)| (m, f64::from(g)))
                            .collect(),
                        false,
                    )
                } else {
                    continue;
                };
            let repair = fate_meta::craft::repair_bill(&catalog, &rules, def, rarity, 0)
                .expect("a part with a bill can be repaired");
            // The loop: hold one broken item, repair it from empty, salvage
            // it. The item is used up, so the loop runs once per item; it
            // must never end with more of any material than it began with.
            let mut net: BTreeMap<fate_meta::MaterialId, i64> = BTreeMap::new();
            for (m, g) in &repair {
                *net.entry(*m).or_default() -= i64::from(*g);
            }
            for (m, share) in bill {
                let salvage =
                    fate_meta::craft::salvage_grams(share, rules.economy.salvage_fraction);
                let repair_m = repair.iter().find(|r| r.0 == m).map_or(0, |r| r.1);
                assert!(
                    salvage <= repair_m,
                    "{} {rarity:?}: salvage {salvage} g over a repair from empty {repair_m} g",
                    def.key
                );
                if craft && share > 0.0 {
                    assert!(
                        f64::from(salvage) < share,
                        "{} {rarity:?}: salvage {salvage} g not below its craft share {share} g",
                        def.key
                    );
                }
                equal_to_repair += usize::from(salvage == repair_m && salvage > 0);
                checked += 1;
                *net.entry(m).or_default() += i64::from(salvage);
            }
            for (m, g) in &net {
                assert!(
                    *g <= 0,
                    "{} {rarity:?}: a repair-then-salvage loop gains {g} g of {m:?}",
                    def.key
                );
            }
        }
    }
    eprintln!(
        "{checked} archetype, rarity and material lines; {equal_to_repair} equal to a repair from empty"
    );
    assert!(checked > 100);
}

/// FATE-136 part 2: the store's debris catalog is every prop chunk
/// (`"<prop>/<node>"`) and every part a vehicle can shed (not frames), each
/// with FATE-31's bill for its kind times its mass, the same bill the game
/// salvages from.
#[test]
fn the_debris_catalog_is_every_prop_chunk_and_part() {
    use fate_meta::{DebrisClass, DebrisId};
    use fate_sim::vehicle::PartKind;
    let (_, catalog, _) = meta_bridge::solo_parts();
    let damage = fate_game::damage::DamageRules::builtin();
    let keys = fate_game::garage::store::Keys::solo();
    let mut want: Vec<(String, DebrisClass, PartKind, f32)> = vec![];
    for (path, text) in fate_game::content::PROPS {
        let p = fate_game::props::PropDef::parse(text, path).expect("prop");
        for c in &p.chunks {
            want.push((
                format!("{}/{}", p.id, c.node),
                DebrisClass::Prop,
                c.kind,
                c.mass,
            ));
        }
    }
    let lib = fate_game::garage::library();
    for p in lib.parts.values() {
        if p.kind != PartKind::Frame {
            want.push((p.id.clone(), DebrisClass::VehiclePart, p.kind, p.mass));
        }
    }
    assert_eq!(catalog.debris.len(), want.len(), "one entry per object");
    for (key, class, kind, mass) in want {
        let d = &catalog.debris[&DebrisId::of(&key)];
        assert_eq!((d.key.as_str(), d.class), (key.as_str(), class));
        assert_eq!(d.mass_kg, mass, "{key}");
        let bill: BTreeMap<String, u32> = d
            .bill
            .iter()
            .map(|&(m, g)| (keys.material_key(m), g))
            .collect();
        let from_damage: BTreeMap<String, u32> = damage.bills[&kind]
            .iter()
            .map(|(m, g_per_kg)| (m.clone(), (g_per_kg * mass).round() as u32))
            .filter(|(_, g)| *g > 0)
            .collect();
        assert_eq!(bill, from_damage, "{key}");
    }
}

/// FATE-136 part 2: `debris_set_piece_kg` splits the catalog where a
/// minute's grams end. Every object lighter than it fits in one minute's
/// debris grams (so it can be claimed); every object that does not fit is
/// at least that heavy (a set piece, claimed once per world, outside the
/// grams).
#[test]
fn the_set_piece_threshold_is_where_a_minute_of_grams_ends() {
    let (rules, catalog, _) = meta_bridge::solo_parts();
    let e = &rules.economy;
    let cap = |m: fate_meta::MaterialId| {
        e.debris_grams_per_min
            .iter()
            .find(|(k, _)| fate_meta::MaterialId::of(k) == m)
            .map_or(0.0, |c| f64::from(c.1))
    };
    let mut lightest_over = f32::MAX;
    let mut heaviest_under = 0.0_f32;
    for d in catalog.debris.values() {
        let fits = d.bill.iter().all(|&(m, g)| {
            f64::from(fate_meta::craft::salvage_grams(
                f64::from(g),
                e.salvage_fraction,
            )) <= cap(m)
        });
        assert_eq!(d.set_piece, d.mass_kg >= e.debris_set_piece_kg, "{}", d.key);
        if d.set_piece {
            continue;
        }
        assert!(
            fits,
            "{} ({} kg) is no set piece but over a minute's grams",
            d.key, d.mass_kg
        );
        heaviest_under = heaviest_under.max(d.mass_kg);
    }
    for d in catalog.debris.values().filter(|d| d.set_piece) {
        let fits = d.bill.iter().all(|&(m, g)| {
            f64::from(fate_meta::craft::salvage_grams(
                f64::from(g),
                e.salvage_fraction,
            )) <= cap(m)
        });
        if !fits {
            lightest_over = lightest_over.min(d.mass_kg);
        }
    }
    eprintln!(
        "heaviest object under the threshold {heaviest_under} kg, lightest over a minute's grams {lightest_over} kg"
    );
    assert!(heaviest_under < e.debris_set_piece_kg);
    assert!(lightest_over >= e.debris_set_piece_kg);
    assert!(
        catalog.debris.values().any(|d| d.set_piece),
        "the locomotive's bogies"
    );
}

/// FATE-136 part 2: the world's chunk grid for debris placements ends where
/// f32 metres stop holding an eighth of a voxel: the terrain is generated
/// from f32 world positions, so past that it is not the world's.
#[test]
fn the_debris_grid_ends_where_f32_loses_an_eighth_of_a_voxel() {
    let (rules, _, _) = meta_bridge::solo_parts();
    let half = rules.economy.debris_grid_half_chunks;
    let edge = half as f32 * fate_core::origin::CHUNK_SIZE;
    let step = |x: f32| x.next_up() - x;
    let fine = fate_world::voxel::VOXEL / 8.0;
    assert!(step(edge.next_down()) <= fine, "inside the grid");
    assert!(step(edge) > fine, "at the edge");
}

/// FATE-136: every object the game can break is in the store's catalog, of
/// its class, so in store mode the unpriced fallback (which grants
/// nothing) never fires in normal play: every chunk of every prop, and
/// every part mounted on every vehicle (frames never come off).
#[test]
fn every_breakable_object_has_a_store_price() {
    use fate_meta::{ChunkCoord, DebrisClass, Placement};
    use fate_sim::vehicle::{PartKind, VehicleDef};
    let at = |class| Placement {
        chunk: ChunkCoord { x: 0, y: 0, z: 0 },
        index: 0,
        piece: 0,
        class,
    };
    let mut checked = 0;
    for (path, text) in fate_game::content::PROPS {
        let p = fate_game::props::PropDef::parse(text, path).expect("prop");
        for c in &p.chunks {
            let key = format!("{}/{}", p.id, c.node);
            assert!(
                fate_game::debris::claimable(at(DebrisClass::Prop), &key).is_some(),
                "{key}"
            );
            checked += 1;
        }
    }
    let lib = fate_game::garage::library();
    for (path, text) in fate_game::content::VEHICLES {
        let def = VehicleDef::parse(text, path).expect("vehicle");
        for m in &def.mounts {
            let Some(p) = lib.part(&m.part) else { continue };
            if p.kind == PartKind::Frame {
                continue;
            }
            assert!(
                fate_game::debris::claimable(at(DebrisClass::VehiclePart), &m.part).is_some(),
                "{}: {}",
                def.id,
                m.part
            );
            checked += 1;
        }
    }
    assert!(checked > 100, "{checked} objects");
}
