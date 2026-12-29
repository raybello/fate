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
/// from an angle the seed picks, under the nest spawn rules
/// (`data/enemies/hollow.ron`, [`crate::ai::spawn`]):
///
/// - **never on screen or close:** a ring point within `min_player_m` of a
///   player or inside a camera's view cone moves around the ring to the
///   nearest allowed spot, then outward in 5 m steps, so no drone pops in on
///   screen; the mission data can set a larger ring;
/// - **the cap:** a wave spawns at most the room left under `max_active`
///   drones near the players; the rest are held and join the next wave.
///
/// The angles come from `libm` (`cosf`, `sinf`), so every platform places the
/// drones on the same bits.
#[derive(Default)]
pub struct HollowSpawner {
    /// Drones a wave could not place (the cap, or no allowed spot), carried
    /// to the next wave of the hold: (kind id, count).
    pub held: Vec<(String, u32)>,
}

/// Steps around the ring per try, of a full turn.
const RING_STEPS: u32 = 48;
/// How far round the ring a point may move, steps each way.
const RING_TRIES: i32 = 12;
/// How far outward, 5 m steps.
const OUT_TRIES: u32 = 40;

impl HollowSpawner {
    /// The nearest allowed spot to the ring point at angle `a`: around the
    /// ring first, then outward. `None` if there is none within reach.
    fn place(
        rules: &crate::ai::SpawnRules,
        centre: Vec3,
        radius_m: f32,
        a: f32,
        players: &[Vec3],
        views: &[crate::ai::ViewCone],
    ) -> Option<Vec3> {
        let step = std::f32::consts::TAU / RING_STEPS as f32;
        for out in 0..=OUT_TRIES {
            let r = radius_m + 5.0 * out as f32;
            for k in 0..=RING_TRIES {
                for sign in [1.0f32, -1.0] {
                    if k == 0 && sign < 0.0 {
                        continue;
                    }
                    let t = a + sign * k as f32 * step;
                    let p = centre + Vec3::new(libm::cosf(t) * r, 1.0, libm::sinf(t) * r);
                    if crate::ai::spawn::point_allowed(rules, p, players, views) {
                        return Some(p);
                    }
                }
            }
        }
        None
    }
}

impl WaveSpawner for HollowSpawner {
    fn spawn(&mut self, world: &mut World, req: &WaveRequest) -> Vec<Entity> {
        let Some((kinds, rules)) = world.get_resource::<crate::ai::HollowFile>().map(|f| {
            (
                f.kinds.iter().map(|k| k.id.clone()).collect::<Vec<_>>(),
                f.spawn,
            )
        }) else {
            return Vec::new();
        };
        // Held drones first, then this wave's.
        let mut queue: Vec<(String, u32)> = std::mem::take(&mut self.held);
        for (id, n) in &req.enemies {
            match queue.iter_mut().find(|(q, _)| q == id) {
                Some(q) => q.1 += n,
                None => queue.push((id.clone(), *n)),
            }
        }
        // The players: every entity a player drives or inhabits (a vehicle,
        // at its frame, or a possessed machine, at its transform); their
        // cameras; and the live drones.
        let players: Vec<Vec3> = {
            let mut q = world.query_filtered::<Entity, With<crate::vehicle::DriverInput>>();
            let mut hosts: Vec<Entity> = q.iter(world).collect();
            // A possessed machine is where the player is, too (FATE-36).
            if let Some(p) = world.get_resource::<crate::possess::Possession>() {
                for h in p.players().map(|p| p.host) {
                    if !hosts.contains(&h) {
                        hosts.push(h);
                    }
                }
            }
            let driven: Vec<(Entity, Option<Vec3>)> = hosts
                .into_iter()
                .map(|e| (e, world.get::<fate_core::Transform>(e).map(|t| t.pos)))
                .collect();
            let p = world.resource::<crate::physics::Physics>();
            let vehicles = world.get_resource::<crate::vehicle::Vehicles>();
            driven
                .into_iter()
                .filter_map(|(e, t)| {
                    vehicles
                        .and_then(|v| v.0.iter().find(|x| x.entity == e))
                        .filter(|x| fate_sim::PhysicsWorld::body_exists(&p.world, x.assembly.root))
                        .map(|x| fate_sim::PhysicsWorld::body_state(&p.world, x.assembly.root).pos)
                        .or(t)
                })
                .collect()
        };
        let views: Vec<crate::ai::ViewCone> = world
            .get_resource::<crate::ai::PlayerViews>()
            .map(|v| v.0.clone())
            .unwrap_or_default();
        let drones: Vec<Vec3> = {
            let mut q = world.query::<&crate::ai::Drone>();
            q.iter(world).map(|d| d.pos).collect()
        };
        let total: u32 = queue.iter().map(|(_, n)| n).sum();
        let room = crate::ai::spawn::room(&rules, &drones, &players);
        let count = total.min(room);
        let start = (req.seed % 3600) as f32 / 3600.0 * std::f32::consts::TAU;
        let mut out = Vec::new();
        let mut k = 0u32;
        for (id, n) in queue.iter_mut() {
            let Some(kind) = kinds.iter().position(|x| x == id) else {
                *n = 0;
                continue;
            };
            while *n > 0 && k < count {
                let a = start + k as f32 / count.max(1) as f32 * std::f32::consts::TAU;
                let Some(pos) = Self::place(&rules, req.centre, req.radius_m, a, &players, &views)
                else {
                    break;
                };
                out.push(crate::ai::spawn_drone(world, kind, pos, None));
                *n -= 1;
                k += 1;
            }
        }
        self.held = queue.into_iter().filter(|(_, n)| *n > 0).collect();
        out
    }
    fn clear(&mut self, _world: &mut World, _hold: &str) {
        // Drones left at the end stay and fight on; the hold just stops
        // counting them. What it still held is dropped with it.
        self.held.clear();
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
