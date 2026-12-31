//! World enemy area scenarios (FATE-128): areas from `data/world_areas.ron`
//! on flat synthetic ground, until the generated world (`world.sandbox`)
//! carries them. [`AreasProbe`] records what `tests/world_areas.rs` checks.
//!
//! | Id | What happens |
//! | --- | --- |
//! | `test.world.areas` | Areas placed from seed on a 2.6 km square (hills east of x = 300 m, a point of interest 900 m north); the pickup drives north from the settlement at 60 km/h through them |
//! | `test.world.leash` | A T1 nest beside the road; the pickup passes at 40 km/h, slower than a Skitter, and the pack gives up at its 200 m leash |
//! | `test.world.patrol` | A patrol on the plains walks its loop while the parked pickup waits 200 m off, outside its aggro radius |
//! | `test.world.caches` | The caches placed from seed, plus a T1 salvage crate 3 m beside the parked pickup, which holds Interact and empties it |

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::Scenario;
use super::pickup_tests::{PICKUP, fixed_box};
use crate::ai::{self, Drone, HollowBrain, HollowStats};
use crate::content;
use crate::physics::{self, Physics};
use crate::vehicle::{self, DriverInput, Vehicles};
use crate::world_areas::{self, AreaKind, Ground, SpawnArea};

/// Half the side of the synthetic ground, m.
pub const AREAS_HALF_M: f32 = 1300.0;
/// The synthetic world's points of interest.
pub const AREAS_POIS: [Vec3; 1] = [Vec3::new(0.0, 0.0, -900.0)];
/// The leash test's nest: 60 m right of the road, 150 m on.
pub const LEASH_NEST_AT: Vec3 = Vec3::new(60.0, 0.0, -150.0);
/// The patrol test's site, 200 m from the parked pickup.
pub const PATROL_AT: Vec3 = Vec3::new(200.0, 0.0, 0.0);
/// The caches test's crate, beside the parked pickup.
pub const CRATE_AT: Vec3 = Vec3::new(3.2, 0.0, 0.0);
/// The caches test's crate's placement id.
pub const CRATE_ID: u64 = 0xC4A7E;
/// `test.world.caches` holds Interact over these ticks.
pub const INTERACT_TICKS: std::ops::Range<u32> = 60..300;

/// The synthetic ground: flat at 0, hills east of x = 300 m, dry.
pub fn areas_ground(x: f32, _z: f32) -> Ground {
    Ground {
        height: 0.0,
        hills: x > 300.0,
        wet: false,
    }
}

/// The file the synthetic scene plays: the real one, on, within the ground.
pub fn areas_file() -> world_areas::AreasFile {
    let mut f = world_areas::areas().clone();
    f.enabled = true;
    f.max_radius_m = AREAS_HALF_M - 100.0;
    f
}

/// Which scenario.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AreasTestKind {
    /// `test.world.areas`.
    Drive,
    /// `test.world.leash`.
    Leash,
    /// `test.world.patrol`.
    Patrol,
    /// `test.world.caches`.
    Caches,
}

impl AreasTestKind {
    /// The pickup's target speed, m/s (0: parked).
    pub fn speed(self) -> f32 {
        match self {
            Self::Drive => 60.0 / 3.6,
            Self::Leash => 40.0 / 3.6,
            Self::Patrol | Self::Caches => 0.0,
        }
    }
}

/// What the tests read, per tick.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct AreasProbe {
    /// Pickup position.
    pub pos: Vec<Vec3>,
    /// Live drones.
    pub alive: Vec<u32>,
    /// Drones chasing or attacking.
    pub engaged: Vec<u32>,
    /// The farthest any chasing drone was from home, m.
    pub max_from_home: f32,
    /// Live drones' homes this tick (`test.world.patrol`).
    pub homes: Vec<Vec<Vec3>>,
    /// Live drones' positions this tick.
    pub drones: Vec<Vec<Vec3>>,
    /// The stats at the end of each tick.
    pub stats: HollowStats,
}

#[derive(Resource, Copy, Clone, Debug)]
struct Governor(AreasTestKind);

fn govern(
    gov: Res<Governor>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    mut q: Query<&mut vehicle::VehicleController>,
) {
    let Some(entry) = v.0.first() else { return };
    let target = gov.0.speed();
    let speed = p.world.body_state(entry.assembly.root).lin_vel.length();
    if let Ok(mut c) = q.get_mut(entry.entity) {
        if target <= 0.0 {
            c.throttle = 0.0;
            c.brake = 1.0;
            return;
        }
        c.throttle = c.throttle.min(((target - speed) * 0.5).clamp(0.0, 1.0));
    }
}

fn record(p: Res<Physics>, v: Res<Vehicles>, q: Query<&Drone>, stats: Res<HollowStats>, mut probe: ResMut<AreasProbe>) {
    let Some(entry) = v.0.first() else { return };
    let s = p.world.body_state(entry.assembly.root);
    probe.pos.push(s.pos);
    let mut ds: Vec<&Drone> = q.iter().collect();
    ds.sort_by_key(|d| d.id);
    let mut engaged = 0;
    for d in &ds {
        if matches!(d.brain, HollowBrain::Chase | HollowBrain::Attack) {
            engaged += 1;
            probe.max_from_home = probe.max_from_home.max((d.pos - d.home).length());
        }
    }
    probe.alive.push(ds.len() as u32);
    probe.engaged.push(engaged);
    probe.homes.push(ds.iter().map(|d| d.home).collect());
    probe.drones.push(ds.iter().map(|d| d.pos).collect());
    probe.stats = stats.clone();
}

