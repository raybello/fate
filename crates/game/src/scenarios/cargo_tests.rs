//! Cargo-in-the-bed scenarios (FATE-32, spec 06b §11) on the art pickup.
//! [`CargoProbe`] records what `tests/cargo.rs` checks.
//!
//! | Id | What happens |
//! | --- | --- |
//! | `test.cargo.offroad` | 10 crates (6 strapped), 2 minutes at 40 km/h on a rough dirt track |
//! | `test.cargo.brake` | Loose crates, full brake from 60 km/h: they slide into the headboard |
//! | `test.cargo.turn` | Loose crates, full lock at 50 km/h: they slide sideways |
//! | `test.cargo.bump` | Loose crates over the 6 cm hump at 60 km/h: they bounce |
//! | `test.cargo.tilt` | Tailgate off, the parked truck tilted nose-up at 1°/s: loose crates slide out past 31° |
//! | `test.cargo.stow` | Parked for 32 s the cargo stows into the manifest; driving off respawns it |

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::{Surface, VehicleDef};
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, CollisionGroups, Isometry, JointDesc, JointKind,
    PhysicsWorld, Shape, groups,
};

use super::Scenario;
use super::pickup_tests::{HUMP, HUMP_AT, PICKUP, course_height, fixed_box, heightfield_road};
use crate::cargo::{CargoQueue, LoadCargo};
use crate::content;
use crate::physics::{self, Physics};
use crate::vehicle::{self, DriverInput, GroundSurfaces, Vehicles};

/// The art bed's floor height in its own frame, m.
pub const BED_FLOOR_Y: f32 = 0.0818;
/// Small-crate rows along the bed (bed frame z), front to back, m.
pub const ROWS: [f32; 4] = [-0.93, -0.35, 0.23, 0.81];
/// Small-crate columns (bed frame x), clear of the weapon mount, m.
pub const COLS: [f32; 2] = [-0.42, 0.42];
/// Tick at which `test.cargo.brake` brakes.
pub const CARGO_BRAKE_TICK: u32 = 720;
/// Tick at which `test.cargo.turn` turns.
pub const CARGO_TURN_TICK: u32 = 720;
/// `test.cargo.tilt`: degrees per second, and the tick it starts.
pub const TILT_RATE_DEG_S: f32 = 1.0;
/// Tilt starts after the crates weld.
pub const TILT_START: u32 = 120;
/// `test.cargo.stow`: ticks of driving, then of parking, before driving off.
pub const STOW_DRIVE: u32 = 300;
/// Parked until this tick (32 s after stopping at about tick 420).
pub const STOW_PARK_END: u32 = 2400;

/// Which cargo test.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CargoTestKind {
    /// `test.cargo.offroad`.
    Offroad,
    /// `test.cargo.brake`.
    Brake,
    /// `test.cargo.turn`.
    Turn,
    /// `test.cargo.bump`.
    Bump,
    /// `test.cargo.tilt`.
    Tilt,
    /// `test.cargo.stow`.
    Stow,
}

/// Per-tick record for the cargo tests.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct CargoProbe {
    /// Frame speed each tick, m/s.
    pub speed: Vec<f32>,
    /// Live items each tick.
    pub live: Vec<u32>,
    /// Welded items each tick.
    pub welded: Vec<u32>,
    /// Items still strapped each tick.
    pub strapped: Vec<u32>,
    /// Items fallen out so far, each tick.
    pub fallen: Vec<u32>,
    /// Whether the cargo was stowed, each tick.
    pub stowed: Vec<bool>,
    /// Each manifest entry's position in the bed frame, each tick.
    pub local: Vec<Vec<Vec3>>,
    /// Platform tilt each tick, degrees (`test.cargo.tilt`).
    pub tilt_deg: Vec<f32>,
}

fn record(
    p: Res<Physics>,
    v: Res<Vehicles>,
    tilt: Option<Res<Tilt>>,
    mut probe: ResMut<CargoProbe>,
) {
    let Some(e) = v.0.first() else { return };
    let Some(c) = e.cargo.as_ref() else { return };
    probe
        .speed
        .push(p.world.body_state(e.assembly.root).lin_vel.length());
    probe.live.push(c.items.len() as u32);
    probe.welded.push(c.welded() as u32);
    probe
        .strapped
        .push(c.manifest.entries.iter().filter(|x| x.strapped).count() as u32);
    probe.fallen.push(c.fallen);
    probe.stowed.push(c.stowed);
    probe
        .local
        .push(c.manifest.entries.iter().map(|x| x.local_pos).collect());
    probe.tilt_deg.push(tilt.map_or(0.0, |t| t.deg));
}

