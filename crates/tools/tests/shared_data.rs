//! Data files that two crates read: each must load through both loaders,
//! so a change for one cannot silently break the other (FATE-42 review).

use std::path::PathBuf;

fn data() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

#[test]
fn garage_ron_loads_in_fate_game_and_fate_meta() {
    let text = std::fs::read_to_string(data().join("garage.ron")).expect("data/garage.ron");
    let game = fate_game::garage::GarageRules::parse(&text)
        .expect("fate-game's GarageRules (the owner, strict)");
    let meta =
        fate_meta::MetaRules::load(&data()).expect("fate-meta's MetaRules (reads garage.ron too)");
    let g = &meta.garage;
    assert_eq!(g.capacity_base, game.capacity_base);
    assert_eq!(g.max_exotic_parts, game.max_exotic_parts);
    assert_eq!(g.max_exotic_weapons, game.max_exotic_weapons);
    assert_eq!(g.name_max_chars, game.name_max_chars);
    assert_eq!(g.loaner.vehicle, game.loaner.vehicle);
    assert_eq!(g.needs.len(), game.needs.len());
    for (m, k) in g.needs.iter().zip(&game.needs) {
        assert_eq!(
            format!("{m:?}"),
            format!("{k:?}"),
            "needed part kinds disagree"
        );
    }
}

#[test]
fn rarity_and_crafting_ron_load_in_both() {
    let meta =
        fate_meta::MetaRules::load(&data()).expect("fate-meta reads rarity.ron and crafting.ron");
    let craft = fate_game::craft::CraftRules::builtin();
    assert_eq!(meta.repair_fraction, craft.repair_fraction);
}

/// FATE-45: the game's workbench and the store charge the same grams for a
/// repair, on every real recipe and a range of damage.
#[test]
fn game_and_store_repair_costs_agree() {
    let rules = fate_meta::MetaRules::load(&data()).expect("rules");
    let content = fate_meta::content::Content::load(&data(), &rules).expect("content");
    for r in fate_game::craft::recipes() {
        let Some(a) = content
            .catalog
            .archetypes
            .get(&fate_meta::ArchetypeId::of(&r.output))
        else {
            continue;
        };
        for health in [0.0f32, 0.1, 0.3, 0.5, 0.75, 0.999] {
            let game = fate_game::craft::repair_cost(&r.output, health).expect("game cost");
            let condition = (health * 1000.0).round() as u16;
            let missing = (1000 - condition) as f64 / 1000.0;
            let store = fate_meta::craft::repair_cost(
                &rules.craft_cost(&content.catalog, a, fate_meta::Rarity::Common),
                a.craft_count,
                missing,
                rules.repair_fraction,
            );
            let store: Vec<(String, u32)> = store
                .into_iter()
                .map(|(m, g)| (content.catalog.materials[&m].key.clone(), g))
                .collect();
            let mut game = game;
            let mut store = store;
            game.sort();
            store.sort();
            assert_eq!(game, store, "{} at health {health}", r.output);
        }
    }
}

/// FATE-45 acceptance: in the progression model, the first Rare craft
/// comes after 2 to 4 hours of play.
#[test]
fn first_rare_craft_takes_two_to_four_hours() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (content, rules, p) = fate_tools::balance::progression_inputs(&root).expect("inputs");
    for a in ["tire.all_terrain", "tire.street", "panel.armour_sheet"] {
        let t = fate_tools::balance::craft_time(&content, &rules, &p, a, fate_meta::Rarity::Rare)
            .expect("time");
        assert!(
            (2.0..=4.0).contains(&t.total_h),
            "first Rare {a}: {:.2} h",
            t.total_h
        );
    }
}
