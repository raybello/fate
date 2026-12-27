//! §20 LOD tiers: step cost with the `bench.fleet30` fleet parked from 100
//! to 800 m from the player, tiers off against on, and the cost of one
//! vehicle's switch between tiers 1 and 2. Release build.
//!
//! ```text
//! cargo run --release -p fate-game --example lod_bench
//! ```
use std::time::Instant;

use fate_core::{App, Quat, Vec3};
use fate_game::physics::{self, Physics};
use fate_game::scenarios::FLEET30;
use fate_game::vehicle::{self, DriverInput, GroundSurfaces, Vehicles};
use fate_game::{content, lod};
use fate_sim::vehicle::Surface;
use fate_sim::{
    BodyDesc, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape, groups,
};

/// Ticks measured, after the settle.
const TICKS: u32 = 600;

fn ground(app: &mut App) {
    let half = Vec3::new(1000.0, 0.5, 1000.0);
    let body = {
        let mut p = app.world.resource_mut::<Physics>();
        let g = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: Vec3::new(0.0, -0.5, 0.0),
            rot: Quat::IDENTITY,
            ..Default::default()
        });
        let mut c = ColliderDesc::new(Shape::Cuboid(half));
        c.friction = 1.0;
        c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
        p.world.add_collider(g, &c);
        g
    };
    app.world
        .resource_mut::<GroundSurfaces>()
        .by_body
        .insert(body, Surface::Asphalt);
}

/// The player's pickup at the origin and the 30-vehicle fleet parked in a
/// line from 100 to 800 m along +X.
fn scene(tiers: bool) -> App {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    if tiers {
        lod::install(&mut app);
    }
    ground(&mut app);
    let lib = content::library().expect("parts");
    let pickup = content::vehicle("vehicle.pickup_4x4_art").expect("pickup");
    let me = vehicle::spawn_vehicle(
        &mut app,
        &pickup,
        &lib,
        Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
    )
    .expect("assemble");
    app.world.entity_mut(me).insert(DriverInput(0));
    for i in 0..30 {
        let def = content::vehicle(FLEET30[i % FLEET30.len()]).expect("vehicle");
        let x = 100.0 + 700.0 * i as f32 / 29.0;
        let z = if i % 2 == 0 { -15.0 } else { 15.0 };
        vehicle::spawn_vehicle(
            &mut app,
            &def,
            &lib,
            Isometry::from_pos(Vec3::new(x, 0.05, z)),
        )
        .expect("assemble");
    }
    app
}

fn percentile(ms: &mut [f64], q: f64) -> f64 {
    ms.sort_by(f64::total_cmp);
    ms[((ms.len() - 1) as f64 * q).round() as usize]
}