/// Target speed by kind and tick, m/s.
fn target(kind: CargoTestKind, tick: u32) -> Option<f32> {
    match kind {
        CargoTestKind::Offroad => Some(40.0 / 3.6),
        CargoTestKind::Bump => Some(60.0 / 3.6),
        CargoTestKind::Brake => Some(60.0 / 3.6),
        CargoTestKind::Turn => Some(50.0 / 3.6),
        CargoTestKind::Stow => (!(STOW_DRIVE..STOW_PARK_END).contains(&tick)).then_some(10.0),
        CargoTestKind::Tilt => None,
    }
}

#[derive(Resource, Copy, Clone)]
struct Kind(CargoTestKind);

/// Holds the target speed and, on the tracks, the middle of the road.
fn govern(
    tick: Res<Tick>,
    kind: Res<Kind>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    mut q: Query<&mut vehicle::VehicleController>,
) {
    let Some(entry) = v.0.first() else { return };
    let s = p.world.body_state(entry.assembly.root);
    let speed = s.lin_vel.length();
    let Ok(mut c) = q.get_mut(entry.entity) else {
        return;
    };
    if let Some(t) = target(kind.0, tick.0) {
        c.throttle = c.throttle.min(((t - speed) * 0.5).clamp(0.0, 1.0));
    }
    if matches!(kind.0, CargoTestKind::Offroad | CargoTestKind::Bump)
        && let Some(ctrl) = &entry.controller
    {
        // The bump course's lane keeper (ωn 0.8 rad/s, ζ 0.8).
        let a = -0.64 * s.pos.x - 1.28 * s.lin_vel.x;
        let delta = -a * entry.steer_geometry.0 / (speed.max(3.0) * speed.max(3.0));
        let lock = vehicle::steer_limit(&ctrl.steering, speed);
        c.steer = (-delta / lock).clamp(-0.3, 0.3);
    }
}

/// The off-road track: rolling dirt with ruts that differ side to side, m.
pub fn offroad_height(x: f32, d: f32) -> f32 {
    use std::f32::consts::TAU;
    if d < 30.0 {
        return 0.0;
    }
    let ramp = ((d - 30.0) / 20.0).min(1.0);
    let h = 0.04 * libm::sinf(TAU * d / 9.3)
        + 0.02 * libm::sinf(TAU * d / 4.3 + 1.3)
        + 0.02 * libm::sinf(TAU * (d / 13.7 + x / 5.0))
        + 0.008 * libm::sinf(TAU * (d / 2.3 - x / 2.3) + 0.4);
    h * ramp
}

/// The bump course's hump on its own, m.
pub fn hump_only(x: f32, d: f32) -> f32 {
    if (HUMP_AT - 1.0..HUMP_AT + HUMP.0 + 1.0).contains(&d) {
        course_height(x, d)
    } else {
        0.0
    }
}

/// `test.cargo.tilt`: the platform's tilt and body.
#[derive(Resource, Copy, Clone)]
struct Tilt {
    body: BodyHandle,
    deg: f32,
}

/// Tilts the kinematic platform nose-up about the X axis through the origin.
fn tilt_platform(tick: Res<Tick>, mut p: ResMut<Physics>, mut tilt: ResMut<Tilt>) {
    let dt = p.cfg.dt;
    let t = tick.0.saturating_sub(TILT_START) as f32 * dt;
    let deg = (TILT_RATE_DEG_S * t).min(45.0);
    let w = if tick.0 >= TILT_START && deg < 45.0 {
        TILT_RATE_DEG_S.to_radians()
    } else {
        0.0
    };
    let rot = Quat::from_rotation_x(deg.to_radians());
    let mut s = p.world.body_state(tilt.body);
    s.rot = rot;
    s.pos = rot * Vec3::new(0.0, -0.5, 0.0);
    s.ang_vel = Vec3::new(w, 0.0, 0.0);
    s.lin_vel = s.ang_vel.cross(s.pos);
    p.world.set_body_state(tilt.body, &s);
    tilt.deg = deg;
}

/// A crate placement in the bed frame.
fn at(x: f32, z: f32, layer: u32) -> Isometry {
    Isometry::from_pos(Vec3::new(
        x,
        BED_FLOOR_Y + 0.2 + 0.005 + 0.405 * layer as f32,
        z,
    ))
}

