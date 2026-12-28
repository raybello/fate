//! Type-level checks: object safety, bincode round trips, the EditOp size
//! and the data file.

use std::sync::Arc;

use fate_meta::*;

#[test]
fn trait_is_object_safe() {
    fn _takes(_: Arc<dyn MetaStore>) {}
}

#[test]
fn edit_record_is_16_opaque_bytes() {
    let r = EditRecord(*b"0123456789abcdef");
    let bytes = bincode::serde::encode_to_vec(r, bincode::config::standard()).expect("encodes");
    assert_eq!(bytes.len(), 16, "no length prefix on a fixed array");
    let (back, _): (EditRecord, usize) =
        bincode::serde::decode_from_slice(&bytes, bincode::config::standard()).expect("decodes");
    assert_eq!(back, r);
}

#[test]
fn views_round_trip_through_bincode() {
    let item = ItemView {
        id: 7,
        archetype: ArchetypeId::of("tire.all_terrain"),
        rarity: Rarity::Legendary,
        perks: vec![PerkSlotRoll {
            column: 0,
            options: [PerkId(1), PerkId(2)].into_iter().collect(),
            selected: 1,
        }],
        tuning: vec![(StatId(0), 3)],
        condition: 700,
        origin: Some(OriginId::of("origin.scrap_born")),
        sandbox: false,
        equipped_on: Some((3, MountSlot::of("ANCHOR_wheel_fl"))),
        source: ItemSource::Drop,
        chip_stats: vec![(ChipStat::Pulse, 12)],
    };
    let cfg = bincode::config::standard();
    let bytes = bincode::serde::encode_to_vec(&item, cfg).expect("encodes");
    let (back, _): (ItemView, usize) =
        bincode::serde::decode_from_slice(&bytes, cfg).expect("decodes");
    assert_eq!(back, item);
    let err = MetaError::Backend("x".into());
    let bytes = bincode::serde::encode_to_vec(&err, cfg).expect("encodes");
    let (back, _): (MetaError, usize) =
        bincode::serde::decode_from_slice(&bytes, cfg).expect("decodes");
    assert_eq!(back, err);
}

#[test]
fn meta_ron_loads_and_matches_07a() {
    let r = MetaRules::load(&MetaRules::repo_data_dir()).expect("loads");
    assert_eq!(r.file.version, 1);
    assert_eq!(r.daily_caps[&Rarity::Common], 5000);
    assert_eq!(r.tuning_cap[&Rarity::Rare], 5);
    assert_eq!(r.perk_columns[&Rarity::Legendary], 4);
    assert!(
        !r.craft_gate.contains_key(&Rarity::Exotic),
        "Exotic is never craftable"
    );
}

#[test]
fn craft_cost_matches_the_07a_example() {
    let r = MetaRules::load(&MetaRules::repo_data_dir()).expect("loads");
    let cat = fate_meta_catalog();
    let tire = &cat.archetypes[&ArchetypeId::of("tire.all_terrain")];
    let rubber = MaterialId::of("mat.rubber");
    let get = |rarity: Rarity| {
        r.craft_cost(&cat, tire, rarity)
            .into_iter()
            .find(|x| x.0 == rubber)
            .map(|x| x.1)
    };
    assert_eq!(get(Rarity::Common), Some(12));
    assert_eq!(get(Rarity::Uncommon), Some(18));
    assert_eq!(get(Rarity::Rare), Some(30));
    assert_eq!(get(Rarity::Legendary), Some(48));
}

fn fate_meta_catalog() -> Catalog {
    let mut c = Catalog::default();
    c.add_archetype(ArchetypeDef {
        key: "tire.all_terrain".into(),
        kind: ItemKind::Part,
        slot: Some(SlotKind::of("slot.tire")),
        base_cost: vec![
            (MaterialId::of("mat.rubber"), 12),
            (MaterialId::of("mat.scrap_steel"), 4),
            (MaterialId::of("mat.polymer"), 2),
        ],
        tier_material: Default::default(),
        tunable: vec![],
        craft_count: 1,
        common_needs_pattern: true,
        chip_slot: None,
        repair_bill: vec![],
    })
    .expect("adds");
    c
}

#[test]
fn unknown_fields_are_rejected() {
    let data = MetaRules::repo_data_dir();
    let meta = std::fs::read_to_string(data.join("meta.ron")).expect("reads");
    let bad = meta.replacen("version: 1,", "version: 1, surprise: 3,", 1);
    let rarity = std::fs::read_to_string(data.join("rarity.ron")).expect("reads");
    let crafting = std::fs::read_to_string(data.join("crafting.ron")).expect("reads");
    let garage = std::fs::read_to_string(data.join("garage.ron")).expect("reads");
    let economy = std::fs::read_to_string(data.join("economy.ron")).expect("reads");
    assert!(MetaRules::from_ron(&bad, &rarity, &crafting, &garage, &economy).is_err());
    assert!(MetaRules::from_ron(&meta, &rarity, &crafting, &garage, &economy).is_ok());
}

