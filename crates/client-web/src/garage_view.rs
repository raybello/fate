//! The garage screen's link to the game (FATE-111): builds the
//! [`GarageView`] from the world (fitted parts, the inventory, stats) and
//! carries out equips through [`fate_game::garage::fit`].
//!
//! Slots group the vehicle's mounts by part kind: one Tyres slot covers the
//! four wheel anchors, Armour the body panels. Equipping a card fills as many
//! of the slot's mounts as there are matching items (same part and rarity),
//! taking mounts that hold a different part first.

use bevy_ecs::prelude::*;
use fate_game::garage::{self, FittedPart};
use fate_game::items::{Inventory, ItemInstance, MaterialDefs, Rarity, item_flags};
use fate_game::vehicle::Vehicles;
use fate_sim::vehicle::{PartKind, PartStats, VehicleDef};
use fate_ui::garage::{
    Column, GarageView, InventoryCell, PartCard, PartDetail, SlotView, StatBar, StatRow, part_name,
    part_texts,
};

use super::stats;

/// A slot: key, label, column, and whether a part belongs in it.
struct SlotDef {
    key: &'static str,
    label: &'static str,
    column: Column,
    kind: PartKind,
}

/// The part slots. Weapon mounts are not here: each vehicle lists its own
/// (FATE-109), and the screen shows one slot per mount.
const SLOTS: [SlotDef; 11] = [
    SlotDef {
        key: "chip",
        label: "Core chip",
        column: Column::Left,
        kind: PartKind::CoreChip,
    },
    SlotDef {
        key: "engine",
        label: "Engine",
        column: Column::Right,
        kind: PartKind::Engine,
    },
    SlotDef {
        key: "trans",
        label: "Transmission",
        column: Column::Right,
        kind: PartKind::Transmission,
    },
    SlotDef {
        key: "diff",
        label: "Differential",
        column: Column::Right,
        kind: PartKind::Differential,
    },
    SlotDef {
        key: "susp",
        label: "Suspension",
        column: Column::Right,
        kind: PartKind::Suspension,
    },
    SlotDef {
        key: "tire",
        label: "Tyres",
        column: Column::Right,
        kind: PartKind::Tire,
    },
    SlotDef {
        key: "brake",
        label: "Brakes",
        column: Column::Right,
        kind: PartKind::Brake,
    },
    SlotDef {
        key: "armour",
        label: "Armour",
        column: Column::Right,
        kind: PartKind::Panel,
    },
    SlotDef {
        key: "battery",
        label: "Power cell",
        column: Column::Right,
        kind: PartKind::Battery,
    },
    SlotDef {
        key: "cooling",
        label: "Cooling",
        column: Column::Right,
        kind: PartKind::Cooling,
    },
    SlotDef {
        key: "utility",
        label: "Utility",
        column: Column::Right,
        kind: PartKind::Utility,
    },
];

/// Slot keys of weapon mounts: this prefix and the mount's anchor.
const MOUNT_KEY: &str = "mount:";

/// A weapon part (any size).
fn is_weapon(part_id: &str) -> bool {
    garage::library()
        .part(part_id)
        .is_some_and(|p| p.kind == PartKind::WeaponMount)
}

impl SlotDef {
    fn fits(&self, part_id: &str) -> bool {
        let Some(p) = garage::library().part(part_id) else {
            return false;
        };
        p.kind == self.kind
    }
}

fn icon_for(kind: PartKind, part_id: &str) -> String {
    let s = match kind {
        PartKind::Engine => "part.engine",
        PartKind::Transmission => "part.transmission",
        PartKind::Differential => "part.differential",
        PartKind::Battery => "part.battery",
        PartKind::CoreChip => "part.core_chip",
        PartKind::Tire | PartKind::Wheel => "part.tire",
        PartKind::Suspension if part_id.starts_with("hub.") => "part.hub",
        PartKind::Suspension => "part.suspension",
        PartKind::Panel if part_id.contains("door") => "part.panel_door",
        PartKind::Panel if part_id.contains("fender") => "part.panel_fender",
        PartKind::Panel if part_id.contains("roof") => "part.panel_roof",
        PartKind::Panel => "part.panel_hood",
        // The MG variants' own icons (FATE-112 batch 02).
        PartKind::WeaponMount if part_id.starts_with("weapon.mg_light_") => {
            return format!("weapon.mg_{}", &part_id["weapon.mg_light_".len()..]);
        }
        PartKind::WeaponMount => "part.weapon_mount",
        PartKind::Bed => "part.bed",
        _ => "part.frame",
    };
    s.into()
}

