//! Projectile cost (FATE-49, spec 07a §10: 500 rounds in flight within
//! 0.3 ms a tick). Twenty parked pickups on flat ground; every tick the
//! rounds in flight are topped up to 500, fired from a 120 m ring at the
//! fleet, and the projectile step alone is timed. Prints the p99 over 600
//! ticks, the median of five runs.
//!
//! ```text
//! cargo run --release -p fate-game --example projectile_bench -- [--out projectiles.json]
//! ```

use std::time::Instant;

use bevy_ecs::message::Messages;
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::Schedule;
use fate_core::{App, Quat, Vec3};
use fate_game::physics;
use fate_game::weapons::{self, HitEvent, Projectile, Projectiles};
use fate_game::{content, garage, scenarios, vehicle};
use fate_sim::Isometry;
use fate_sim::vehicle::Surface;

const ROUNDS: usize = 500;
const TICKS: u32 = 600;

/// A small deterministic generator (the bench needs no shared stream).
struct Lcg(u64);

impl Lcg {
    fn unit(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 40) as f32) / (1u32 << 24) as f32
    }
}

fn build() -> (App, Vec<Vec3>) {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    fate_game::damage::install(&mut app);
    weapons::install(&mut app);
    let _ = scenarios::fixed_box(
        &mut app,
        Vec3::new(200.0, 0.5, 200.0),
        Vec3::new(0.0, -0.5, 0.0),
        Quat::IDENTITY,
        Surface::Asphalt,
    );
    let def = content::vehicle("vehicle.pickup_4x4").expect("pickup");
    let mut at = Vec::new();
    for i in 0..20 {
        let pos = Vec3::new(
            (i % 5) as f32 * 8.0 - 16.0,
            0.02,
            (i / 5) as f32 * 9.0 - 13.5,
        );
        vehicle::spawn_vehicle(&mut app, &def, garage::library(), Isometry::from_pos(pos))
            .expect("assemble");
        at.push(pos + Vec3::Y * 0.8);
    }
    // Settle, and let the weapons systems cache the hit boxes.
    app.step_ticks(30);
    (app, at)
}

fn run() -> f64 {
    let (mut app, targets) = build();
    let mut fly = Schedule::default();
    fly.add_systems(weapons::fly_projectiles);
    let mut rng = Lcg(49);
    let mut ms = Vec::with_capacity(TICKS as usize);
    for _ in 0..TICKS {
        app.step_ticks(1);
        {
            let mut pr = app.world.resource_mut::<Projectiles>();
            while pr.0.len() < ROUNDS {
                let a = rng.unit() * std::f32::consts::TAU;
                let from = Vec3::new(120.0 * libm::cosf(a), 1.2, 120.0 * libm::sinf(a));
                let t = targets[(rng.unit() * targets.len() as f32) as usize % targets.len()];
                let jitter = Vec3::new(rng.unit() - 0.5, rng.unit() - 0.5, rng.unit() - 0.5) * 4.0;
                pr.0.push(Projectile {
                    pos: from,
                    vel: (t + jitter - from).normalize() * 900.0,
                    shooter: Entity::PLACEHOLDER,
                    damage: 0.0,
                    falloff: (120.0, 250.0),
                    travelled: 0.0,
                    tracer: false,
                    model: fate_game::weapons::ProjectileModel::default(),
                    age: 0.0,
                    rewind: None,
                });
            }
        }
        let t0 = Instant::now();
        fly.run(&mut app.world);
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
        app.world.resource_mut::<Messages<HitEvent>>().update();
    }
    ms.sort_by(f64::total_cmp);
    ms[(ms.len() * 99) / 100]
}

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let mut p99: Vec<f64> = (0..5).map(|_| run()).collect();
    p99.sort_by(f64::total_cmp);
    let json = format!(
        "{{\"projectiles500_p99_ms\": {:.4}, \"runs_p99_ms\": {:?}, \"rounds\": {ROUNDS}, \"platform\": \"{}-{}\"}}",
        p99[2],
        p99.iter()
            .map(|v| (v * 1e4).round() / 1e4)
            .collect::<Vec<_>>(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