/// The crates each test loads: (pose, strapped).
pub fn load_plan(kind: CargoTestKind) -> Vec<(Isometry, bool)> {
    match kind {
        CargoTestKind::Offroad | CargoTestKind::Stow => {
            let mut v = Vec::new();
            for (r, &z) in ROWS.iter().enumerate() {
                for &x in &COLS {
                    // The front two rows are strapped, the back two loose.
                    v.push((at(x, z, 0), r < 2));
                }
            }
            // Two more stacked on the front row, strapped.
            for &x in &COLS {
                v.push((at(x, ROWS[0], 1), true));
            }
            v
        }
        CargoTestKind::Brake | CargoTestKind::Bump => ROWS[1..3]
            .iter()
            .flat_map(|&z| COLS.iter().map(move |&x| (at(x, z, 0), false)))
            .collect(),
        // On the centre line, clear of the mount, with room to slide sideways.
        CargoTestKind::Turn => vec![(at(0.0, ROWS[0], 0), false), (at(0.0, ROWS[3], 0), false)],
        // Two strapped in the middle, two loose near the open tailgate.
        CargoTestKind::Tilt => vec![
            (at(COLS[0], ROWS[1], 0), true),
            (at(COLS[1], ROWS[1], 0), true),
            (at(COLS[0], ROWS[3], 0), false),
            (at(COLS[1], ROWS[3], 0), false),
        ],
    }
}

/// A cargo test. See the module docs.
pub struct CargoTest(pub CargoTestKind);

impl CargoTest {
    /// Builds the scenario with `def` instead of the embedded pickup.
    pub fn build_with(&mut self, app: &mut App, def: Option<VehicleDef>) {
        physics::install(app);
        vehicle::install(app);
        let lib = content::library().expect("embedded part data");
        let mut def = def.unwrap_or_else(|| content::vehicle(PICKUP).expect("embedded vehicle"));
        let flat = Vec3::new(100.0, 0.5, 700.0);
        let mut at = Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0));
        match self.0 {
            CargoTestKind::Offroad => heightfield_road(
                app,
                offroad_height,
                &[(0.0, 60.0)],
                1600.0,
                1.0,
                Surface::Dirt,
            ),
            CargoTestKind::Bump => heightfield_road(
                app,
                hump_only,
                &[(HUMP_AT, HUMP_AT + HUMP.0)],
                400.0,
                10.0,
                Surface::Asphalt,
            ),
            CargoTestKind::Tilt => {
                // A kinematic platform whose top passes through the origin,
                // and the tailgate taken off.
                if let Some(c) = def.cargo.as_mut() {
                    c.walls.retain(|w| w.name != "tailgate");
                }
                let shape = Shape::Cuboid(Vec3::new(10.0, 0.5, 15.0));
                let body = {
                    let mut p = app.world.resource_mut::<Physics>();
                    let b = p.world.add_body(&BodyDesc {
                        kind: BodyKind::Kinematic,
                        pos: Vec3::new(0.0, -0.5, 0.0),
                        ..Default::default()
                    });
                    let mut c = ColliderDesc::new(shape.clone());
                    c.friction = 1.0;
                    c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
                    p.world.add_collider(b, &c);
                    b
                };
                app.world
                    .resource_mut::<GroundSurfaces>()
                    .by_body
                    .insert(body, Surface::Asphalt);
                let _ = physics::track(
                    app,
                    body,
                    BodyKind::Kinematic,
                    vec![(shape, Isometry::IDENTITY)],
                );
                app.world.insert_resource(Tilt { body, deg: 0.0 });
                // Parked throughout: keep the cargo live rather than stowed.
                app.world
                    .resource_mut::<crate::cargo::CargoContent>()
                    .rules
                    .stow_parked_s = f32::INFINITY;
                app.fixed.add_systems(
                    tilt_platform
                        .in_set(crate::physics::PreStep::Script)
                        .in_set(fate_core::FixedUpdate),
                );
                at = Isometry::from_pos(Vec3::new(0.0, 0.0, 0.0));
            }
            _ => {
                let _ = fixed_box(
                    app,
                    flat,
                    Vec3::new(0.0, -0.5, -650.0),
                    Quat::IDENTITY,
                    Surface::Asphalt,
                );
            }
        }
        let e = vehicle::spawn_vehicle(app, &def, &lib, at).expect("assemble");
        app.world.entity_mut(e).insert(DriverInput(0));
        if self.0 == CargoTestKind::Tilt {
            // Chock the truck to the platform: the test is about the cargo,
            // not whether the tyres hold at 40°.
            let tilt = *app.world.resource::<Tilt>();
            let root = app.world.resource::<Vehicles>().0[0].assembly.root;
            let mut p = app.world.resource_mut::<Physics>();
            let rs = p.world.body_state(root);
            let j = JointDesc::new(
                tilt.body,
                root,
                Isometry {
                    pos: rs.pos - Vec3::new(0.0, -0.5, 0.0),
                    rot: rs.rot,
                },
                Isometry::IDENTITY,
                JointKind::Fixed,
            );
            p.world.add_joint(&j);
        }
        let plan = load_plan(self.0);
        app.world
            .resource_mut::<CargoQueue>()
            .0
            .extend(plan.into_iter().map(|(pose, strapped)| LoadCargo {
                vehicle: 0,
                item_id: "cargo.crate_small".into(),
                at: Some(pose),
                strapped,
            }));
        app.world.insert_resource(Kind(self.0));
        app.fixed.add_systems(
            govern
                .in_set(crate::physics::PreStep::Script)
                .after(tilt_platform)
                .in_set(fate_core::FixedUpdate),
        );
        app.world.init_resource::<CargoProbe>();
        app.fixed.add_systems(
            record
                .in_set(crate::physics::PostStep::Observe)
                .in_set(fate_core::FixedUpdate),
        );
    }
}