#[test]
fn content_ids_are_stable() {
    // Persisted columns: these values must never change.
    assert_eq!(
        ArchetypeId::of("tire.all_terrain"),
        ArchetypeId::of("tire.all_terrain")
    );
    assert_eq!(key_hash(""), 0x2d06800538d394c2);
}

#[test]
fn garage_ron_extra_fields_do_not_break_the_store() {
    // fate-game owns data/garage.ron and may add fields; the store reads only
    // the ones it needs.
    let data = MetaRules::repo_data_dir();
    let read = |f: &str| std::fs::read_to_string(data.join(f)).expect("reads");
    let garage =
        read("garage.ron").replacen("name_max_chars:", "future_field: 1, name_max_chars:", 1);
    MetaRules::from_ron(
        &read("meta.ron"),
        &read("rarity.ron"),
        &read("crafting.ron"),
        &garage,
        &read("economy.ron"),
    )
    .expect("extra fields are ignored");
}

#[test]
fn content_builds_from_the_repository_data() {
    let data = MetaRules::repo_data_dir();
    let rules = MetaRules::load(&data).expect("rules");
    let c = fate_meta::content::Content::load(&data, &rules).expect("content");
    let tire = &c.catalog.archetypes[&ArchetypeId::of("tire.all_terrain")];
    assert_eq!(tire.craft_count, 4, "one craft makes a set of four tyres");
    assert!(
        !tire.common_needs_pattern,
        "Mission 1's tyres need no pattern"
    );
    assert_eq!(tire.slot, Some(fate_meta::rules::PartKindName::Tire.slot()));
    let pickup = &c.catalog.vehicles[&VehicleClass::of("vehicle.pickup_4x4_art")];
    assert!(
        pickup.stock.len() >= 20,
        "{} stock parts",
        pickup.stock.len()
    );
    assert_eq!(c.catalog.unit_g(MaterialId::of("mat.copper_wire")), 500);
    // The Rare craft cost: the recipe (grams) x 2.5, plus 6 units of the
    // rare-tier material.
    let cost = rules.craft_cost(&c.catalog, tire, Rarity::Rare);
    let get = |k: &str| cost.iter().find(|x| x.0 == MaterialId::of(k)).map(|x| x.1);
    assert_eq!(get("mat.rubber"), Some(15_000));
    assert_eq!(get("mat.salvaged_microchip"), Some(6 * 50));
}

#[test]
fn settlement_projects_load_in_units() {
    // FATE-52 adds data/settlements/projects.ron; check the loader on a copy.
    let src = MetaRules::repo_data_dir();
    let dir = std::env::temp_dir().join(format!("fate-meta-projects-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&src, &dir);
    std::fs::create_dir_all(dir.join("settlements")).expect("dir");
    std::fs::write(
        dir.join("settlements/projects.ron"),
        r#"(version: 1, projects: [(key: "water_works", settlement: "camp", needs_units: [("mat.scrap_steel", 200), ("mat.copper_wire", 80)], unlocks: [Water, Smelter])])"#,
    )
    .expect("write");
    let rules = MetaRules::load(&dir).expect("rules");
    let c = fate_meta::content::Content::load(&dir, &rules).expect("content");
    let p = &c.catalog.projects[&ProjectId::of("water_works")];
    assert_eq!(
        p.needs,
        vec![
            (MaterialId::of("mat.scrap_steel"), 200_000),
            (MaterialId::of("mat.copper_wire"), 40_000)
        ]
    );
    assert_eq!(p.unlocks, vec![Utility::Water, Utility::Smelter]);
    let _ = std::fs::remove_dir_all(&dir);
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).expect("dir");
    for e in std::fs::read_dir(from).expect("read") {
        let e = e.expect("entry");
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).expect("copy");
        }
    }
}

#[test]
fn chips_cap_and_effects_follow_07a() {
    let text =
        std::fs::read_to_string(MetaRules::repo_data_dir().join("core_chips.ron")).expect("reads");
    let c = fate_meta::chips::CoreChipFile::parse(&text).expect("parses");
    let a = [(ChipStat::Pulse, 60u8), (ChipStat::Integrity, 70)];
    let b = [
        (ChipStat::Pulse, 50u8),
        (ChipStat::Integrity, 40),
        (ChipStat::Resonance, 20),
    ];
    let t = c.sum([&a[..], &b[..]]);
    assert_eq!(t.get(ChipStat::Pulse), 100, "capped at 100");
    assert_eq!(t.get(ChipStat::Integrity), 100);
    assert_eq!(t.get(ChipStat::Resonance), 20);
    assert!(
        (c.cooldown_mult(100) - 0.5).abs() < 1e-6,
        "cooldowns halve at the cap"
    );
    assert!((c.cooldown_mult(40) - 0.8).abs() < 1e-6);
    assert!(
        (c.resistance(&t) - 0.25).abs() < 1e-6,
        "resistance capped at 25 %"
    );
    assert!((c.super_rate(&t) - 1.2).abs() < 1e-6);
}
