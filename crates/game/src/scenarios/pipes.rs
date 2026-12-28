//! Pipe scenes (FATE-52), on flat voxel ground with the player's pickup.
//!
//! **`test.pipes`**: six pipe sections lie across the road at the depot,
//! 20 m ahead, as cargo pickups. The pickup drives through them slowly:
//! each one it passes within the pickup radius is collected and loaded into
//! the bed ([`crate::haul`]). It drives on to the drop-off, 80 m ahead,
//! stops, and unloads them; they are laid there, fixed.
//!
//! **`test.pipes.crash`**: the pickup loads the six pipes loose in the bed
//! and drives off a ramp at 60 km/h. Pipes thrown out of the bed break, and
//! each broken one comes back as a pickup at the depot behind it.
//!
//! [`PipeProbe`] records what the acceptance test checks.

use bevy_ecs::prelude::*;
use fate_core::{App, FixedPostUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{BodyHandle, Isometry, PhysicsWorld};
use fate_world::source::LayeredFlatSource;
use fate_world::{Material, WorldData};

use super::pickup_tests::fixed_box;
use super::{PICKUP, Scenario};
use crate::cargo::{CargoQueue, LoadCargo};
use crate::haul;
use crate::items::Inventory;
use crate::physics::{self, Physics, PhysicsStep};
use crate::scavenge::{self, Player};
use crate::terrain::{self, Terrain};
use crate::vehicle::{self, BUTTON_HANDBRAKE, DriverInput, Vehicles};

/// The item.
pub const PIPE: &str = "cargo.pipe_section";
/// Ground height, m.
pub const PIPE_GROUND: f32 = 4.25;
/// The depot (the pipes' row, across the road), local.
pub const DEPOT_AT: Vec3 = Vec3::new(0.0, PIPE_GROUND, -20.0);
/// The drop-off.
pub const DROP_AT: Vec3 = Vec3::new(0.0, PIPE_GROUND, -80.0);
/// The ramp's foot (`test.pipes.crash`).
pub const PIPE_RAMP_Z: f32 = -110.0;

/// Which scene.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PipeTestKind {
    /// Collect at the depot and unload at the drop-off.
    Haul,
    /// Off a ramp with the pipes loose in the bed.
    Crash,
}

/// What a run recorded.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct PipeProbe {
    /// The most pipes the bed held.
    pub peak_in_bed: u32,
    /// The tick the bed first held all six.
    pub all_loaded_tick: Option<u32>,
    /// Pipes unloaded at the drop-off.
    pub delivered: u32,
    /// Pipes broken.
    pub broken: u32,
    /// Pipes respawned at the depot.
    pub respawned: u32,
    /// The pickup's frame.
    pub frame: BodyHandle,
    /// The pickup's peak speed, m/s.
    pub peak_mps: f32,
    /// Pipes to load into the bed from tick 60, one every 20 ticks
    /// (`test.pipes.crash`; loads queued before the first tick do not land).
    pub preload: u32,
}

fn depot() -> Isometry {
    Isometry {
        pos: DEPOT_AT,
        rot: Quat::IDENTITY,
    }
}

/// The haul each tick: load what was collected, unload when stopped at
/// the drop-off, replace broken pipes at the depot, and record.
fn haul_step(world: &mut World) {
    let tick = world.resource::<Tick>().0;
    let frame = world.resource::<PipeProbe>().frame;
    let preload = world.resource::<PipeProbe>().preload;
    // One every 20 ticks, so each settles before the next finds its spot.
    if tick >= 60 && (tick - 60).is_multiple_of(20) && (tick - 60) / 20 < preload {
        world.resource_mut::<CargoQueue>().0.push(LoadCargo {
            vehicle: 0,
            item_id: PIPE.into(),
            at: None,
            strapped: false,
        });
    }
    let s = world.resource::<Physics>().world.body_state(frame);
    haul::load_collected(world, 0, PIPE);
    let respawned = haul::respawn_broken(world, PIPE, &depot());
    let in_bed = haul::bed_count(world, 0, PIPE);
    let at_drop = Vec3::new(s.pos.x - DROP_AT.x, 0.0, s.pos.z - DROP_AT.z).length() < 6.0;
    let delivered = if at_drop && s.lin_vel.length() < 0.5 {
        let n = haul::unload(world, 0, PIPE);
        let first = world.resource::<PipeProbe>().delivered;
        let drop = Isometry {
            pos: DROP_AT,
            rot: Quat::IDENTITY,
        };
        for k in 0..n {
            haul::place_delivered(world, PIPE, &drop, first + k);
        }
        n
    } else {
        0
    };
    let broken = world
        .resource::<Vehicles>()
        .0
        .first()
        .and_then(|v| v.cargo.as_ref())
        .map_or(0, |c| c.broken);
    let mut p = world.resource_mut::<PipeProbe>();
    p.peak_in_bed = p.peak_in_bed.max(in_bed);
    if in_bed >= 6 && p.all_loaded_tick.is_none() {
        p.all_loaded_tick = Some(tick);
    }
    p.delivered += delivered;
    p.respawned += respawned;
    p.broken = broken;
    p.peak_mps = p.peak_mps.max(s.lin_vel.length());
}

