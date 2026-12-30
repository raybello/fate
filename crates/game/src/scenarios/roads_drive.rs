//! `test.roads.drive` (FATE-128): the pickup drives one road of the open
//! world's network end to end, headless, steered by a pure-pursuit
//! autopilot: it aims at the road point [`ROAD_LOOKAHEAD_M`] ahead of the
//! nearest one and holds [`ROAD_CRUISE`]. The world is the sandbox's
//! (`data/world_sandbox.ron`). [`RoadsDrive::road`] drives a whole road
//! from its start; the registered scene drives the first road with a
//! tunnel from [`ROAD_LEAD_IN_M`] before the tunnel (else road 0 from its
//! start), so its 60 s go through the cut, the portal and the tunnel.
//!
//! [`RoadProbe`] records what `tests/roads.rs` checks for every road: how
//! far along it got, the lowest a wheel centre went into the ground, the
//! least uprightness, and the farthest it strayed from the centre line.

use std::sync::{Arc, Mutex};

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedPostUpdate, InputFrame, Quat, Tick, Vec3, WorldOrigin};
use fate_core::{Vec2, WorldPos};
use fate_sim::{Isometry, PhysicsWorld};
use fate_world::WorldData;
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::Generator;

use super::{PICKUP, Scenario, SceneModels, SceneView, SandboxParams};
use crate::physics::{self, Physics};
use crate::terrain::{self, Terrain};
use crate::vehicle::{self, DriverInput, Vehicles};
use crate::{content, origin};

/// How far ahead along the road the autopilot aims, m.
pub const ROAD_LOOKAHEAD_M: f32 = 16.0;
/// The look-ahead and cruise speed in and near tunnels, m and m/s.
pub const ROAD_TUNNEL_LOOKAHEAD_M: f32 = 10.0;
/// See [`ROAD_TUNNEL_LOOKAHEAD_M`].
pub const ROAD_TUNNEL_CRUISE: f32 = 10.0;
/// How far before its first tunnel the registered scene starts, m.
pub const ROAD_LEAD_IN_M: f32 = 200.0;
/// Cruise speed, m/s (54 km/h).
pub const ROAD_CRUISE: f32 = 15.0;

/// What a run measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoadProbe {
    /// Index of the road point nearest the pickup, the farthest reached.
    pub reached: usize,
    /// The road's point count.
    pub points: usize,
    /// Smallest signed distance from a wheel centre to the terrain, m.
    pub min_wheel_clearance: f32,
    /// Least `up.y` of the frame (1 upright, 0 on its side).
    pub min_up: f32,
    /// Farthest from the centre line, m.
    pub max_off_m: f32,
    /// Ticks spent in tunnels.
    pub tunnel_ticks: u32,
}

/// The autopilot's slot and what it measured.
#[derive(Resource, Clone, Default)]
pub struct RoadsSlot(pub Arc<Mutex<(InputFrame, RoadProbe)>>);

/// The road being driven, in world metres.
#[derive(Resource, Clone)]
struct Route {
    points: Vec<(Vec2, f32, bool)>,
    frame: fate_sim::BodyHandle,
    wheels: Vec<fate_sim::BodyHandle>,
}

fn abs(p: WorldPos) -> Vec3 {
    p.chunk.as_vec3() * fate_core::CHUNK_SIZE + p.local
}

/// Spawns the open world's tunnel portals (FATE-128) from `placements`:
/// static, at the tunnel mouths.
pub fn spawn_tunnel_portals(app: &mut App, placements: &[fate_world::worldgen::PrefabPlacement]) {
    let wo = *app.world.resource::<WorldOrigin>();
    for pl in placements.iter().filter(|pl| pl.prefab_id == "tunnel_portal") {
        if let Some(p) = fate_world::prefab::get(&pl.prefab_id) {
            crate::scavenge::spawn_prefab(app, p, wo.to_local(pl.pos), pl.rot, pl.seed);
        }
    }
}

/// The registered scene's road and start point: the first road with a
/// tunnel, [`ROAD_LEAD_IN_M`] before it; else road 0 from its start.
pub fn showcase_road(g: &Generator) -> (usize, usize) {
    g.roads()
        .and_then(|n| {
            n.roads.iter().enumerate().find_map(|(i, r)| {
                let (a, _) = r.tunnels().into_iter().next()?;
                let back = (ROAD_LEAD_IN_M / n.params.step_m) as usize;
                Some((i, a.saturating_sub(back)))
            })
        })
        .unwrap_or((0, 0))
}

