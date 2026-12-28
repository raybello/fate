//! Hold waves (FATE-52, Mission 2's pump hold): a mission's `holds:` list
//! timed waves of Hollow drones (FATE-50), and the hold spawns them
//! through a [`WaveHook`].
//!
//! The hook is a [`WaveSpawner`] resource: [`NoSpawner`] spawns nothing,
//! and [`HollowSpawner`] places each wave's drones on a ring around the
//! hold's area with `fate_game::ai::spawn_drone`, by kind id
//! (`hollow.skitter`, `hollow.wasp`). A mission inserts the Hollow spawner
//! when the scene has the Hollow installed. The hold keeps what each wave
//! spawned in a [`HoldState`], drops drones as their [`crate::ai::HollowKilled`]
//! messages arrive (for the HUD count), and completes on time alone: kills
//! do not gate it, so a hold passes with zero drones. At the end it calls
//! [`WaveSpawner::clear`].

use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use fate_core::Vec3;
use serde::Deserialize;

/// One wave in a hold.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaveDef {
    /// When it spawns, s into the hold.
    pub at_s: f32,
    /// Drones: (kind id, count).
    pub enemies: Vec<(String, u32)>,
}

/// One hold in a mission file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldDef {
    /// Id, unique in the mission.
    pub id: String,
    /// The area the waves come at.
    pub area: String,
    /// How long it lasts, s, counted only while every machine in `needs_on`
    /// runs.
    pub duration_s: f32,
    /// Tags of the pump stations that must be running.
    #[serde(default)]
    pub needs_on: Vec<String>,
    /// Ring the drones spawn on, m from the area's centre.
    pub spawn_radius_m: f32,
    /// The waves, in order.
    pub waves: Vec<WaveDef>,
}

impl HoldDef {
    /// Checks the numbers.
    pub fn check(&self) -> Result<(), String> {
        if self.duration_s <= 0.0 || self.spawn_radius_m <= 0.0 {
            return Err(format!(
                "hold {}: duration_s and spawn_radius_m must be positive",
                self.id
            ));
        }
        if self.waves.windows(2).any(|w| w[0].at_s > w[1].at_s) {
            return Err(format!("hold {}: waves must be in order", self.id));
        }
        Ok(())
    }
}

/// What a wave asks the spawner for.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveRequest {
    /// The hold's id.
    pub hold: String,
    /// The wave's index, from 0.
    pub wave: u32,
    /// Drones: (kind id, count).
    pub enemies: Vec<(String, u32)>,
    /// The area's centre, local.
    pub centre: Vec3,
    /// The ring they spawn on, m.
    pub radius_m: f32,
    /// The tick it spawns on.
    pub tick: u64,
    /// A seed from the run's seed, the hold and the wave.
    pub seed: u64,
}

/// Spawns a hold's waves.
pub trait WaveSpawner: Send + Sync {
    /// Spawns `req`'s drones. Returns their entities.
    fn spawn(&mut self, world: &mut World, req: &WaveRequest) -> Vec<Entity>;
    /// The hold `hold` ended: tidy up what it left.
    fn clear(&mut self, world: &mut World, hold: &str);
}

/// The hook a mission's holds spawn through.
#[derive(Resource)]
pub struct WaveHook(pub Box<dyn WaveSpawner>);

impl Default for WaveHook {
    fn default() -> Self {
        Self(Box::new(NoSpawner))
    }
}

/// Spawns nothing.
pub struct NoSpawner;

impl WaveSpawner for NoSpawner {
    fn spawn(&mut self, _world: &mut World, _req: &WaveRequest) -> Vec<Entity> {
        Vec::new()
    }
    fn clear(&mut self, _world: &mut World, _hold: &str) {}
}

/// Spawns Hollow drones (FATE-50) on a ring around the area, evenly spaced
/// from an angle the seed picks.
pub struct HollowSpawner;

impl WaveSpawner for HollowSpawner {
    fn spawn(&mut self, world: &mut World, req: &WaveRequest) -> Vec<Entity> {
        let Some(kinds) = world
            .get_resource::<crate::ai::HollowFile>()
            .map(|f| f.kinds.iter().map(|k| k.id.clone()).collect::<Vec<_>>())
        else {
            return Vec::new();
        };
        let total: u32 = req.enemies.iter().map(|(_, n)| n).sum();
        let start = (req.seed % 3600) as f32 / 3600.0 * std::f32::consts::TAU;
        let mut out = Vec::new();
        let mut k = 0u32;
        for (id, n) in &req.enemies {
            let Some(kind) = kinds.iter().position(|x| x == id) else {
                continue;
            };
            for _ in 0..*n {
                let a = start + k as f32 / total.max(1) as f32 * std::f32::consts::TAU;
                let pos = req.centre
                    + Vec3::new(a.cos(), 1.0, a.sin()) * Vec3::new(req.radius_m, 1.0, req.radius_m);
                out.push(crate::ai::spawn_drone(world, kind, pos, None));
                k += 1;
            }
        }
        out
    }
    fn clear(&mut self, _world: &mut World, _hold: &str) {
        // Drones left at the end stay and fight on; the hold just stops
        // counting them.
    }
}

/// The running hold.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct HoldState {
    /// The hold's id.
    pub hold: String,
    /// Seconds counted (only while its machines run).
    pub elapsed_s: f32,
    /// Waves spawned so far.
    pub waves_spawned: u32,
    /// Drones spawned and not yet killed.
    pub alive: BTreeSet<Entity>,
    /// Drones spawned in all.
    pub spawned: u32,
    /// Drones killed.
    pub killed: u32,
}

/// The seed for wave `wave` of hold `hold`.
pub fn wave_seed(run_seed: u64, hold: &str, wave: u32) -> u64 {
    hold.bytes()
        .chain(wave.to_le_bytes())
        .fold(run_seed ^ 0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_seeds_differ_by_hold_and_wave() {
        let a = wave_seed(1, "pump_hold", 0);
        assert_ne!(a, wave_seed(1, "pump_hold", 1));
        assert_ne!(a, wave_seed(1, "other", 0));
        assert_eq!(a, wave_seed(1, "pump_hold", 0));
    }
}