/// One hand-placed area of `kind` at `pos`, tier 0, from the real file's
/// numbers.
pub fn areas_one(kind: AreaKind, pos: Vec3, seed: u64) -> SpawnArea {
    let f = areas_file();
    // Place a world around it and keep the first area of this kind, then
    // move it: the tuning is the file's for tier 0.
    let mut a = world_areas::place(&f, seed, Vec3::ZERO, &[], |x, z| Ground {
        hills: kind == AreaKind::Nest,
        ..areas_ground(x, z)
    })
    .into_iter()
    .find(|a| a.kind == kind)
    .expect("an area of that kind");
    let shift = pos - a.pos;
    a.pos = pos;
    for p in &mut a.tuning.patrol {
        *p += shift;
    }
    a.tier = 0;
    a.from_settlement_m = pos.length();
    a.tuning.count = f.count(kind, 0);
    a.tuning.hp_mult = f.tiers[0].hp_mult;
    a.tuning.loot_suffix = Some(f.tiers[0].loot_suffix.clone());
    a.wasp_share = 0.0;
    a
}

/// A world area scenario. See the module docs.
pub struct AreasTest(pub AreasTestKind);

impl Scenario for AreasTest {
    fn id(&self) -> &'static str {
        match self.0 {
            AreasTestKind::Drive => "test.world.areas",
            AreasTestKind::Leash => "test.world.leash",
            AreasTestKind::Patrol => "test.world.patrol",
            AreasTestKind::Caches => "test.world.caches",
        }
    }
    fn view(&self) -> super::SceneView {
        super::SceneView::chase()
    }
    fn description(&self) -> &'static str {
        match self.0 {
            AreasTestKind::Drive => "world enemy areas from a seed; the pickup drives through them (FATE-128)",
            AreasTestKind::Leash => "a nest's pack gives up a slow pickup at its leash (FATE-128)",
            AreasTestKind::Patrol => "a patrol walks its loop past a parked pickup (FATE-128)",
            AreasTestKind::Caches => "world loot caches; the pickup empties a salvage crate (FATE-128)",
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.0 {
            AreasTestKind::Drive => 60 * 70,
            AreasTestKind::Leash => 60 * 50,
            AreasTestKind::Patrol => 60 * 90,
            AreasTestKind::Caches => 60 * 8,
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        physics::install(app);
        vehicle::install(app);
        ai::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(AREAS_HALF_M, 0.5, AREAS_HALF_M),
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let lib = content::library().expect("embedded part data");
        let def = content::vehicle(PICKUP).expect("embedded vehicle");
        let e = vehicle::spawn_vehicle(app, &def, &lib, Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)))
            .expect("assemble");
        app.world.entity_mut(e).insert(DriverInput(0));
        let areas = match self.0 {
            AreasTestKind::Drive => world_areas::place(&areas_file(), seed, Vec3::ZERO, &AREAS_POIS, areas_ground),
            AreasTestKind::Leash => {
                // Skitters only: a Wasp would hold off and never reach.
                vec![areas_one(AreaKind::Nest, LEASH_NEST_AT, seed)]
            }
            AreasTestKind::Patrol => vec![areas_one(AreaKind::Patrol, PATROL_AT, seed)],
            AreasTestKind::Caches => {
                world_areas::place(&areas_file(), seed, Vec3::ZERO, &AREAS_POIS, areas_ground)
            }
        };
        if self.0 == AreasTestKind::Caches {
            let frame = app.world.resource::<Vehicles>().0[0].assembly.root;
            crate::scavenge::install(app, crate::items::Inventory::default());
            app.world
                .insert_resource(crate::scavenge::Player { body: frame });
            crate::world_caches::add_systems(app);
            let f = areas_file();
            let mut caches = crate::world_caches::place(
                &f,
                seed,
                Vec3::ZERO,
                &areas,
                &AREAS_POIS,
                areas_ground,
            );
            caches.push(crate::world_caches::CachePlacement {
                id: CRATE_ID,
                kind: 0,
                table: format!("{}{}", f.caches.kinds[0].table, f.tiers[0].loot_suffix),
                pos: CRATE_AT,
                yaw: 0.0,
                seed,
                tier: 0,
            });
            crate::world_caches::install(&mut app.world, &f, &caches);
        }
        world_areas::install(&mut app.world, areas);
        app.world.insert_resource(Governor(self.0));
        app.fixed.add_systems(
            govern
                .in_set(crate::physics::PreStep::Script)
                .in_set(fate_core::FixedUpdate),
        );
        app.world.init_resource::<AreasProbe>();
        app.fixed.add_systems(
            record
                .in_set(crate::physics::PostStep::Observe)
                .in_set(fate_core::FixedUpdate),
        );
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        if matches!(self.0, AreasTestKind::Patrol | AreasTestKind::Caches) {
            let interact = if self.0 == AreasTestKind::Caches && INTERACT_TICKS.contains(&tick.0) {
                crate::scavenge::BUTTON_INTERACT
            } else {
                0
            };
            return vec![InputFrame {
                brake: 255,
                buttons: vehicle::BUTTON_HANDBRAKE | interact,
                ..Default::default()
            }];
        }
        vec![InputFrame {
            throttle: 127,
            ..Default::default()
        }]
    }
}

/// This module's scenarios, for the registry.
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(AreasTest(AreasTestKind::Drive)),
        || Box::new(AreasTest(AreasTestKind::Leash)),
        || Box::new(AreasTest(AreasTestKind::Patrol)),
        || Box::new(AreasTest(AreasTestKind::Caches)),
    ]
}
