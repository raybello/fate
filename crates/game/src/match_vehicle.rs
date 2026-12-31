//! A player's own vehicle in a match (FATE-60): the garage vehicle they
//! chose before joining, with its parts, their condition and its weapons, in
//! place of the vehicle the scene gives their slot.
//!
//! The store puts the vehicle in the player's join token
//! ([`fate_meta::BroughtVehicle`]). The activity server turns it into a
//! [`Loadout`] with [`loadout_for`], which checks it, and builds it with
//! [`bring`]. The other players' clients and a replay call [`bring`] with
//! the same loadout, so every world holds the same vehicle. Bots, and
//! players who bring nothing or something that cannot play, keep the
//! scene's vehicle.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use fate_meta::{BroughtVehicle, VehicleState};
use fate_sim::vehicle::{VehicleDef, iso_inv, iso_mul};
use fate_sim::{Isometry, PhysicsWorld};

use crate::craft::CraftError;
use crate::garage::store::{Keys, vehicle_loadout};
use crate::garage::{self, Fitted, GarageRules, Loadout, validate_fit};
use crate::physics::Physics;
use crate::replicate::NetIds;
use crate::vehicle::{DriverInput, Vehicles};
use crate::weapons::{Team, WeaponControl};

/// How far above its resting place the vehicle is put, m, so wheels of
/// another size start clear of the ground.
const LIFT_M: f32 = 0.05;

/// Why a player's vehicle cannot play. The text is shown to the player.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// Wrecked or broken down.
    NotDrivable,
    /// Not a class this build knows, or not one a garage holds.
    Class(String),
    /// A part it cannot drive without is missing.
    Missing(String),
    /// A fitted item does not belong where it is.
    Fit(String),
    /// The activity takes armed vehicles only.
    Unarmed,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotDrivable => write!(f, "it is not in working order"),
            Self::Class(c) => write!(f, "{c} is not a vehicle for matches"),
            Self::Missing(a) => write!(f, "it has no part at {a}"),
            Self::Fit(why) => write!(f, "{why}"),
            Self::Unarmed => write!(
                f,
                "it has no weapon, and this activity takes armed vehicles only"
            ),
        }
    }
}

impl std::error::Error for Refused {}

/// The loadout of the vehicle a player brings, checked against the same
/// rules as the garage: a class a garage holds, every item where it fits,
/// nothing it needs missing and, when `armed_only`, a weapon.
pub fn loadout_for(
    keys: &Keys,
    brought: &BroughtVehicle,
    armed_only: bool,
) -> Result<Loadout, Refused> {
    let (rules, lib, v) = (GarageRules::builtin(), garage::library(), &brought.vehicle);
    if v.state != VehicleState::Ok {
        return Err(Refused::NotDrivable);
    }
    let loadout = if v.loaner {
        // The store keeps no items for the loaner.
        rules.loaner.loadout(lib).map_err(Refused::Fit)?
    } else {
        let items: BTreeMap<_, _> = brought.items.iter().map(|i| (i.id, i)).collect();
        let l = vehicle_loadout(keys, &items, v).map_err(|e| Refused::Class(e.to_string()))?;
        let built: BTreeSet<u64> = l.fitted.values().map(|i| i.instance_id).collect();
        // An item left out is one with no such mount, or a mount part that
        // a weapon stands in for.
        let mounts = l.fitted.values().filter(|i| armed(&i.archetype)).count();
        if v.fitted
            .iter()
            .filter(|(_, id)| !built.contains(id))
            .count()
            > mounts
        {
            return Err(Refused::Fit("it carries an item with no mount".into()));
        }
        l
    };
    let base = crate::content::vehicle(&loadout.vehicle)
        .map_err(|_| Refused::Class(loadout.vehicle.clone()))?;
    if !rules.garageable(&base) {
        return Err(Refused::Class(loadout.vehicle));
    }
    for m in &base.mounts {
        let needed = lib
            .part(&m.part)
            .is_some_and(|p| rules.needs.contains(&p.kind));
        if needed && !loadout.fitted.contains_key(&m.anchor) {
            return Err(Refused::Missing(m.anchor.clone()));
        }
    }
    for (anchor, item) in &loadout.fitted {
        validate_fit(rules, lib, &base, &loadout, anchor, item)
            .map_err(|e| Refused::Fit(e.to_string()))?;
    }
    if armed_only && !loadout.fitted.values().any(|i| armed(&i.archetype)) {
        return Err(Refused::Unarmed);
    }
    crate::stats::preview(&loadout.def(&base), lib).map_err(Refused::Fit)?;
    Ok(loadout)
}

