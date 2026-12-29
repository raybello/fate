//! `test.dig.drive` (FATE-29): the FATE-23 pickup drives straight across
//! voxel terrain while a script digs in front of and under it.
//!
//! - From tick 30, a trench across the road at z = −30 m: nine shovel digs,
//!   one every 6 ticks, each a 0.25 m deep cap of the 1 m shovel sphere.
//! - From tick 120, a groove dug 2.5 m ahead of the right front wheel, one
//!   shovel every 4 ticks for 60 digs, so the pickup keeps driving into
//!   ground that was dug a moment before.
//! - At tick 240, an explosion beside the road, whose soil comes back as
//!   clumps that settle and re-voxelise.
//!
//! [`DigProbe`] records what the acceptance test checks: how deep any wheel
//! ever sank into the terrain surface (tunnelling), the lowest the frame went
//! (falling through), and the collider budget per tick.
//!
//! The pickup is the FATE-23 art pickup (`vehicle.pickup_4x4_art`), driven
//! through the vehicle controller (moved from a primitive pickup in FATE-28).

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Tick, Vec3, WorldOrigin, WorldPos};
use fate_sim::{BodyHandle, Isometry, PhysicsWorld};
use fate_world::source::LayeredFlatSource;
use fate_world::voxel::I64Vec3;
use fate_world::{Edit, Material, WorldData};

use super::{PICKUP, Scenario};
use crate::content;
use crate::physics::{self, Physics};
use crate::terrain::{self, EditSource, Terrain};
use crate::vehicle::{self, DriverInput, Vehicles};

/// Ground height, m. Inside chunk layer 0, clear of the chunk border, and
/// between sample rows so the 0.35 m grass layer shows on top and a dig
/// exposes the dirt under it.
const GROUND: f32 = 4.25;

#[derive(Resource)]
struct Car {
    frame: BodyHandle,
    wheels: Vec<BodyHandle>,
}

/// What the run measured; see the module docs.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct DigProbe {
    /// Smallest signed distance from any wheel centre to the terrain surface,
    /// m. A wheel on flat ground reads its tyre radius; a wheel rubbing a
    /// trench wall reads less; a wheel centre inside the ground (tunnelled)
    /// reads below 0.
    pub min_wheel_clearance: f32,
    /// Lowest frame height above the original ground, m.
    pub min_frame_height: f32,
    /// Frame z at the end, m (it drives towards −z).
    pub frame_z: f32,
    /// Most collider rebuilds in one tick.
    pub max_rebuilds: u32,
    /// Most collider work in one tick, ms.
    pub max_collider_ms: f32,
    /// Ticks where a wheel stood on a stale or missing collider.
    pub stale_wheel_ticks: u32,
    /// The tick of `min_wheel_clearance`.
    pub min_wheel_clearance_tick: u32,
}

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z))
}

/// Shovel digs are centred this far above the ground, so each takes out a
/// 0.25 m deep cap: a trench the 0.4 m wheels can drive into and out of.
const SHOVEL_LIFT: f32 = 0.75;

/// From this tick, a shovel every [`GROOVE_EVERY`] ticks just ahead of the
/// right front wheel, for [`GROOVE_DIGS`] digs.
const GROOVE_FROM: u32 = 120;
const GROOVE_EVERY: u32 = 4;
const GROOVE_DIGS: u32 = 60;
/// How far ahead of the wheel the groove is dug, m (about 0.3 s at speed).
const GROOVE_AHEAD: f32 = 2.5;

/// The scripted digs for `tick` that do not depend on the pickup: the trench
/// across the road and the explosion.
pub fn script(tick: u32) -> Vec<Edit> {
    let mut out = Vec::new();
    if (30..84).contains(&tick) && (tick - 30).is_multiple_of(6) {
        let k = (tick - 30) / 6;
        out.push(Edit::shovel(at(
            -3.2 + k as f32 * 0.8,
            GROUND + SHOVEL_LIFT,
            -30.0,
        )));
    }
    if tick == 240 {
        out.push(Edit::explosion(at(-12.0, GROUND, -55.0)));
    }
    out
}