impl Scenario for CargoTest {
    fn id(&self) -> &'static str {
        match self.0 {
            CargoTestKind::Offroad => "test.cargo.offroad",
            CargoTestKind::Brake => "test.cargo.brake",
            CargoTestKind::Turn => "test.cargo.turn",
            CargoTestKind::Bump => "test.cargo.bump",
            CargoTestKind::Tilt => "test.cargo.tilt",
            CargoTestKind::Stow => "test.cargo.stow",
        }
    }
    fn view(&self) -> super::SceneView {
        // Above and to the right, looking down into the bed.
        super::SceneView::chase_at(4.5, 4.0, 3.5)
    }
    fn description(&self) -> &'static str {
        match self.0 {
            CargoTestKind::Offroad => {
                "10 crates, 6 strapped, 2 minutes off-road at 40 km/h (06b §11)"
            }
            CargoTestKind::Brake => {
                "loose crates, full brake from 60 km/h: they slide forward (FATE-32)"
            }
            CargoTestKind::Turn => {
                "loose crates, full lock at 50 km/h: they slide sideways (FATE-32)"
            }
            CargoTestKind::Bump => {
                "loose crates over a 6 cm hump at 60 km/h: they bounce (FATE-32)"
            }
            CargoTestKind::Tilt => {
                "tailgate off, tilted nose-up at 1°/s: loose crates slide out past 31° (FATE-32)"
            }
            CargoTestKind::Stow => "parked 32 s the cargo stows; driving off respawns it (FATE-32)",
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.0 {
            // 10 s to reach 40 km/h, then 2 minutes.
            CargoTestKind::Offroad => 7800,
            CargoTestKind::Brake => 1200,
            CargoTestKind::Turn => 1080,
            CargoTestKind::Bump => 1800,
            CargoTestKind::Tilt => TILT_START + 45 * 60,
            CargoTestKind::Stow => STOW_PARK_END + 240,
        }
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        self.build_with(app, None);
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        let throttle = if t >= 30 { InputFrame::axis(1.0) } else { 0 };
        let f = match self.0 {
            CargoTestKind::Offroad | CargoTestKind::Bump => InputFrame {
                throttle,
                ..Default::default()
            },
            CargoTestKind::Brake if t >= CARGO_BRAKE_TICK => InputFrame {
                brake: 255,
                ..Default::default()
            },
            CargoTestKind::Brake => InputFrame {
                throttle,
                ..Default::default()
            },
            CargoTestKind::Turn => InputFrame {
                throttle,
                steer: if t >= CARGO_TURN_TICK {
                    InputFrame::axis(1.0)
                } else {
                    0
                },
                ..Default::default()
            },
            CargoTestKind::Tilt => InputFrame {
                brake: 255,
                ..Default::default()
            },
            CargoTestKind::Stow if (STOW_DRIVE..STOW_PARK_END).contains(&t) => InputFrame {
                brake: 255,
                ..Default::default()
            },
            CargoTestKind::Stow => InputFrame {
                throttle,
                ..Default::default()
            },
        };
        vec![f]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(CargoTest(CargoTestKind::Offroad)),
        || Box::new(CargoTest(CargoTestKind::Brake)),
        || Box::new(CargoTest(CargoTestKind::Turn)),
        || Box::new(CargoTest(CargoTestKind::Bump)),
        || Box::new(CargoTest(CargoTestKind::Tilt)),
        || Box::new(CargoTest(CargoTestKind::Stow)),
    ]
}