/// p50 and p99 step time, ms, and the tier counts at the end.
fn run(tiers: bool) -> (f64, f64, [usize; 4]) {
    let mut app = scene(tiers);
    app.step_ticks(180);
    let mut ms = Vec::with_capacity(TICKS as usize);
    for _ in 0..TICKS {
        let t0 = Instant::now();
        app.step_ticks(1);
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    let mut counts = [0usize; 4];
    for v in &app.world.resource::<Vehicles>().0 {
        counts[v.lod_tier as usize] += 1;
    }
    (percentile(&mut ms, 0.5), percentile(&mut ms, 0.99), counts)
}

/// The cost of moving every fleet vehicle 1 → 2 and back, one at a time:
/// (max ms down, max ms up, mean down, mean up).
fn switch_cost() -> (f64, f64, f64, f64) {
    let mut app = scene(true);
    // Everyone near: the player sits among the fleet.
    let me = app.world.resource::<Vehicles>().0[0].assembly.root;
    let place = |app: &mut App, x: f32| {
        let bodies: Vec<_> = app.world.resource::<Vehicles>().0[0]
            .assembly
            .parts
            .iter()
            .map(|p| p.body)
            .collect();
        let mut p = app.world.resource_mut::<Physics>();
        let dx = x - p.world.body_state(me).pos.x;
        for b in bodies {
            let mut s = p.world.body_state(b);
            s.pos.x += dx;
            p.world.set_body_state(b, &s);
        }
    };
    place(&mut app, 450.0);
    app.step_ticks(180);
    let n = app.world.resource::<Vehicles>().0.len();
    let (mut down, mut up) = (Vec::new(), Vec::new());
    let (mut down_step, mut up_step, mut base_step) = (Vec::new(), Vec::new(), Vec::new());
    // Each fleet vehicle down and back, twice over: 58 switches each way.
    for i in (1..n).chain(1..n) {
        // Down: only this vehicle is far enough, as the player moves away.
        let x = app
            .world
            .resource::<Physics>()
            .world
            .body_state(app.world.resource::<Vehicles>().0[i].assembly.root)
            .pos
            .x;
        let far = x + if x > 450.0 { -400.0 } else { 400.0 };
        place(&mut app, far);
        let before: Vec<u8> = app
            .world
            .resource::<Vehicles>()
            .0
            .iter()
            .map(|v| v.lod_tier)
            .collect();
        let t0 = Instant::now();
        lod::decide_tiers(&mut app.world);
        let dt = t0.elapsed().as_secs_f64() * 1e3;
        let changed = app
            .world
            .resource::<Vehicles>()
            .0
            .iter()
            .zip(&before)
            .filter(|(v, b)| v.lod_tier != **b)
            .count();
        down.push(dt / changed.max(1) as f64);
        let t0 = Instant::now();
        app.step_ticks(1);
        down_step.push(t0.elapsed().as_secs_f64() * 1e3);
        let t0 = Instant::now();
        app.step_ticks(1);
        base_step.push(t0.elapsed().as_secs_f64() * 1e3);
        app.step_ticks(59);
        // Up: the player comes back next to it.
        place(&mut app, x + 30.0);
        let before: Vec<u8> = app
            .world
            .resource::<Vehicles>()
            .0
            .iter()
            .map(|v| v.lod_tier)
            .collect();
        let t0 = Instant::now();
        lod::decide_tiers(&mut app.world);
        let dt = t0.elapsed().as_secs_f64() * 1e3;
        let changed = app
            .world
            .resource::<Vehicles>()
            .0
            .iter()
            .zip(&before)
            .filter(|(v, b)| v.lod_tier != **b)
            .count();
        up.push(dt / changed.max(1) as f64);
        let t0 = Instant::now();
        app.step_ticks(1);
        up_step.push(t0.elapsed().as_secs_f64() * 1e3);
        let t0 = Instant::now();
        app.step_ticks(1);
        base_step.push(t0.elapsed().as_secs_f64() * 1e3);
        app.step_ticks(59);
    }
    let max = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let p99 = |v: &[f64]| {
        let mut w = v.to_vec();
        w.sort_by(f64::total_cmp);
        w[((w.len() - 1) as f64 * 0.99).round() as usize]
    };
    println!(
        "  {} switches each way; the step after a 1 → 2: p99 {:.3} ms, worst {:.3} ms; after a 2 → 1: p99 {:.3} ms, worst {:.3} ms; plain steps: p99 {:.3} ms, worst {:.3} ms",
        down_step.len(),
        p99(&down_step),
        max(&down_step),
        p99(&up_step),
        max(&up_step),
        p99(&base_step),
        max(&base_step)
    );
    println!(
        "  the step after a switch: after 1 → 2 mean {:.3} ms, max {:.3} ms; after 2 → 1 mean {:.3} ms, max {:.3} ms; the step after that mean {:.3} ms, max {:.3} ms",
        mean(&down_step),
        max(&down_step),
        mean(&up_step),
        max(&up_step),
        mean(&base_step),
        max(&base_step)
    );
    (max(&down), max(&up), mean(&down), mean(&up))
}

fn main() {
    let (p50_off, p99_off, _) = run(false);
    let (p50_on, p99_on, counts) = run(true);
    println!("fleet of 30 parked from 100 to 800 m, {TICKS} ticks after a 3 s settle:");
    println!("  tiers off: p50 {p50_off:.3} ms, p99 {p99_off:.3} ms");
    println!(
        "  tiers on:  p50 {p50_on:.3} ms, p99 {p99_on:.3} ms (tier 0/1/2/3: {} / {} / {} / {})",
        counts[0], counts[1], counts[2], counts[3]
    );
    let (dmax, umax, dmean, umean) = switch_cost();
    println!(
        "one vehicle's switch: 1 → 2 mean {dmean:.3} ms, max {dmax:.3} ms; 2 → 1 mean {umean:.3} ms, max {umax:.3} ms"
    );
}