/// `test.pipes` and `test.pipes.crash`.
pub struct PipeTest(pub PipeTestKind);

impl Scenario for PipeTest {
    fn id(&self) -> &'static str {
        match self.0 {
            PipeTestKind::Haul => "test.pipes",
            PipeTestKind::Crash => "test.pipes.crash",
        }
    }
    fn view(&self) -> super::SceneView {
        // The chase camera on plain ground (no collider debug tint).
        super::SceneView {
            plain_ground: true,
            ..super::SceneView::chase()
        }
    }
    fn description(&self) -> &'static str {
        match self.0 {
            PipeTestKind::Haul => {
                "collect six pipe sections at the depot by driving through them, then unload them at the drop-off (FATE-52)"
            }
            PipeTestKind::Crash => {
                "six loose pipe sections in the bed, off a ramp at 60 km/h: the ones thrown out break and come back at the depot (FATE-52)"
            }
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.0 {
            PipeTestKind::Haul => 1800,
            PipeTestKind::Crash => 1100,
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        physics::install(app);
        let world = WorldData::new(
            seed,
            Box::new(LayeredFlatSource {
                height: PIPE_GROUND,
                top: Material::Dirt,
                top_depth: 0.6,
                below: Material::Rock,
            }),
        );
        let mut tr = Terrain::new(world);
        tr.residency.config.rings = [96.0, 96.0, 96.0];
        tr.residency.config.loads_per_update = 8;
        terrain::install(app, tr);
        vehicle::install(app);
        scavenge::install(app, Inventory::default());
        let def = crate::content::vehicle(PICKUP).expect("embedded vehicle");
        let e = vehicle::spawn_vehicle(
            app,
            &def,
            crate::garage::library(),
            Isometry::from_pos(Vec3::new(0.0, PIPE_GROUND + 0.02, 0.0)),
        )
        .expect("the pickup");
        app.world.entity_mut(e).insert(DriverInput(0));
        let frame = app.world.resource::<Vehicles>().0[0].assembly.root;
        app.world.insert_resource(Player { body: frame });
        app.world
            .resource_mut::<Terrain>()
            .focus
            .push((frame, false));
        match self.0 {
            PipeTestKind::Haul => {
                haul::spawn_row(&mut app.world, PIPE, &depot(), 0, 6, false);
            }
            PipeTestKind::Crash => {
                // A 4 m kicker rising about 0.9 m, its top edge 0.9 m up.
                let pitch = 0.23_f32;
                let half = Vec3::new(3.0, 0.15, 2.0);
                let mid_z = PIPE_RAMP_Z - half.z * libm::cosf(pitch);
                fixed_box(
                    app,
                    half,
                    Vec3::new(0.0, PIPE_GROUND + half.z * libm::sinf(pitch) - half.y, mid_z),
                    Quat::from_rotation_x(pitch),
                    Surface::Asphalt,
                );
            }
        }
        app.world.insert_resource(PipeProbe {
            peak_in_bed: 0,
            all_loaded_tick: None,
            delivered: 0,
            broken: 0,
            respawned: 0,
            frame,
            peak_mps: 0.0,
            preload: if self.0 == PipeTestKind::Crash { 6 } else { 0 },
        });
        app.fixed
            .add_systems(haul_step.in_set(FixedPostUpdate).after(PhysicsStep));
        terrain::prime(app);
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        let drive = |throttle: f32| InputFrame {
            throttle: InputFrame::axis(throttle),
            ..Default::default()
        };
        let stop = InputFrame {
            brake: 255,
            buttons: BUTTON_HANDBRAKE,
            ..Default::default()
        };
        vec![match self.0 {
            // Crawl through the depot (the pickups need a moment each),
            // then drive on to the drop-off and stop there.
            PipeTestKind::Haul => match t {
                0..60 => stop,
                60..420 => drive(0.18),
                420..960 => drive(0.45),
                _ => stop,
            },
            // Load at tick 60 and let it settle, then full throttle into
            // the wall.
            PipeTestKind::Crash => match t {
                0..300 => stop,
                _ => drive(1.0),
            },
        }]
    }
}

/// This module's scenarios, for the registry.
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(PipeTest(PipeTestKind::Haul)),
        || Box::new(PipeTest(PipeTestKind::Crash)),
    ]
}