fn steer(world: &mut World) {
    let Some(slot) = world.get_resource::<RoadsSlot>().cloned() else {
        return;
    };
    let route = world.resource::<Route>().clone();
    let origin = *world.resource::<WorldOrigin>();
    let (pos, fwd, vel, up, wheel_pos) = {
        let p = world.resource::<Physics>();
        let s = p.world.body_state(route.frame);
        let wheels: Vec<Vec3> = route
            .wheels
            .iter()
            .map(|&w| p.world.body_state(w).pos)
            .collect();
        (s.pos, s.rot * Vec3::NEG_Z, s.lin_vel, (s.rot * Vec3::Y).y, wheels)
    };
    let at = abs(origin.to_world(pos));
    let mut g = slot.0.lock().expect("roads slot");
    let probe = &mut g.1;
    // Progress only forward, so a hairpin never sends it back.
    let from = probe.reached;
    let to = (from + 12).min(route.points.len() - 1);
    let flat = Vec2::new(at.x, at.z);
    let (mut best, mut best_d) = (from, f32::MAX);
    for (i, q) in route.points.iter().enumerate().take(to + 1).skip(from) {
        let d = (q.0 - flat).length();
        if d < best_d {
            (best, best_d) = (i, d);
        }
    }
    probe.reached = best;
    probe.max_off_m = probe.max_off_m.max(best_d);
    probe.min_up = probe.min_up.min(up);
    probe.tunnel_ticks += u32::from(route.points[best].2);
    let t = world.resource::<Terrain>();
    for w in wheel_pos {
        let (d, _) = t.world.sample(origin.to_world(w));
        probe.min_wheel_clearance = probe.min_wheel_clearance.min(d);
    }
    // In a tunnel, or within 40 m of one, slower and with a shorter
    // look-ahead, as a driver would in a 9 m bore.
    let near_tunnel = route.points[best..(best + 6).min(route.points.len())]
        .iter()
        .any(|p| p.2);
    let (look, cruise) = if near_tunnel {
        (ROAD_TUNNEL_LOOKAHEAD_M, ROAD_TUNNEL_CRUISE)
    } else {
        (ROAD_LOOKAHEAD_M, ROAD_CRUISE)
    };
    // The aim point: `look` m along the road from the nearest point.
    let mut aim = best;
    let mut run = 0.0;
    while aim + 1 < route.points.len() && run < look {
        run += (route.points[aim + 1].0 - route.points[aim].0).length();
        aim += 1;
    }
    let end = aim + 1 == route.points.len();
    let (target, h, _) = route.points[aim];
    let local_target = origin.to_local(WorldPos::new(
        I64Vec3::ZERO,
        Vec3::new(target.x, h, target.y),
    ));
    g.0 = super::first_host::drive(pos, fwd, vel, local_target, cruise, end);
}

/// The scene.
pub struct RoadsDrive {
    /// Which road of the network to drive.
    pub road: Option<usize>,
    slot: RoadsSlot,
    p: SandboxParams,
}

impl Default for RoadsDrive {
    fn default() -> Self {
        Self {
            road: None,
            slot: RoadsSlot::default(),
            p: SandboxParams::builtin(),
        }
    }
}

impl RoadsDrive {
    /// The scene driving road `road`.
    pub fn road(road: usize) -> Self {
        Self {
            road: Some(road),
            ..Self::default()
        }
    }

    /// What the run measured so far.
    pub fn probe(&self) -> RoadProbe {
        self.slot.0.lock().expect("roads slot").1.clone()
    }
}

impl Scenario for RoadsDrive {
    fn id(&self) -> &'static str {
        "test.roads.drive"
    }
    fn description(&self) -> &'static str {
        "the pickup drives a road of the open world end to end, through its tunnel (FATE-128)"
    }
    fn default_ticks(&self) -> u32 {
        3600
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
            ..SceneView::chase()
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        let g = Generator::open_world(self.p.world_seed(seed));
        let (road, from) = self.road.map_or_else(|| showcase_road(&g), |r| (r, 0));
        let points: Vec<(Vec2, f32, bool)> = g
            .roads()
            .and_then(|n| n.roads.get(road))
            .expect("the open world has this road")
            .points
            .iter()
            .skip(from)
            .map(|p| (p.pos, p.h, p.tunnel))
            .collect();
        let (a, b) = (points[0], points[1]);
        let dir = (b.0 - a.0).normalize_or(Vec2::NEG_Y);
        let yaw = libm::atan2f(-dir.x, -dir.y);
        physics::install(app);
        origin::install(app);
        let placements = g.placements().to_vec();
        let foliage_gen = g.clone();
        let world = WorldData::new(g.seed, Box::new(g));
        terrain::install(app, Terrain::new(world));
        vehicle::install(app);
        spawn_tunnel_portals(app, &placements);
        crate::foliage::install(app, foliage_gen);
        let lib = content::library().expect("embedded part data");
        let def = content::vehicle(PICKUP).expect("embedded vehicle");
        let wo = *app.world.resource::<WorldOrigin>();
        let start = Vec3::new(a.0.x, a.1 + 0.6, a.0.y);
        let local = wo.to_local(WorldPos::new(I64Vec3::ZERO, start));
        let e = vehicle::spawn_vehicle(
            app,
            &def,
            &lib,
            Isometry {
                pos: local,
                rot: Quat::from_xyzw(0.0, libm::sinf(yaw * 0.5), 0.0, libm::cosf(yaw * 0.5)),
            },
        )
        .expect("assemble the pickup");
        app.world.entity_mut(e).insert(DriverInput(0));
        let (frame, wheels) = {
            let v = &app.world.resource::<Vehicles>().0[0];
            (
                v.assembly.root,
                v.assembly.wheels.iter().map(|w| w.body).collect::<Vec<_>>(),
            )
        };
        {
            let mut t = app.world.resource_mut::<Terrain>();
            t.focus.push((frame, false));
            t.focus.extend(wheels.iter().map(|&w| (w, true)));
        }
        app.world.insert_resource(origin::Focus(frame));
        *self.slot.0.lock().expect("roads slot") = (
            InputFrame::default(),
            RoadProbe {
                points: points.len(),
                min_wheel_clearance: f32::MAX,
                min_up: 1.0,
                ..Default::default()
            },
        );
        app.world.insert_resource(Route {
            points,
            frame,
            wheels,
        });
        app.world.insert_resource(self.slot.clone());
        // After the step, before the origin shift (FATE-140: no ambiguous
        // systems; this scene has no damage stage to order it by).
        app.fixed
            .add_systems(steer.in_set(FixedPostUpdate).before(crate::origin::floating_origin));
        terrain::prime(app);
        app.world.init_resource::<CurrentInputs>();
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![self.slot.0.lock().expect("roads slot").0]
    }
}

pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![|| Box::new(RoadsDrive::default())]
}
