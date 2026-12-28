//! Hollow drone scenarios (FATE-50). Each drives the art pickup past or
//! through drones on flat asphalt; [`HollowProbe`] records what
//! `tests/hollow.rs` checks.
//!
//! | Id | What happens |
//! | --- | --- |
//! | `test.hollow.chase50` | 10 Skitters 45 m beside the road; the pickup passes at 50 km/h and is caught |
//! | `test.hollow.chase90` | The same at 90 km/h: it gets away and they go home |
//! | `test.hollow.nest` | A nest 150 m ahead; the pickup drives through it at 60 km/h, ramming (golden) |
//! | `test.hollow.respawn` | A nest is wiped out by a scripted strike and refills after its respawn time (20 s here) |
//! | `bench.hollow24` | 24 drones chase a pickup driving in a circle (the budget run) |
//! | `test.hollow.gunfight` | 6 Skitters reach a parked pickup and hit it; from 5.5 s its Heavy MG, aimed at the nearest, cuts them down (golden) |

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::Scenario;
use super::pickup_tests::{PICKUP, fixed_box};
use crate::ai::{
    self, Drone, DroneHit, HollowBrain, HollowFile, HollowHits, HollowStats, NestState, Nests,
};
use crate::content;
use crate::physics::{self, Physics};
use crate::vehicle::{self, DriverInput, Vehicles};

/// Where the chase tests' Skitters wait: 45 m right of the road, 260 m on.
pub const CHASE_AT: Vec3 = Vec3::new(45.0, 0.0, -260.0);
/// The nest in `test.hollow.nest`.
pub const NEST_AT: Vec3 = Vec3::new(0.0, 0.0, -150.0);
/// The nest in `test.hollow.respawn`, 100 m from the parked pickup.
pub const RESPAWN_NEST_AT: Vec3 = Vec3::new(100.0, 0.0, 0.0);
/// Where `test.hollow.gunfight`'s Skitters start: 70 m dead ahead.
pub const GUNFIGHT_AT: Vec3 = Vec3::new(0.0, 0.0, -70.0);
/// The tick `test.hollow.gunfight`'s gunner opens fire (5.5 s, when the
/// Skitters have reached the pickup).
pub const GUNFIGHT_FIRE_FROM: u32 = 330;
/// Tick of the scripted strike in `test.hollow.respawn`.
pub const STRIKE_TICK: u32 = 120;
/// `nest_respawn_s` in `test.hollow.respawn`, sped up from 20 minutes.
pub const RESPAWN_S: f32 = 20.0;

/// Which scenario.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum HollowTestKind {
    /// `test.hollow.chase50`.
    Chase50,
    /// `test.hollow.chase90`.
    Chase90,
    /// `test.hollow.nest`.
    Nest,
    /// `test.hollow.respawn`.
    Respawn,
    /// `bench.hollow24`.
    Bench24,
    /// `test.hollow.gunfight`.
    Gunfight,
}

impl HollowTestKind {
    /// The pickup's target speed, m/s (0: parked).
    pub fn speed(self) -> f32 {
        match self {
            Self::Chase50 => 50.0 / 3.6,
            Self::Chase90 => 90.0 / 3.6,
            Self::Nest => 60.0 / 3.6,
            Self::Respawn => 0.0,
            Self::Bench24 => 11.0,
            Self::Gunfight => 0.0,
        }
    }
}

/// What the tests read, per tick.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct HollowProbe {
    /// Pickup position.
    pub pos: Vec<Vec3>,
    /// Pickup speed, m/s.
    pub speed: Vec<f32>,
    /// Live drones.
    pub alive: Vec<u32>,
    /// Drones chasing or attacking.
    pub engaged: Vec<u32>,
    /// Drones going home or at rest.
    pub resting: Vec<u32>,
    /// Attacks so far.
    pub attacks: Vec<u32>,
    /// Nest 0's state: 0 asleep, 1 awake, 2 cleared.
    pub nest: Vec<u8>,
    /// Closest drone to the pickup, m.
    pub closest: Vec<f32>,
    /// The stats at the end of each tick.
    pub stats: HollowStats,
    /// Rounds that hit a drone (`test.hollow.gunfight`).
    pub rounds_hit: u32,
    /// Drone hits that landed on the pickup as `HitEvent`s.
    pub vehicle_hits: u32,
    /// Damage those hits dealt, after armour.
    pub vehicle_damage: f32,
}

/// The scenario's target speed.
#[derive(Resource, Copy, Clone, Debug)]
struct Governor(HollowTestKind);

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

/// `test.hollow.respawn`: wipes the nest out at [`STRIKE_TICK`].
fn strike(
    tick: Res<Tick>,
    v: Res<Vehicles>,
    q: Query<(Entity, &Drone)>,
    mut hits: ResMut<HollowHits>,
) {
    if tick.0 != STRIKE_TICK {
        return;
    }
    let by = v.0.first().map(|e| e.entity);
    for (e, d) in &q {
        hits.0.push(DroneHit {
            drone: e,
            damage: d.hp + 1.0,
            by,
            disable_ticks: 0,
        });
    }
}