fn rarity_name(r: Rarity) -> String {
    format!("{r:?}")
}

/// Key stats for a part's card and the exact numbers for its detail view.
fn part_numbers(part_id: &str) -> (Vec<StatBar>, Vec<StatBar>) {
    let bar = |n: &str, frac: f32, v: String| StatBar {
        name: n.into(),
        frac: frac.clamp(0.0, 1.0),
        value: v,
    };
    let Some(p) = garage::library().part(part_id) else {
        return (Vec::new(), Vec::new());
    };
    let mass = bar("Mass", p.mass / 300.0, format!("{:.0} kg", p.mass));
    let health = bar("Health", p.health / 3000.0, format!("{:.0} hp", p.health));
    let (key, mut exact) = match &p.stats {
        PartStats::Weapon(w) => {
            // The rolled weapon's stats (FATE-49).
            let cfg = fate_game::weapons::WeaponsConfig::builtin();
            match fate_game::weapons::resolve(cfg, &w.archetype, &w.perks) {
                Ok(prof) => {
                    let rate = bar(
                        "Fire rate",
                        prof.rpm / 900.0,
                        format!("{:.0} rpm", prof.rpm),
                    );
                    let dmg = bar("Damage", prof.damage / 40.0, format!("{:.0}", prof.damage));
                    let dps = prof.rpm / 60.0 * prof.damage;
                    let d = bar("DPS", dps / 200.0, format!("{dps:.0}"));
                    let exact = vec![
                        rate.clone(),
                        dmg.clone(),
                        d.clone(),
                        bar(
                            "Stability",
                            prof.stability / 100.0,
                            format!("{:.0}", prof.stability),
                        ),
                        bar("Range", prof.range / 100.0, format!("{:.0}", prof.range)),
                        bar(
                            "Magazine",
                            prof.magazine as f32 / 200.0,
                            prof.magazine.to_string(),
                        ),
                    ];
                    (vec![rate, dmg, d], exact)
                }
                Err(_) => (Vec::new(), Vec::new()),
            }
        }
        PartStats::Tire(t) => {
            let g = bar(
                "Grip",
                f32::from(t.asphalt_grip) / 100.0,
                t.asphalt_grip.to_string(),
            );
            let tr = bar(
                "Traction",
                f32::from(t.offroad_traction) / 100.0,
                t.offroad_traction.to_string(),
            );
            let d = bar(
                "Durability",
                f32::from(t.durability) / 100.0,
                t.durability.to_string(),
            );
            let exact = vec![
                g.clone(),
                tr.clone(),
                d.clone(),
                bar("Radius", t.radius_m / 0.6, format!("{:.2} m", t.radius_m)),
                bar("Width", t.width_m / 0.5, format!("{:.2} m", t.width_m)),
            ];
            (vec![g, tr, d], exact)
        }
        PartStats::Engine(e) => {
            let kw = e
                .torque_curve
                .iter()
                .map(|(rpm, nm)| nm * rpm * std::f32::consts::TAU / 60_000.0)
                .fold(0.0, f32::max);
            let nm = e.torque_curve.iter().map(|(_, nm)| *nm).fold(0.0, f32::max);
            let p = bar("Power", kw / 200.0, format!("{kw:.0} kW"));
            let t = bar("Torque", nm / 400.0, format!("{nm:.0} N·m"));
            let r = bar(
                "Redline",
                e.redline_rpm / 9000.0,
                format!("{:.0} rpm", e.redline_rpm),
            );
            let h = bar(
                "Heat",
                e.heat_per_kw / 2.0,
                format!("{:.1} per kW", e.heat_per_kw),
            );
            (vec![p.clone(), t.clone(), r.clone()], vec![p, t, r, h])
        }
        PartStats::Gearbox(g) => {
            let n = bar(
                "Gears",
                g.ratios.len() as f32 / 8.0,
                g.ratios.len().to_string(),
            );
            let f = bar(
                "Final drive",
                g.final_drive / 6.0,
                format!("{:.2}", g.final_drive),
            );
            let e = bar(
                "Efficiency",
                g.efficiency,
                format!("{:.0}%", g.efficiency * 100.0),
            );
            let s = bar(
                "Shift time",
                g.shift_time_s / 1.0,
                format!("{:.2} s", g.shift_time_s),
            );
            (vec![n.clone(), f.clone(), e.clone()], vec![n, f, e, s])
        }
        PartStats::Diff(d) => {
            let k = bar("Type", 0.5, format!("{:?}", d.kind));
            (vec![k.clone()], vec![k])
        }
        PartStats::Battery(b) => {
            let c = bar(
                "Capacity",
                b.capacity_kwh / 100.0,
                format!("{:.0} kWh", b.capacity_kwh),
            );
            // Endurance at a 25 kW cruise (FATE-97: the cell runs everything).
            let mins = b.capacity_kwh / 25.0 * 60.0;
            let l = bar(
                "Cruise time",
                mins / 180.0,
                format!("{mins:.0} min at 25 kW"),
            );
            (vec![c.clone(), l.clone()], vec![c, l])
        }
        PartStats::Plain => (vec![health.clone()], Vec::new()),
    };
    exact.push(mass);
    exact.push(health);
    (key, exact)
}