fn dig(
    tick: Res<Tick>,
    car: Res<Car>,
    p: Res<Physics>,
    origin: Res<WorldOrigin>,
    mut t: ResMut<Terrain>,
) {
    if t.source != EditSource::Live {
        return;
    }
    let edits = script(tick.0);
    t.pending.extend(edits);
    let k = tick.0.wrapping_sub(GROOVE_FROM);
    if tick.0 >= GROOVE_FROM && k.is_multiple_of(GROOVE_EVERY) && k / GROOVE_EVERY < GROOVE_DIGS {
        // Ahead of the right front wheel along the frame's forward (−z).
        let fwd = p.world.body_state(car.frame).rot * Vec3::NEG_Z;
        let w = p.world.body_state(car.wheels[1]).pos;
        let target =
            Vec3::new(w.x, GROUND + SHOVEL_LIFT, w.z) + Vec3::new(fwd.x, 0.0, fwd.z) * GROOVE_AHEAD;
        t.pending.push(Edit::shovel(origin.to_world(target)));
    }
}

fn probe(
    tick: Res<Tick>,
    car: Res<Car>,
    p: Res<Physics>,
    t: Res<Terrain>,
    origin: Res<WorldOrigin>,
    mut probe: ResMut<DigProbe>,
) {
    for &w in &car.wheels {
        let pos = p.world.body_state(w).pos;
        let (d, _) = t.world.sample(origin.to_world(pos));
        if d < probe.min_wheel_clearance {
            probe.min_wheel_clearance = d;
            probe.min_wheel_clearance_tick = tick.0;
        }
    }
    let f = p.world.body_state(car.frame).pos;
    probe.min_frame_height = probe.min_frame_height.min(f.y - GROUND);
    probe.frame_z = f.z;
    if let Some(h) = t.colliders.history.last() {
        probe.max_rebuilds = probe.max_rebuilds.max(h.rebuilds);
        probe.max_collider_ms = probe.max_collider_ms.max(h.ms);
        probe.stale_wheel_ticks += u32::from(h.stale_under_wheels > 0);
    }
}

/// See the module docs.
#[derive(Default)]
pub struct DigDrive;

impl Scenario for DigDrive {
    fn id(&self) -> &'static str {
        "test.dig.drive"
    }
    fn view(&self) -> super::SceneView {
        // Higher and further back, to see the digs around the pickup.
        super::SceneView {
            chase_distance: Some(15.0),
            chase_height: Some(9.0),
            // The playtest guide sends players here: plain ground, not the
            // collider debug tint (FATE-53 playtest QA, finding 11).
            plain_ground: true,
            ..super::SceneView::chase()
        }
    }
    fn description(&self) -> &'static str {
        "a pickup drives over voxel terrain while trenches are dug ahead of and under it (FATE-29)"
    }
    fn default_ticks(&self) -> u32 {
        720
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        physics::install(app);
        let world = WorldData::new(
            seed,
            Box::new(LayeredFlatSource {
                height: GROUND,
                top: Material::Grass,
                top_depth: 0.35,
                below: Material::Dirt,
            }),
        );
        let mut tr = Terrain::new(world);
        // Only LOD 0 matters here (colliders reach 56 m), and a few loads per
        // tick spread chunk generation out until FATE-28 moves it to jobs.
        tr.residency.config.rings = [64.0, 64.0, 64.0];
        tr.residency.config.loads_per_update = 4;
        terrain::install(app, tr);

        // The FATE-23 pickup, driven through the vehicle controller.
        vehicle::install(app);
        let lib = content::library().expect("embedded part data");
        let def = content::vehicle(PICKUP).expect("embedded vehicle");
        let e = vehicle::spawn_vehicle(
            app,
            &def,
            &lib,
            Isometry::from_pos(Vec3::new(0.0, GROUND + 0.02, 0.0)),
        )
        .expect("assemble the pickup");
        app.world.entity_mut(e).insert(DriverInput(0));
        let car = {
            let v = app.world.resource::<Vehicles>();
            let a = &v.0.last().expect("spawned").assembly;
            Car {
                frame: a.root,
                wheels: a.wheels.iter().map(|w| w.body).collect(),
            }
        };
        {
            let mut t = app.world.resource_mut::<Terrain>();
            t.focus.push((car.frame, false));
            t.focus.extend(car.wheels.iter().map(|w| (*w, true)));
        }
        terrain::prime(app);
        app.world.insert_resource(car);
        app.world.insert_resource(DigProbe {
            min_frame_height: f32::MAX,
            min_wheel_clearance: f32::MAX,
            ..Default::default()
        });
        app.world.init_resource::<CurrentInputs>();
        app.fixed.add_systems(
            (dig.in_set(crate::physics::PreStep::Terrain).before(terrain::TerrainPre), probe.in_set(crate::physics::PostStep::Observe)).in_set(FixedUpdate),
        );
    }

    /// Half throttle straight ahead: the pickup reaches about 15 m/s.
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame {
            throttle: InputFrame::axis(0.5),
            ..Default::default()
        }]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(DigDrive),
    ]
}