/// `test.hollow.gunfight`: the gunner aims at the nearest Skitter, from
/// about the muzzle (0.8 m above and 2.4 m ahead of the pickup's frame).
/// Rounds fly at hundreds of m/s, so it does not lead.
fn aim_at_nearest(
    p: Res<Physics>,
    v: Res<Vehicles>,
    drones: Query<&Drone>,
    mut q: Query<&mut crate::weapons::WeaponControl>,
) {
    let Some(entry) = v.0.first() else { return };
    let s = p.world.body_state(entry.assembly.root);
    let muzzle = s.pos + s.rot * Vec3::new(0.0, 0.8, -2.4);
    let Some(d) = drones.iter().min_by(|a, b| {
        (a.pos - muzzle)
            .length_squared()
            .total_cmp(&(b.pos - muzzle).length_squared())
            .then(a.id.cmp(&b.id))
    }) else {
        return;
    };
    if let Ok(mut c) = q.get_mut(entry.entity) {
        c.aim = (d.pos - muzzle).normalize_or_zero();
    }
}

/// `test.hollow.gunfight`: counts rounds on drones and drone hits on the
/// pickup.
fn record_hits(
    mut rounds: bevy_ecs::message::MessageReader<crate::weapons::TargetHit>,
    mut hits: bevy_ecs::message::MessageReader<crate::weapons::HitEvent>,
    drones: Query<(), With<Drone>>,
    mut probe: ResMut<HollowProbe>,
) {
    probe.rounds_hit += rounds.read().count() as u32;
    for h in hits.read() {
        if drones.get(h.shooter).is_ok() {
            probe.vehicle_hits += 1;
            probe.vehicle_damage += h.damage;
        }
    }
}

fn record(
    p: Res<Physics>,
    v: Res<Vehicles>,
    q: Query<&Drone>,
    nests: Res<Nests>,
    stats: Res<HollowStats>,
    mut probe: ResMut<HollowProbe>,
) {
    let Some(entry) = v.0.first() else { return };
    let s = p.world.body_state(entry.assembly.root);
    probe.pos.push(s.pos);
    probe.speed.push(s.lin_vel.length());
    let (mut alive, mut engaged, mut resting, mut closest) = (0, 0, 0, f32::MAX);
    for d in &q {
        alive += 1;
        match d.brain {
            HollowBrain::Chase | HollowBrain::Attack => engaged += 1,
            HollowBrain::Return | HollowBrain::Dormant => resting += 1,
            _ => {}
        }
        closest = closest.min((d.pos - s.pos).length());
    }
    probe.alive.push(alive);
    probe.engaged.push(engaged);
    probe.resting.push(resting);
    probe.attacks.push(stats.attacks);
    probe.closest.push(closest);
    probe.nest.push(match nests.0.first().map(|n| &n.state) {
        Some(NestState::Awake(_)) => 1,
        Some(NestState::Cleared(_)) => 2,
        _ => 0,
    });
    probe.stats = stats.clone();
}

/// A Hollow scenario. See the module docs.
pub struct HollowTest(pub HollowTestKind);