fn card(part_id: &str, item: Option<&ItemInstance>, health: f32, count: u32) -> PartCard {
    let lib = garage::library();
    let kind = lib.part(part_id).map_or(PartKind::Frame, |p| p.kind);
    let text = part_texts().iter().find(|t| t.id == part_id);
    let (key, numbers) = part_numbers(part_id);
    let slots = lib.part(part_id).map_or(0, |p| p.perk_slots);
    let perks = item.map(|i| i.perks.clone()).unwrap_or_default();
    let perk_columns = (0..slots)
        .map(|c| match perks.iter().find(|p| p.column == c) {
            Some(p) => vec![(part_name(&p.perk_id), true)],
            None => vec![("Unrolled".to_string(), false)],
        })
        .collect();
    PartCard {
        instance: item.map(|i| i.instance_id),
        count,
        name: part_name(part_id),
        archetype: part_id.into(),
        rarity: rarity_name(item.map_or(Rarity::Common, |i| i.rarity)),
        icon: icon_for(kind, part_id),
        health,
        key_stats: key,
        perk: perks.first().map(|p| part_name(&p.perk_id)),
        deltas: Vec::new(),
        detail: PartDetail {
            intrinsic: text.map_or_else(String::new, |t| t.intrinsic.clone()),
            perk_columns,
            tuning: (0, 0),
            mods: Vec::new(),
            numbers,
            lore: text.map_or_else(String::new, |t| t.lore.clone()),
        },
    }
}

/// The mounts a slot covers on vehicle `v`.
fn slot_parts<'a>(def: &SlotDef, parts: &'a [FittedPart]) -> Vec<&'a FittedPart> {
    parts
        .iter()
        .filter(|p| p.anchor.is_some() && def.fits(&p.part_id))
        .collect()
}

/// Which anchors an equip of `count` × `archetype` fills, in order.
fn anchors_for(
    def: &SlotDef,
    parts: &[FittedPart],
    archetype: &str,
    rarity: Rarity,
    count: usize,
) -> Vec<String> {
    let mut mounts: Vec<&FittedPart> = slot_parts(def, parts)
        .into_iter()
        .filter(|p| p.attached)
        .collect();
    // Mounts holding something different first (a part or a rarity).
    mounts.sort_by_key(|p| {
        p.part_id == archetype && p.item.as_ref().map_or(Rarity::Common, |i| i.rarity) == rarity
    });
    let n = if def.kind == PartKind::Panel {
        1
    } else {
        count
    };
    mounts
        .into_iter()
        .take(n)
        .filter_map(|p| p.anchor.clone())
        .collect()
}

/// The vehicle definition with `archetype` at `anchors`.
fn with_parts(def: &VehicleDef, anchors: &[String], archetype: &str) -> VehicleDef {
    let mut d = def.clone();
    for m in d.mounts.iter_mut().filter(|m| anchors.contains(&m.anchor)) {
        m.part = archetype.into();
    }
    d
}

