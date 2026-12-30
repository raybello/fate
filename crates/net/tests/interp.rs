//! FATE-58 acceptance: remote vehicles drawn from snapshots that crossed
//! `sim_link` at 100 ms ± 20 ms with 2 % loss, against the server's own
//! path at the same instant.

use fate_core::{Quat, Vec3, WorldPos};
use fate_net::entity::{EntityKind, EntityState, NetEntity, NetId};
use fate_net::interp::{InterpConfig, Mode, RemoteVehicles};
use fate_net::predict::TICK_US;
use fate_net::session::{ClientConn, ClientIncoming, ServerConn};
use fate_net::sim_link::{LinkConfig, SimLink};
use fate_net::{NetConfig, synth};
use glam::I64Vec3;

const NEAR: u32 = 10;
const FAR: NetId = NetId(NEAR);

/// A vehicle 700 m out (tier 3: pose only, every third snapshot) driving a
/// straight line at 20 m/s.
fn far_state(secs: f64) -> EntityState {
    EntityState {
        id: FAR,
        kind: EntityKind::Vehicle,
        pos: WorldPos::new(
            I64Vec3::new(1000, 0, -2000),
            Vec3::new(700.0 + 20.0 * secs as f32, 0.6, 0.0),
        ),
        rot: Quat::from_rotation_y(1.0),
        lin_vel: Vec3::new(20.0, 0.0, 0.0),
        ..Default::default()
    }
}

fn truth(id: NetId, secs: f64) -> [f64; 3] {
    let s = if id == FAR {
        far_state(secs)
    } else {
        synth::vehicle_state_at(id.0, secs)
    };
    let p = |a: usize| s.pos.chunk[a] as f64 * 16.0 + f64::from(s.pos.local[a]);
    [p(0), p(1), p(2)]
}

#[derive(Default)]
struct Track {
    errors: Vec<f64>,
    /// Displayed minus true position, per frame, for the snap metric.
    resid: Vec<[f64; 3]>,
    extrapolated: u32,
    held: u32,
}

