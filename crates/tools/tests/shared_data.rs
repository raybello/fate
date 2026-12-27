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