/// A part's icon id (the workbench, FATE-136).
pub fn part_icon(part_id: &str) -> String {
    let kind = garage::library()
        .part(part_id)
        .map_or(PartKind::Frame, |p| p.kind);
    icon_for(kind, part_id)
}

/// A part's exact numbers as `(name, value)`, as its detail view shows them
/// (the workbench, FATE-136).
pub fn part_stats(part_id: &str) -> Vec<(String, String)> {
    part_numbers(part_id)
        .1
        .into_iter()
        .map(|b| (b.name, b.value))
        .collect()
}

/// Whether `part_id` is a weapon (the workbench groups it so).
pub fn weapon(part_id: &str) -> bool {
    is_weapon(part_id)
}

/// What fitting `count` of a part not made yet would change on vehicle `v`
/// (the workbench, FATE-136): the fitted part it is compared with, and the
/// vehicle's stat changes. `None` without a vehicle, or when the vehicle
/// has nothing of its kind fitted.
pub fn craft_preview(
    world: &mut World,
    v: usize,
    archetype: &str,
    count: u32,
) -> Option<(String, Vec<(String, f32)>)> {
    let entity = world.get_resource::<Vehicles>()?.0.get(v)?.entity;
    let def = stats::loadout_of(world, entity)?;
    let lib = garage::library();
    let parts = garage::fitted_parts(world, v);
    let sd = SLOTS.iter().find(|s| s.fits(archetype))?;
    let fitted = slot_parts(sd, &parts)
        .first()
        .map(|p| part_name(&p.part_id))?;
    let anchors = anchors_for(sd, &parts, archetype, Rarity::Common, count as usize);
    let base = stats::preview(&def, lib).ok()?;
    let with = stats::preview(&with_parts(&def, &anchors, archetype), lib).ok()?;
    let d = stats::delta_rows(&stats::compare(&base, &with))
        .into_iter()
        .map(|(n, d)| (n.to_string(), d))
        .collect();
    Some((fitted, d))
}

/// Stat deltas already worked out: [`stats::preview`] assembles a vehicle in
/// a scratch world, too slow for every option on every frame. Keyed by the
/// current loadout and the candidate (part and mounts); cleared when the
/// loadout changes.
#[derive(Default)]
pub struct DeltaCache {
    loadout: String,
    base: Option<fate_game::stats::VehicleStats>,
    deltas: std::collections::BTreeMap<String, Vec<(String, f32)>>,
    /// The last view and what it was built from.
    view: Option<(u64, GarageView)>,
}

/// What a view depends on, hashed: the vehicle entity, the inventory, part
/// health (to 0.1 %), whether equipping is allowed, and the message.
fn view_key(world: &mut World, v: usize, message: &Option<String>) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let can = garage::can_work_on(world, v);
    let entry = world.get_resource::<Vehicles>()?.0.get(v)?;
    entry.entity.hash(&mut h);
    for e in &entry.parts {
        let hp = world
            .get::<fate_game::vehicle::PartHealth>(*e)
            .map_or(0, |p| (p.current * 10.0) as i64);
        hp.hash(&mut h);
    }
    if let Some(inv) = world.get_resource::<Inventory>() {
        inv.next_instance.hash(&mut h);
        inv.items.len().hash(&mut h);
        for (k, g) in &inv.materials {
            k.hash(&mut h);
            g.hash(&mut h);
        }
    }
    can.hash(&mut h);
    message.hash(&mut h);
    Some(h.finish())
}

/// [`build`], reusing the last view while nothing it depends on changed.
pub fn build_cached(
    world: &mut World,
    v: usize,
    message: Option<String>,
    cache: &mut DeltaCache,
) -> Option<GarageView> {
    let key = view_key(world, v, &message)?;
    if let Some((k, view)) = &cache.view
        && *k == key
    {
        return Some(view.clone());
    }
    let view = build(world, v, message, cache)?;
    cache.view = Some((key, view.clone()));
    Some(view)
}