/// Runs `secs`; returns each vehicle's track and the final delay.
fn run(link: LinkConfig, secs: u32, seed: u64) -> (Vec<(NetId, Track)>, f64) {
    let cfg = NetConfig::builtin();
    let icfg = InterpConfig::builtin();
    let mut server = ServerConn::new(&cfg);
    let mut client = ClientConn::new(&cfg);
    let mut down = SimLink::new(link, seed);
    let mut remote = RemoteVehicles::new(&icfg, cfg.snapshot_every_ticks);
    let mut tracks: Vec<(NetId, Track)> =
        (0..=NEAR).map(|i| (NetId(i), Track::default())).collect();
    let mut out = Vec::new();
    let mut tick = 0u32;
    let mut next_tick_us = TICK_US;
    // Frames at 60 Hz, out of phase with the server's ticks.
    let mut next_frame_us = 5_000.0;
    let end = u64::from(secs) * 1_000_000;
    let mut now = 0u64;
    while now < end {
        now += 500;
        while now as f64 >= next_tick_us {
            next_tick_us += TICK_US;
            tick += 1;
            if tick.is_multiple_of(cfg.snapshot_every_ticks) {
                let t = f64::from(tick) / 60.0;
                let mut world: Vec<NetEntity> = (0..NEAR)
                    .map(|i| NetEntity::quantise(&synth::vehicle_state_at(i, t), &cfg))
                    .collect();
                world.push(NetEntity::quantise(&far_state(t), &cfg));
                let obs = synth::observer(&world, 0);
                out.clear();
                server.write_snapshot(tick, &world, &obs, &cfg, &mut out);
                for d in &out {
                    down.send(now, d);
                }
            }
        }
        while let Some(d) = down.poll(now) {
            if let Ok(ClientIncoming::Snapshot { tick: t, complete }) = client.receive(&d, &cfg) {
                remote.on_records(t, client.fresh(), Some(NetId(0)), &cfg);
                if complete && let Some(view) = client.view(t) {
                    remote.on_view(t, view, now);
                }
            }
        }
        // Acks go back on a perfect link: this test is about the way down.
        let ack = client.write_input(
            &fate_net::messages::Input {
                view_tick: None,
                first_tick: 0,
                frames: vec![Default::default()],
            },
            &cfg,
        );
        if now.is_multiple_of(16_000) {
            server.receive(&ack, &cfg).unwrap();
        }
        if now as f64 >= next_frame_us {
            next_frame_us += TICK_US;
            let Some(rt) = remote.clock.render_tick(now) else {
                continue;
            };
            let secs_now = rt / 60.0;
            let measure = now > 3_000_000;
            remote.update(
                now,
                1.0 / 60.0,
                |_, _| None,
                |id, pose| {
                    let tr = &mut tracks[id.0 as usize].1;
                    if !measure {
                        return;
                    }
                    let t = truth(id, secs_now);
                    let d = [pose.pos[0] - t[0], pose.pos[1] - t[1], pose.pos[2] - t[2]];
                    tr.errors
                        .push((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
                    tr.resid.push(d);
                    match pose.mode {
                        Mode::Extrapolated => tr.extrapolated += 1,
                        Mode::Held => tr.held += 1,
                        Mode::Interpolated => {}
                    }
                },
            );
        }
    }
    (tracks, remote.clock.delay_intervals())
}

/// The snap metric: the largest frame-to-frame change of the error
/// (drawn − true), m. A smooth drift of the error is invisible; a jump of
/// more than a few millimetres in one frame is a visible snap.
fn snap_metric(resid: &[[f64; 3]]) -> f64 {
    resid
        .windows(2)
        .map(|w| {
            (0..3)
                .map(|k| (w[1][k] - w[0][k]).powi(2))
                .sum::<f64>()
                .sqrt()
        })
        .fold(0.0, f64::max)
}

fn report(name: &str, tracks: &[(NetId, Track)], delay: f64) -> (f64, f64, f64, f64, f64) {
    // Near: the 9 remote vehicles within tier-1 range.
    let near: Vec<&Track> = tracks
        .iter()
        .filter(|(id, _)| *id != NetId(0) && *id != FAR)
        .map(|(_, t)| t)
        .collect();
    let all: Vec<f64> = near.iter().flat_map(|t| t.errors.iter().cloned()).collect();
    let mean = all.iter().sum::<f64>() / all.len() as f64;
    let mut sorted = all.clone();
    sorted.sort_by(f64::total_cmp);
    let p99 = sorted[(sorted.len() - 1) * 99 / 100];
    let max = sorted[sorted.len() - 1];
    let snap = near
        .iter()
        .map(|t| snap_metric(&t.resid))
        .fold(0.0, f64::max);
    let ext: u32 = near.iter().map(|t| t.extrapolated).sum();
    let held: u32 = near.iter().map(|t| t.held).sum();
    let far = &tracks[FAR.0 as usize].1;
    let far_max = far.errors.iter().cloned().fold(0.0, f64::max);
    eprintln!(
        "{name}: delay {delay:.2} intervals; near path error mean {mean:.4} p99 {p99:.4} max {max:.4} m; snap {:.1} mm; extrapolated {ext} held {held} of {} frames; far (tier 3) max {far_max:.3} m, snap {:.1} mm",
        snap * 1000.0,
        all.len(),
        snap_metric(&far.resid) * 1000.0
    );
    (mean, max, snap, far_max, snap_metric(&far.resid))
}

#[test]
fn remote_paths_stay_within_5_cm_over_the_ci_link() {
    let (tracks, delay) = run(LinkConfig::CI, 30, 7);
    let (mean, max, snap, far_max, far_snap) = report("CI link", &tracks, delay);
    assert!((2.0..=4.0).contains(&delay));
    assert!(mean < 0.01, "mean path error {mean} m");
    assert!(max < 0.05, "max path error {max} m");
    // No visible snaps: the error never jumps by 1 cm or more in a frame
    // (a vehicle at 14 m/s moves 23 cm a frame).
    assert!(snap < 0.01, "snap metric {snap} m");
    // Tier 3 is 4 mm fixed point, 700 m away.
    assert!(
        far_max < 0.05 && far_snap < 0.05,
        "tier 3 error {far_max} m, snap {far_snap} m"
    );
    // The own vehicle is predicted, never interpolated.
    assert!(tracks[0].1.errors.is_empty());
}

#[test]
fn a_clean_link_keeps_the_shortest_delay() {
    let (tracks, delay) = run(
        LinkConfig {
            latency_us: 30_000,
            ..LinkConfig::IDEAL
        },
        10,
        1,
    );
    let (_, max, snap, _, _) = report("clean link", &tracks, delay);
    assert!(delay <= 2.5 + 1e-9, "{delay}");
    assert!(max < 0.02 && snap < 0.01, "max {max} snap {snap}");
}
