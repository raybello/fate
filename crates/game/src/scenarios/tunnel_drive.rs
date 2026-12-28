//! `test.tunnel.drive` (FATE-133): a tunnel is dug through a hill and the
//! pickup drives through it.
//!
//! - The hill: a dirt dome 8 m high and 23 m across on flat ground, 40 m
//!   ahead of the pickup.
//! - From tick 30, a script digs the tunnel in 2 m segments, one every 6
//!   ticks, entrance to exit: each segment a box with a flat floor on the
//!   ground (3.2 m wide, 2.6 m high) and a stroke along its top for an
//!   arched roof, 3.8 m at the crown.
//! - From tick 150 the pickup drives straight through.
//! - At tick [`BLAST_TICK`], once it is out, a 20 MJ blast beside the exit
//!   leaves a crater (the GIF in `docs/architecture/world.md`).
//!
//! [`TunnelProbe`] records what `tests/tunnel_drive.rs` checks: the deepest
//! a wheel centre went into the ground, the lowest the frame went, how far
//! it got, and ticks where a wheel stood on a stale collider.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Tick, Vec3, WorldOrigin, WorldPos};
use fate_sim::{BodyHandle, Isometry, PhysicsWorld};
use fate_world::source::LayeredFlatSource;
use fate_world::voxel::I64Vec3;
use fate_world::{Brush, Edit, EditOp, Material, WorldData};

use super::{PICKUP, Scenario, SceneModels, SceneView};
use crate::content;
use crate::physics::{self, Physics};
use crate::terrain::{self, EditSource, Terrain};
use crate::vehicle::{self, DriverInput, Vehicles};

/// Ground height, m (as `test.dig.drive`).
const GROUND: f32 = 4.25;
/// The hill: a sphere of this radius, centred this far below the ground.
const HILL_R: f32 = 12.0;
const HILL_SINK: f32 = 4.0;
/// The hill's centre, along −Z.
pub const HILL_Z: f32 = -40.0;
/// The tunnel runs from here to [`TUNNEL_TO`] along −Z.
const TUNNEL_FROM: f32 = -27.0;
const TUNNEL_TO: f32 = -55.0;
/// One segment every this many ticks from tick 30, each this long.
const DIG_EVERY: u32 = 6;
const SEGMENT_M: f32 = 2.0;
/// Half the tunnel's width and its box height, m.
const HALF_W: f32 = 1.6;
const BOX_H: f32 = 2.6;
/// The roof stroke's radius and its centre above the ground, m.
const ROOF_R: f32 = 1.6;
const ROOF_Y: f32 = 2.2;
/// When the pickup starts to drive.
pub const DRIVE_FROM: u32 = 150;
/// The blast beside the exit, and its energy, kJ.
pub const BLAST_TICK: u32 = 900;
const BLAST_KJ: f32 = 20_000.0;
/// Where the blast goes.
pub const BLAST_AT: Vec3 = Vec3::new(9.0, GROUND, -66.0);

#[derive(Resource)]
struct Car {
    frame: BodyHandle,
    wheels: Vec<BodyHandle>,
}

/// What the run measured; see the module docs.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct TunnelProbe {
    /// Smallest signed distance from a wheel centre to the terrain surface,
    /// m: below 0 means a wheel centre inside the ground.
    pub min_wheel_clearance: f32,
    /// Lowest frame height above the ground, m.
    pub min_frame_height: f32,
    /// Frame z at the end, m (it drives towards −z).
    pub frame_z: f32,
    /// Ticks where a wheel stood on a stale or missing collider.
    pub stale_wheel_ticks: u32,
    /// The tick the last tunnel segment was dug.
    pub dug_tick: u32,
}

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z))
}