impl Scenario for HollowTest {
    fn id(&self) -> &'static str {
        match self.0 {
            HollowTestKind::Chase50 => "test.hollow.chase50",
            HollowTestKind::Chase90 => "test.hollow.chase90",
            HollowTestKind::Nest => "test.hollow.nest",
            HollowTestKind::Respawn => "test.hollow.respawn",
            HollowTestKind::Bench24 => "bench.hollow24",
            HollowTestKind::Gunfight => "test.hollow.gunfight",
        }
    }
    fn view(&self) -> super::SceneView {
        super::SceneView::chase()
    }
    fn description(&self) -> &'static str {
        match self.0 {
            HollowTestKind::Chase50 => "10 Skitters catch a pickup passing at 50 km/h (FATE-50)",
            HollowTestKind::Chase90 => "10 Skitters lose a pickup passing at 90 km/h (FATE-50)",
            HollowTestKind::Nest => "pickup rams through a Hollow nest at 60 km/h (FATE-50)",
            HollowTestKind::Respawn => "a cleared nest refills after its respawn time (FATE-50)",
            HollowTestKind::Bench24 => "24 drones chase a circling pickup: AI budget (FATE-50)",
            HollowTestKind::Gunfight => {
                "a parked pickup's MG against 6 Skitters: rounds and hits both ways (FATE-50)"
            }
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.0 {
            HollowTestKind::Chase50 | HollowTestKind::Chase90 => 2400,
            HollowTestKind::Nest => 1500,
            HollowTestKind::Respawn => STRIKE_TICK + crate::ai::ticks(RESPAWN_S) + 240,
            HollowTestKind::Bench24 => 1200,
            HollowTestKind::Gunfight => 1200,
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        physics::install(app);
        vehicle::install(app);
        if self.0 == HollowTestKind::Gunfight {
            crate::damage::install(app);
            crate::weapons::install(app);
        }
        ai::install(app);
        // The alien's abilities, so the combat scenes are playable with them
        // (FATE-51); nothing casts unless a button is pressed.
        crate::ability_systems::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(400.0, 0.5, 1400.0),
            Vec3::new(0.0, -0.5, -1100.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let e = if self.0 == HollowTestKind::Gunfight {
            let e = vehicle::spawn_vehicle(
                app,
                &super::weapons::armed_pickup(),
                crate::garage::library(),
                Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)),
            )
            .expect("assemble the armed pickup");
            app.world.entity_mut(e).insert((
                crate::weapons::WeaponControl::default(),
                crate::weapons::Team(0),
            ));
            e
        } else {
            let lib = content::library().expect("embedded part data");
            let def = content::vehicle(PICKUP).expect("embedded vehicle");
            vehicle::spawn_vehicle(
                app,
                &def,
                &lib,
                Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)),
            )
            .expect("assemble")
        };
        app.world.entity_mut(e).insert(DriverInput(0));
        let f = app.world.resource::<HollowFile>().clone();
        let skitter = f.kind_index("hollow.skitter").expect("skitter");
        let wasp = f.kind_index("hollow.wasp").expect("wasp");
        match self.0 {
            HollowTestKind::Chase50 | HollowTestKind::Chase90 => {
                ai::spawn_group(&mut app.world, skitter, 10, CHASE_AT, 8.0, seed);
            }
            HollowTestKind::Nest => {
                app.world.resource_mut::<Nests>().add(NEST_AT, seed, 0.4);
            }
            HollowTestKind::Respawn => {
                app.world.resource_mut::<HollowFile>().spawn.nest_respawn_s = RESPAWN_S;
                app.world
                    .resource_mut::<Nests>()
                    .add(RESPAWN_NEST_AT, seed, 0.3);
                app.fixed
                    .add_systems(strike.in_set(crate::physics::PreStep::Script).in_set(fate_core::FixedUpdate));
            }
            HollowTestKind::Gunfight => {
                ai::spawn_group(&mut app.world, skitter, 6, GUNFIGHT_AT, 4.0, seed);
                app.fixed.add_systems(
                    (
                        aim_at_nearest
                            .after(crate::weapons::read_weapon_input)
                            .before(crate::weapons::fire_weapons),
                        record_hits.in_set(crate::physics::PostStep::Observe),
                    )
                        .in_set(fate_core::FixedUpdate),
                );
            }
            HollowTestKind::Bench24 => {
                // Keep all 24 alive: the budget is for a full pack.
                app.world.resource_mut::<HollowFile>().ram.min_kmh = f32::MAX;
                ai::spawn_group(
                    &mut app.world,
                    skitter,
                    16,
                    Vec3::new(40.0, 0.0, -40.0),
                    10.0,
                    seed,
                );
                ai::spawn_group(
                    &mut app.world,
                    wasp,
                    8,
                    Vec3::new(-40.0, 0.0, -40.0),
                    10.0,
                    seed ^ 1,
                );
            }
        }
        app.world.insert_resource(Governor(self.0));
        app.fixed.add_systems(
            govern
                .in_set(crate::physics::PreStep::Script)
                .in_set(fate_core::FixedUpdate),
        );
        app.world.init_resource::<HollowProbe>();
        app.fixed
            .add_systems(
                record
                    .in_set(crate::physics::PostStep::Observe)
                    .after(record_hits)
                    .in_set(fate_core::FixedUpdate),
            );
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        if self.0 == HollowTestKind::Gunfight {
            // Parked; holding fire until the pack has reached it, so the
            // drones land hits first. The aim comes from `aim_at_nearest`;
            // the frame's own aim (dead ahead, 3.3 degrees down) is only
            // its starting point.
            let fire = if tick.0 >= GUNFIGHT_FIRE_FROM {
                crate::weapons::BUTTON_FIRE
            } else {
                0
            };
            return vec![InputFrame {
                brake: 255,
                buttons: vehicle::BUTTON_HANDBRAKE | fire,
                aim_yaw: 0,
                aim_pitch: -594,
                ..Default::default()
            }];
        }
        let steer = if self.0 == HollowTestKind::Bench24 {
            InputFrame::axis(0.35)
        } else {
            0
        };
        vec![InputFrame {
            throttle: 127,
            steer,
            ..Default::default()
        }]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(HollowTest(HollowTestKind::Chase50)),
        || Box::new(HollowTest(HollowTestKind::Chase90)),
        || Box::new(HollowTest(HollowTestKind::Nest)),
        || Box::new(HollowTest(HollowTestKind::Respawn)),
        || Box::new(HollowTest(HollowTestKind::Bench24)),
        || Box::new(HollowTest(HollowTestKind::Gunfight)),
    ]
}
