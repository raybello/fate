//! A synthetic match for the bandwidth benchmark, the size tests and the
//! docs charts: `n` six-wheeled vehicles with parts, each driving its own
//! circle inside a 120 m disc, so every pair is within tier-1 range.

use fate_core::{Quat, Vec3, WorldPos};
use glam::I64Vec3;

use crate::config::NetConfig;
use crate::entity::{EntityKind, EntityState, NetEntity, NetId, WheelState};
use crate::session::Observer;

/// Vehicle `i` of a synthetic match at `tick`, in physical units.
pub fn vehicle_state(i: u32, tick: u32) -> EntityState {
    vehicle_state_at(i, tick as f64 / 60.0)
}

/// Vehicle `i` at time `secs` (fractional ticks too), for ground truth.
pub fn vehicle_state_at(i: u32, secs: f64) -> EntityState {
    let t = secs as f32;
    let fi = i as f32;
    // Circle centres on a spiral inside 50 m; circles of 6 to 10 m.
    let ca = fi * 2.399_963; // golden angle
    let cr = 50.0 * ((fi + 0.5) / 30.0).sqrt();
    let centre = Vec3::new(cr * ca.cos(), 0.0, cr * ca.sin());
    let radius = 6.0 + (i % 5) as f32;
    let speed = 8.0 + (i % 7) as f32; // m/s
    let w = speed / radius;
    let a = w * t + fi;
    let pos = centre
        + Vec3::new(
            radius * a.cos(),
            0.6 + 0.05 * (3.0 * t + fi).sin(),
            radius * a.sin(),
        );
    let heading = -a;
    let rot = Quat::from_rotation_y(heading) * Quat::from_rotation_x(0.02 * (5.0 * t + fi).sin());
    let lin_vel = Vec3::new(
        -radius * w * a.sin(),
        0.15 * (3.0 * t).cos(),
        radius * w * a.cos(),
    );
    let mut s = EntityState {
        id: NetId(i),
        kind: EntityKind::Vehicle,
        pos: WorldPos::new(I64Vec3::new(1000, 0, -2000), pos),
        rot,
        lin_vel,
        ang_vel: Vec3::new(0.01, -w, 0.02),
        wheel_count: 6,
        rpm: 2500.0 + 300.0 * (t + fi).sin(),
        gear: 2 + (i % 3) as i8,
        detached: if i.is_multiple_of(4) {
            0b1000_0000_0100
        } else {
            0
        },
        vital_count: 4,
        ..Default::default()
    };
    for (k, wheel) in s.wheels.iter_mut().take(6).enumerate() {
        *wheel = WheelState {
            spin: speed / 0.4 * t + k as f32,
            steer: if k < 2 { 0.3 } else { 0.0 },
            compression_m: 0.12 + 0.02 * (7.0 * t + k as f32).sin(),
        };
    }
    s.vital_health = [1.0, 0.8, 0.55, 1.0, 0.0, 0.0, 0.0, 0.0];
    s
}

/// The server's records for an `n`-vehicle match at `tick`.
pub fn world(n: u32, tick: u32, cfg: &NetConfig) -> Vec<NetEntity> {
    (0..n)
        .map(|i| NetEntity::quantise(&vehicle_state(i, tick), cfg))
        .collect()
}

/// Client `i`'s observer: it drives vehicle `i`.
pub fn observer(world: &[NetEntity], i: u32) -> Observer {
    let own = &world[i as usize];
    Observer {
        pos_mm: own.pos_mm,
        own: Some(own.id),
        target: None,
    }
}