/// The segments dug at `tick`: none, or one box and one roof stroke.
pub fn tunnel_script(tick: u32) -> Vec<Edit> {
    let n = ((TUNNEL_FROM - TUNNEL_TO) / SEGMENT_M) as u32;
    if tick < 30 || !(tick - 30).is_multiple_of(DIG_EVERY) || (tick - 30) / DIG_EVERY >= n {
        return Vec::new();
    }
    let k = (tick - 30) / DIG_EVERY;
    let z0 = TUNNEL_FROM - k as f32 * SEGMENT_M;
    let z1 = z0 - SEGMENT_M;
    let boxed = Edit {
        brush: Brush::Box,
        size: Vec3::new(HALF_W, BOX_H * 0.5, SEGMENT_M * 0.5 + 0.05),
        ..Edit::sphere(
            at(0.0, GROUND + BOX_H * 0.5, (z0 + z1) * 0.5),
            1.0,
            EditOp::Remove,
            Material::Air,
        )
    };
    let roof = Edit::stroke(
        at(0.0, GROUND + ROOF_Y, z0),
        at(0.0, GROUND + ROOF_Y, z1),
        ROOF_R,
        EditOp::Remove,
        Material::Air,
    );
    vec![boxed, roof]
}

fn dig(tick: Res<Tick>, mut t: ResMut<Terrain>, mut probe: ResMut<TunnelProbe>) {
    if t.source != EditSource::Live {
        return;
    }
    let edits = tunnel_script(tick.0);
    if !edits.is_empty() {
        probe.dug_tick = tick.0;
    }
    t.pending.extend(edits);
}

fn blast(world: &mut World) {
    if world.resource::<Tick>().0 == BLAST_TICK {
        let _ = terrain::blast(world, BLAST_AT, BLAST_KJ);
    }
}

fn probe(
    car: Res<Car>,
    p: Res<Physics>,
    t: Res<Terrain>,
    origin: Res<WorldOrigin>,
    mut probe: ResMut<TunnelProbe>,
) {
    for &w in &car.wheels {
        let pos = p.world.body_state(w).pos;
        let (d, _) = t.world.sample(origin.to_world(pos));
        probe.min_wheel_clearance = probe.min_wheel_clearance.min(d);
    }
    let f = p.world.body_state(car.frame).pos;
    probe.min_frame_height = probe.min_frame_height.min(f.y - GROUND);
    probe.frame_z = f.z;
    if let Some(h) = t.colliders.history.last() {
        probe.stale_wheel_ticks += u32::from(h.stale_under_wheels > 0);
    }
}

/// The scene.
#[derive(Default)]
pub struct TunnelDrive;

impl Scenario for TunnelDrive {
    fn id(&self) -> &'static str {
        "test.tunnel.drive"
    }
    fn description(&self) -> &'static str {
        "a tunnel is dug through a hill and the pickup drives through it; a blast by the exit (FATE-133)"
    }
    fn default_ticks(&self) -> u32 {
        1020
    }
    fn models(&self) -> Option<SceneModels> {
        Some(SceneModels {
            vehicles: vec![PICKUP],
            ..Default::default()
        })
    }
    fn view(&self) -> SceneView {
        SceneView {
            plain_ground: true,
            ..SceneView::chase_at(9.0, 3.0, 0.0)
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        physics::install(app);
        let mut world = WorldData::new(
            seed,
            Box::new(LayeredFlatSource {
                height: GROUND,
                top: Material::Grass,
                top_depth: 0.35,
                below: Material::Dirt,
            }),
        );
        // Load the hill's chunks before it is raised, so the edit lands.
        for z in -5..2 {
            for x in -3..3 {
                for y in 0..2 {
                    world.load(fate_world::ChunkCoord::new(x, y, z));
                }
            }
        }
        world.apply(&Edit::sphere(
            at(0.0, GROUND - HILL_SINK, HILL_Z),
            HILL_R,
            EditOp::Add,
            Material::Dirt,
        ));
        let mut tr = Terrain::new(world);
        tr.residency.config.rings = [96.0, 96.0, 96.0];
        terrain::install(app, tr);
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
        app.world.insert_resource(TunnelProbe {
            min_frame_height: f32::MAX,
            min_wheel_clearance: f32::MAX,
            ..Default::default()
        });
        app.world.init_resource::<CurrentInputs>();
        app.fixed.add_systems(
            (
                (dig, blast)
                    .chain()
                    .in_set(crate::physics::PreStep::Terrain)
                    .before(terrain::TerrainPre),
                probe.in_set(crate::physics::PostStep::Observe),
            )
                .in_set(FixedUpdate),
        );
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let throttle = if tick.0 >= DRIVE_FROM { 0.45 } else { 0.0 };
        vec![InputFrame {
            throttle: InputFrame::axis(throttle),
            ..Default::default()
        }]
    }
}

pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![|| Box::new(TunnelDrive)]
}
