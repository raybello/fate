//! Vehicle stats for the garage screen (FATE-111): a thin adapter over
//! FATE-33's `fate_game::stats`, turning its structs into the rows and
//! deltas the screen draws.

use bevy_ecs::prelude::*;
use fate_game::garage;
use fate_game::stats::{StatDelta, VehicleStats};
use fate_sim::vehicle::{PartLibrary, VehicleDef};

/// Stat names, in display order.
pub const NAMES: [&str; 9] = [
    "Top speed",
    "Acceleration",
    "Handling",
    "Grip",
    "Traction",
    "Durability",
    "Payload",
    "Efficiency",
    "Resonance",
];

/// `(name, score, raw value as text)` in display order.
pub fn rows(s: &VehicleStats) -> [(&'static str, f32, String); 9] {
    let zero_100 = if s.detail.zero_to_100_s.is_finite() {
        format!("0–100 in {:.1} s", s.detail.zero_to_100_s)
    } else {
        "never reaches 100".into()
    };
    [
        (
            NAMES[0],
            s.top_speed.score,
            format!("{:.0} km/h", s.top_speed.raw),
        ),
        (NAMES[1], s.acceleration.score, zero_100),
        (NAMES[2], s.handling.score, format!("{:.2}", s.handling.raw)),
        (NAMES[3], s.grip.score, format!("μ {:.2}", s.grip.raw)),
        (
            NAMES[4],
            s.traction.score,
            format!("μ {:.2}", s.traction.raw),
        ),
        (
            NAMES[5],
            s.durability.score,
            format!("{:.0} pts", s.durability.raw),
        ),
        (
            NAMES[6],
            s.payload.score,
            format!("{:.0} kg", s.payload.raw),
        ),
        (
            NAMES[7],
            s.efficiency.score,
            format!("{:.1} km/kWh", s.efficiency.raw),
        ),
        (
            NAMES[8],
            s.resonance.score,
            format!("{:.1}", s.resonance.raw),
        ),
    ]
}

/// A [`StatDelta`] as `(name, score change)` in display order.
pub fn delta_rows(d: &StatDelta) -> Vec<(&'static str, f32)> {
    let v = [
        d.top_speed,
        d.acceleration,
        d.handling,
        d.grip,
        d.traction,
        d.durability,
        d.payload,
        d.efficiency,
        d.resonance,
    ];
    NAMES.iter().copied().zip(v).collect()
}

/// Stats of `def` without a live vehicle (FATE-33's scratch-world build).
pub fn preview(def: &VehicleDef, lib: &PartLibrary) -> Result<VehicleStats, String> {
    fate_game::stats::preview(def, lib)
}

/// Score changes from `current` to `with_part`.
pub fn compare(current: &VehicleStats, with_part: &VehicleStats) -> StatDelta {
    fate_game::stats::compare(current, with_part)
}

/// The definition vehicle `e` was last assembled from.
pub fn loadout_of(world: &World, e: Entity) -> Option<VehicleDef> {
    garage::loadout_of(world, e)
}

/// Live stats of vehicle `v`, with current part health.
pub fn stats_of(world: &World, v: usize) -> Option<VehicleStats> {
    garage::stats_of(world, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ART_PICKUP: &str = "vehicle.pickup_4x4_art";

    #[test]
    fn all_terrain_tyres_trade_grip_for_traction() {
        let lib = garage::library();
        let mut street = fate_game::content::vehicle(ART_PICKUP).expect("pickup");
        for m in street
            .mounts
            .iter_mut()
            .filter(|m| m.part.starts_with("tire."))
        {
            m.part = "tire.street".into();
        }
        let mut at = street.clone();
        for m in at.mounts.iter_mut().filter(|m| m.part.starts_with("tire.")) {
            m.part = "tire.all_terrain".into();
        }
        let a = preview(&street, lib).expect("stats");
        let b = preview(&at, lib).expect("stats");
        let d = delta_rows(&compare(&a, &b));
        let get = |n: &str| d.iter().find(|(k, _)| *k == n).map(|(_, v)| *v).unwrap();
        assert!(get("Traction") > 0.0, "{d:?}");
        assert!(get("Grip") < 0.0, "{d:?}");
        assert_eq!(rows(&a).len(), 9);
    }
}
