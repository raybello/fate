//! Garage vehicles for tests, as the store would put them in a join token.

// Not every test file uses all of it.
#![allow(dead_code)]

use fate_game::vehicle::{DriverInput, Vehicle, Vehicles};
use fate_game::weapons::Armaments;
use fate_meta::{
    ArchetypeId, BroughtVehicle, ItemSource, ItemView, MountSlot, Rarity, VehicleClass,
    VehicleState, VehicleView, content::weapon_slot,
};

/// The light MG that fits a sedan's hood.
pub const MG: &str = "weapon.mg_light_rapid";
/// The hood mount of the sedans and the pickup.
pub const HOOD: &str = "ANCHOR_mount_hood";

/// Vehicle `id` of `class` with its stock parts, all in condition 800, and
/// `weapons` by mount anchor.
pub fn garage_vehicle(id: u64, class: &str, weapons: &[(&str, &str)]) -> BroughtVehicle {
    let base = fate_game::content::vehicle(class).expect("a vehicle");
    let slots = base
        .mounts
        .iter()
        .map(|m| (MountSlot::of(&m.anchor), m.part.as_str()))
        .chain(weapons.iter().map(|(a, w)| (weapon_slot(a), *w)));
    let items: Vec<ItemView> = slots
        .zip(id * 1000..)
        .map(|((slot, part), item)| ItemView {
            id: item,
            archetype: ArchetypeId::of(part),
            rarity: Rarity::Common,
            perks: vec![],
            tuning: vec![],
            condition: 800,
            origin: None,
            sandbox: false,
            equipped_on: Some((id, slot)),
            source: ItemSource::Starter,
            chip_stats: vec![],
        })
        .collect();
    BroughtVehicle {
        vehicle: VehicleView {
            id,
            class: VehicleClass::of(class),
            name: format!("Car {id}"),
            frame_item: id * 1000 + 999,
            state: VehicleState::Ok,
            loaner: false,
            fitted: items
                .iter()
                .filter_map(|i| i.equipped_on.map(|(_, slot)| (slot, i.id)))
                .collect(),
            wreck_damage: vec![],
        },
        items,
    }
}

/// What `slot` drives in `world`: the class, the weapon at each mount, and
/// the share of its parts' health.
pub fn driven(world: &bevy_ecs::world::World, slot: usize) -> (String, Vec<(String, String)>, f32) {
    let v = world
        .resource::<Vehicles>()
        .0
        .iter()
        .find(|v| {
            world
                .get::<DriverInput>(v.entity)
                .is_some_and(|d| d.0 == slot)
        })
        .expect("a vehicle");
    let class = world.get::<Vehicle>(v.entity).expect("its id").id.clone();
    let weapons = world.resource::<Armaments>().0[&v.entity]
        .mounts
        .iter()
        .map(|m| (m.anchor.clone(), v.assembly.parts[m.part].part_id.clone()))
        .collect();
    let mounted: Vec<_> = v
        .assembly
        .parts
        .iter()
        .filter(|p| p.anchor.is_some())
        .collect();
    let health = mounted.iter().map(|p| p.health / p.max_health).sum::<f32>();
    (class, weapons, health / mounted.len() as f32)
}
