//! `test.scavenge` (FATE-34, spec 06b §14): the FATE-23 pickup drives past
//! two car wrecks on flat voxel ground, stops beside each and holds
//! Interact until the scavenge completes, then digs once with the shovel.
//!
//! The inputs are a fixed script (so replays need nothing else):
//!
//! | Ticks | Input |
//! | --- | --- |
//! | 0–299 | throttle 0.5 |
//! | 300–389 | full brake and handbrake |
//! | 390–569 | brakes + Interact (wreck 1; the hold takes 150 ticks) |
//! | 580–779 | throttle 0.5 |
//! | 780–869 | full brake and handbrake |
//! | 870–1049 | brakes + Interact (wreck 2) |
//! | 1100 | a shovel dig 6 m behind the pickup (mining) |
//!
//! The wrecks stand 3.5 m to the side of where the pickup stops.
//! [`ScavengeProbe`] adds up what each scavenge, pickup and dig gave, which
//! the acceptance test compares with the loot table's ranges.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3, WorldOrigin};
use fate_sim::{BodyHandle, Isometry, PhysicsWorld};
use fate_world::source::LayeredFlatSource;
use fate_world::{Edit, Material, WorldData};

use super::{PICKUP, Scenario};
use crate::content;
use crate::items::Inventory;
use crate::physics::{self, Physics};
use crate::scavenge::{self, BUTTON_INTERACT, Player, ScavengeEvent, ScavengeEvents};
use crate::terrain::{self, EditSource, Terrain};
use crate::vehicle::{self, BUTTON_HANDBRAKE, DriverInput, Vehicles};

/// Ground height, m (as `test.dig.drive`).
const GROUND: f32 = 4.25;
/// Where the pickup comes to rest at each wreck (frame z, m), measured from
/// the script, and the wrecks' sideways offset.
pub const WRECK_AT: [(f32, f32); 2] = [(3.5, -17.8), (-3.5, -25.2)];
/// The tick of the shovel dig.
pub const DIG_TICK: u32 = 1100;

/// What the run gave, by source.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct ScavengeProbe {
    /// Grams per material from finished scavenges.
    pub looted: BTreeMap<String, u32>,
    /// Grams per material from pickups.
    pub collected: BTreeMap<String, u32>,
    /// Grams per material from mining.
    pub mined: BTreeMap<String, u32>,
    /// Scavenges finished.
    pub scavenges: u32,
    /// Highest progress fraction seen.
    pub max_progress: f32,
    /// Ticks with a progress event.
    pub progress_ticks: u32,
    /// Frame z where the pickup stopped, per wreck.
    pub stopped_z: Vec<f32>,
}

#[derive(Resource)]
struct Frame(BodyHandle);

fn probe(
    tick: Res<Tick>,
    ev: Res<ScavengeEvents>,
    frame: Res<Frame>,
    p: Res<Physics>,
    mut probe: ResMut<ScavengeProbe>,
) {
    for e in &ev.events {
        match e {
            ScavengeEvent::Looted { rolls, .. } => {
                probe.scavenges += 1;
                for (id, g) in rolls {
                    *probe.looted.entry(id.clone()).or_default() += g;
                }
            }
            ScavengeEvent::Collected { material, grams } => {
                *probe.collected.entry(material.clone()).or_default() += grams;
            }
            ScavengeEvent::Mined { material, grams } => {
                *probe.mined.entry(material.clone()).or_default() += grams;
            }
            ScavengeEvent::Progress { fraction, .. } => {
                probe.max_progress = probe.max_progress.max(*fraction);
                probe.progress_ticks += 1;
            }
            _ => {}
        }
    }
    if tick.0 == 389 || tick.0 == 869 {
        probe.stopped_z.push(p.world.body_state(frame.0).pos.z);
    }
}

fn dig(
    tick: Res<Tick>,
    frame: Res<Frame>,
    p: Res<Physics>,
    origin: Res<WorldOrigin>,
    mut t: ResMut<Terrain>,
) {
    if t.source != EditSource::Live || tick.0 != DIG_TICK {
        return;
    }
    let at = p.world.body_state(frame.0).pos;
    t.pending.push(Edit::shovel(origin.to_world(Vec3::new(
        at.x,
        GROUND + 0.75,
        at.z + 6.0,
    ))));
}

/// See the module docs.
#[derive(Default)]
pub struct TestScavenge;

impl Scenario for TestScavenge {
    fn id(&self) -> &'static str {
        "test.scavenge"
    }
    fn view(&self) -> super::SceneView {
        super::SceneView::chase()
    }
    fn description(&self) -> &'static str {
        "a pickup scavenges two car wrecks and digs once; loot goes to the inventory (FATE-34)"
    }
    fn default_ticks(&self) -> u32 {
        1160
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
        tr.residency.config.rings = [64.0, 64.0, 64.0];
        tr.residency.config.loads_per_update = 4;
        terrain::install(app, tr);
        scavenge::install(app, Inventory::default());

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
        let (frame, wheels) = {
            let v = app.world.resource::<Vehicles>();
            let a = &v.0.last().expect("spawned").assembly;
            (a.root, a.wheels.iter().map(|w| w.body).collect::<Vec<_>>())
        };
        {
            let mut t = app.world.resource_mut::<Terrain>();
            t.focus.push((frame, false));
            t.focus.extend(wheels.iter().map(|w| (*w, true)));
        }
        let wreck = fate_world::prefab::get("wreck.car").expect("wreck prefab");
        for (i, (x, z)) in WRECK_AT.iter().enumerate() {
            // Each wreck's loot seed comes from the run seed, as a placement's would.
            let s = seed
                .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                .wrapping_add(i as u64 + 1);
            scavenge::spawn_prefab(app, wreck, Vec3::new(*x, GROUND, *z), Quat::IDENTITY, s);
        }
        terrain::prime(app);
        app.world.insert_resource(Player { body: frame });
        app.world.insert_resource(Frame(frame));
        app.world.init_resource::<ScavengeProbe>();
        app.world.init_resource::<CurrentInputs>();
        app.fixed.add_systems(
            (dig.in_set(crate::physics::PreStep::Terrain).before(terrain::TerrainPre), probe.in_set(crate::physics::PostStep::Observe)).in_set(FixedUpdate),
        );
    }

    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        let drive = InputFrame {
            throttle: InputFrame::axis(0.5),
            ..Default::default()
        };
        let brake = |interact: bool| InputFrame {
            brake: 255,
            buttons: BUTTON_HANDBRAKE | if interact { BUTTON_INTERACT } else { 0 },
            ..Default::default()
        };
        // The legs are 270 and 170 ticks: with the auto-shift from playtest
        // finding 10 the truck gets there sooner.
        vec![match t {
            0..270 | 580..750 => drive,
            270..390 | 750..870 => brake(false),
            390..570 | 870..1050 => brake(true),
            _ => brake(false),
        }]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(TestScavenge),
    ]
}