/// Whether part `id` shoots.
fn armed(id: &str) -> bool {
    garage::library()
        .part(id)
        .is_some_and(|p| p.weapon().is_some())
}

/// `loadout` as the bytes the server sends the clients.
pub fn encode(loadout: &Loadout) -> Vec<u8> {
    bincode::serde::encode_to_vec(loadout, bincode::config::standard())
        .expect("a loadout serialises")
}

/// Reads [`encode`]'s bytes.
pub fn decode(bytes: &[u8]) -> Result<Loadout, String> {
    bincode::serde::decode_from_slice(bytes, bincode::config::standard())
        .map(|(l, _)| l)
        .map_err(|e| e.to_string())
}

/// The vehicle player `slot` drives, as an index into [`Vehicles`].
pub fn vehicle_of(world: &World, slot: usize) -> Option<usize> {
    world.get_resource::<Vehicles>()?.0.iter().position(|v| {
        world
            .get::<DriverInput>(v.entity)
            .is_some_and(|d| d.0 == slot)
    })
}

/// Puts `loadout` in place of the vehicle player `slot` drives, where that
/// stands: before the match runs, or when a late joiner takes the slot. The
/// slot, team, ore bed and network id carry over, and Scrapyard Brawl counts
/// it as the player's own. Every world of the match must call this for the
/// same slots in the same order (the server and a replay before the same
/// tick).
/// Returns the new entity.
pub fn bring(world: &mut World, slot: usize, loadout: &Loadout) -> Result<Entity, CraftError> {
    let v = vehicle_of(world, slot)
        .ok_or_else(|| CraftError::Unknown(format!("vehicle of slot {slot}")))?;
    let base = crate::content::vehicle(&loadout.vehicle)
        .map_err(|e| CraftError::Unknown(e.to_string()))?;
    let def: VehicleDef = loadout.def(&base);
    let (old, at) = {
        let e = &world.resource::<Vehicles>().0[v];
        let s = world
            .resource::<Physics>()
            .world
            .body_state(e.assembly.root);
        let root = Isometry {
            pos: s.pos,
            rot: s.rot,
        };
        let mut at = iso_mul(&root, &iso_inv(&e.assembly.parts[0].pose_vs));
        at.pos.y += LIFT_M;
        (e.entity, at)
    };
    let team = world.get::<Team>(old).copied();
    let guns = world.get::<WeaponControl>(old).is_some()
        || loadout.fitted.values().any(|i| armed(&i.archetype));
    let ore = world.get::<crate::quarry::OreLoad>(old).is_some();

    let (new, _) = garage::rebuild(world, v, &def, Some(at))?;

    let mut e = world.entity_mut(new);
    e.insert(Fitted(loadout.fitted.clone()));
    if guns {
        e.insert(WeaponControl::default());
    }
    if let Some(t) = team {
        e.insert(t);
    }
    if ore {
        e.insert(crate::quarry::OreLoad::default());
    }
    garage::apply_condition(world, v, loadout);
    if let Some(mut run) = world.get_resource_mut::<crate::brawl::BrawlRun>() {
        run.own.insert(slot, new);
    }
    if let Some(mut ids) = world.get_resource_mut::<NetIds>() {
        ids.rehome(old, new);
    }
    Ok(new)
}