/// Builds the screen's view of vehicle `v`.
pub fn build(
    world: &mut World,
    v: usize,
    message: Option<String>,
    cache: &mut DeltaCache,
) -> Option<GarageView> {
    let can_equip = garage::can_work_on(world, v);
    let entity = world.get_resource::<Vehicles>()?.0.get(v)?.entity;
    let def = stats::loadout_of(world, entity)?;
    let lib = garage::library();
    let parts = garage::fitted_parts(world, v);
    let current = stats::stats_of(world, v);
    let loadout = format!(
        "{:?}",
        def.mounts
            .iter()
            .map(|m| (&m.anchor, &m.part))
            .collect::<Vec<_>>()
    );
    if cache.loadout != loadout {
        *cache = DeltaCache {
            base: stats::preview(&def, lib).ok(),
            loadout,
            deltas: Default::default(),
            view: None,
        };
    }
    let inv = world
        .get_resource::<Inventory>()
        .cloned()
        .unwrap_or_default();
    // Owned parts grouped by (part, rarity, perks).
    let mut groups: Vec<(ItemInstance, u32)> = Vec::new();
    for it in inv
        .items
        .iter()
        .filter(|i| i.flags & item_flags::CARGO == 0)
    {
        if lib.part(&it.archetype).is_none() {
            continue;
        }
        match groups.iter_mut().find(|(g, _)| {
            g.archetype == it.archetype && g.rarity == it.rarity && g.perks == it.perks
        }) {
            Some((_, n)) => *n += 1,
            None => groups.push((it.clone(), 1)),
        }
    }
    let mut slots = Vec::new();
    // Weapon mounts first: one slot each, labelled as on the HUD (FATE-109).
    for m in garage::weapon_mounts(world, v) {
        let fitted = m
            .fitted
            .as_ref()
            .map(|p| card(&p.part_id, p.item.as_ref(), p.health, 1));
        let options = groups
            .iter()
            .filter(|(it, _)| is_weapon(&it.archetype) && m.size.fits(&it.archetype))
            .map(|(it, n)| card(&it.archetype, Some(it), it.health, *n))
            .collect();
        slots.push(SlotView {
            key: format!("{MOUNT_KEY}{}", m.anchor),
            label: m.label.clone(),
            column: Column::Left,
            fitted,
            options,
            mounts: 1,
        });
    }
    for sd in &SLOTS {
        let mounted = slot_parts(sd, &parts);
        let fitted = mounted
            .iter()
            .max_by_key(|p| p.item.as_ref().map_or(Rarity::Common, |i| i.rarity))
            .map(|p| {
                let mut c = card(&p.part_id, p.item.as_ref(), p.health, 1);
                // A slot of different parts (arms and hubs) names them all.
                let mut names: Vec<String> =
                    mounted.iter().map(|q| part_name(&q.part_id)).collect();
                names.sort();
                names.dedup();
                if names.len() > 1 {
                    c.name = names.join(", ");
                    c.count = 0;
                } else {
                    c.count = mounted.len() as u32;
                }
                c
            });
        let options = groups
            .iter()
            .filter(|(it, _)| sd.fits(&it.archetype))
            .map(|(it, n)| {
                let mut c = card(&it.archetype, Some(it), it.health, *n);
                let anchors = anchors_for(sd, &parts, &it.archetype, it.rarity, *n as usize);
                let key = format!("{}|{anchors:?}", it.archetype);
                c.deltas = match cache.deltas.get(&key) {
                    Some(d) => d.clone(),
                    None => {
                        let d = match (
                            &cache.base,
                            stats::preview(&with_parts(&def, &anchors, &it.archetype), lib),
                        ) {
                            (Some(b), Ok(w)) => stats::delta_rows(&stats::compare(b, &w))
                                .into_iter()
                                .map(|(n, d)| (n.to_string(), d))
                                .collect(),
                            _ => Vec::new(),
                        };
                        cache.deltas.insert(key, d.clone());
                        d
                    }
                };
                c
            })
            .collect();
        slots.push(SlotView {
            key: sd.key.into(),
            label: sd.label.into(),
            column: sd.column,
            fitted,
            options,
            mounts: mounted.len().max(1) as u32,
        });
    }
    let stats = current
        .map(|s| {
            stats::rows(&s)
                .into_iter()
                .map(|(n, score, raw)| StatRow {
                    name: n.into(),
                    score,
                    raw,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut cells: Vec<InventoryCell> = groups
        .iter()
        .map(|(it, n)| {
            let group = if is_weapon(&it.archetype) {
                "Weapon"
            } else {
                SLOTS
                    .iter()
                    .find(|s| s.fits(&it.archetype))
                    .map_or("Other", |s| s.label)
            };
            let c = card(&it.archetype, Some(it), it.health, *n);
            InventoryCell {
                name: c.name.clone(),
                rarity: c.rarity.clone(),
                icon: c.icon.clone(),
                group: group.into(),
                amount: format!("×{n}"),
                card: Some(c),
            }
        })
        .collect();
    let mats = MaterialDefs::builtin();
    for (id, g) in inv.materials.iter().filter(|(_, g)| **g > 0) {
        let def = mats.get(id);
        cells.push(InventoryCell {
            name: def.map_or_else(|| id.clone(), |d| d.name.clone()),
            rarity: rarity_name(def.map_or(Rarity::Common, |d| d.tier)),
            icon: def.map_or_else(
                || format!("material.{}", id.trim_start_matches("mat.")),
                |d| d.icon.clone(),
            ),
            group: "Material".into(),
            amount: if *g >= 1000 {
                format!("{:.0} kg", f64::from(*g) / 1000.0)
            } else {
                format!("{g} g")
            },
            card: None,
        });
    }
    Some(GarageView {
        name: part_name(&def.id),
        class: format!("{:?} · Possessed", def.class).replace("Pickup4x4", "4×4 pickup"),
        lineage_icon: "super.resonance_overload".into(),
        slots,
        stats,
        can_equip,
        equip_hint: "Equip at a garage or workbench".into(),
        cells,
        message,
        // Filled in by GameUi from the player's bindings.
        workbench_key: String::new(),
    })
}

/// Fits `card` into slot `slot_key` of vehicle `v`. Returns a line for the
/// screen.
pub fn equip(
    world: &mut World,
    v: usize,
    slot_key: &str,
    card: &PartCard,
) -> Result<String, String> {
    if let Some(anchor) = slot_key.strip_prefix(MOUNT_KEY) {
        let id = card.instance.ok_or("that part is already fitted")?;
        let name = world
            .get_resource::<Inventory>()
            .and_then(|inv| inv.items.iter().find(|i| i.instance_id == id))
            .map(|i| part_name(&i.archetype))
            .ok_or("the item is gone")?;
        garage::fit(world, v, &[(anchor, id)]).map_err(|e| match e {
            fate_game::craft::CraftError::Incompatible(s)
            | fate_game::craft::CraftError::Unknown(s) => s,
            other => other.to_string(),
        })?;
        return Ok(format!("Fitted {name}"));
    }
    let sd = SLOTS
        .iter()
        .find(|s| s.key == slot_key)
        .ok_or_else(|| format!("no slot {slot_key}"))?;
    let first = card.instance.ok_or("that part is already fitted")?;
    let inv = world
        .get_resource::<Inventory>()
        .cloned()
        .unwrap_or_default();
    let chosen = inv
        .items
        .iter()
        .find(|i| i.instance_id == first)
        .ok_or("the item is gone")?
        .clone();
    // The chosen item first, then identical ones.
    let mut ids = vec![first];
    ids.extend(
        inv.items
            .iter()
            .filter(|i| {
                i.instance_id != first
                    && i.archetype == chosen.archetype
                    && i.rarity == chosen.rarity
                    && i.perks == chosen.perks
            })
            .map(|i| i.instance_id),
    );
    let parts = garage::fitted_parts(world, v);
    let anchors = anchors_for(sd, &parts, &chosen.archetype, chosen.rarity, ids.len());
    if anchors.is_empty() {
        return Err(format!("{} has no free mount", sd.label));
    }
    let swaps: Vec<(&str, u64)> = anchors
        .iter()
        .map(String::as_str)
        .zip(ids.iter().copied())
        .collect();
    garage::fit(world, v, &swaps).map_err(|e| match e {
        // The reason alone reads better on screen.
        fate_game::craft::CraftError::Incompatible(s)
        | fate_game::craft::CraftError::Unknown(s) => s,
        other => other.to_string(),
    })?;
    Ok(format!(
        "Fitted {} ×{}",
        part_name(&chosen.archetype),
        swaps.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_fits_at_most_one_slot() {
        for t in part_texts() {
            let n = SLOTS.iter().filter(|s| s.fits(&t.id)).count();
            assert!(n <= 1, "{} fits {n} slots", t.id);
        }
    }
}
