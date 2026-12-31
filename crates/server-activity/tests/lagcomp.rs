//! FATE-59 acceptance: a shooter aims at a strafing target where its client
//! draws it (snapshots over `sim_link`, interpolated by `fate_net::interp`),
//! and the server judges each round against the target rewound to the
//! shooter's view tick, at 0, 100, 150 and 200 ms RTT with jitter.

use bevy_ecs::message::{MessageCursor, Messages};
use fate_core::{InputFrame, Quat, Vec3, WorldPos};
use fate_game::aim::AimConfig;
use fate_game::lag_comp::{LagHistory, apply_rewinds};
use fate_game::physics::Physics;
use fate_game::replicate::{NetIds, SNAPSHOT_EVERY, replica_hashes};
use fate_game::sim_host::SimHost;
use fate_game::vehicle::{BUTTON_HANDBRAKE, Vehicles};
use fate_game::weapons::{Armaments, BUTTON_FIRE, HitEvent};
use fate_net::NetConfig;
use fate_net::entity::{EntityKind, EntityState, NetEntity, NetId};
use fate_net::interp::{InterpConfig, RemoteVehicles};
use fate_net::predict::TICK_US;
use fate_net::sim_link::{LinkConfig, SimLink};
use fate_replay::playback;
use fate_replay::{Checkpoint, Header, Recorder, Replay};
use fate_server_activity::lagcomp::LagComp;
use fate_sim::PhysicsWorld;
use glam::I64Vec3;

struct Outcome {
    fired: u32,
    hits: u32,
    lag_ticks: u32,
    guard_trips: u32,
    /// With `record`: the run as a match replay, rewinds and all (FATE-64).
    replay: Option<Replay>,
}

/// Runs the crossing with an RTT of `rtt_ms` (± `jitter_ms` each way).
fn run(rtt_ms: u64, jitter_ms: u64, rewind: bool, record: bool) -> Outcome {
    let cfg = NetConfig::builtin();
    let icfg = InterpConfig::builtin();
    let aim = AimConfig::builtin();
    let mut host = SimHost::new("test.lagcomp.strafe", 1).expect("scenario");
    let link = LinkConfig {
        latency_us: rtt_ms * 500,
        jitter_us: jitter_ms * 1000,
        loss: 0.02,
        duplicate: 0.0,
    };
    let mut down = SimLink::new(link, 5);
    let mut remote = RemoteVehicles::new(&icfg, 2);
    let mut lag = LagComp::new(2);
    let mut cursor = MessageCursor::<HitEvent>::default();
    // The client's inputs by the tick they are for, with their view tick.
    let mut planned: std::collections::BTreeMap<u32, (InputFrame, u32)> = Default::default();
    let (mut hits, mut lag_ticks) = (0u32, 0u32);
    // The client sends input this many ticks ahead of the server (RTT/2
    // plus one), so each arrives before its tick.
    let lead = (rtt_ms as f64 / 2.0 / (TICK_US / 1000.0)).ceil() as u32 + 1;
    let mut now = 0u64;
    let mut next_tick = 0.0f64;
    let (shooter_entity, shooter_body, target_entity, target_body) = {
        let vs = host.app.world.resource::<Vehicles>();
        (
            vs.0[0].entity,
            vs.0[0].assembly.root,
            vs.0[1].entity,
            vs.0[1].assembly.root,
        )
    };
    let end_tick = 340;
    let mut rec = record.then(|| {
        let mut r = Recorder::new(Header {
            build_hash: [0; 20],
            seed: 1,
            scenario: "test.lagcomp.strafe".into(),
            tick_rate: 60,
            start_tick: 0,
            player_count: 2,
        });
        r.start_match(59, "test.lagcomp.strafe", 0);
        r
    });
    loop {
        now += 500;
        // Snapshots of the target reach the client.
        while let Some(d) = down.poll(now) {
            let tick = u32::from_le_bytes(d[0..4].try_into().unwrap());
            let e: [f32; 13] = std::array::from_fn(|k| {
                f32::from_le_bytes(d[4 + 4 * k..8 + 4 * k].try_into().unwrap())
            });
            let s = EntityState {
                id: NetId(1),
                kind: EntityKind::Vehicle,
                pos: WorldPos::new(I64Vec3::ZERO, Vec3::new(e[0], e[1], e[2])),
                rot: Quat::from_xyzw(e[3], e[4], e[5], e[6]),
                lin_vel: Vec3::new(e[7], e[8], e[9]),
                ang_vel: Vec3::new(e[10], e[11], e[12]),
                ..Default::default()
            };
            let rec = NetEntity::quantise(&s, &cfg);
            remote.on_records(tick, &[rec], None, &cfg);
            remote.on_view(tick, &[rec], now);
        }
        if (now as f64) < next_tick {
            continue;
        }
        next_tick += TICK_US;
        let t = host.tick().0;
        if t >= end_tick {
            break;
        }
        // The client: what it draws now, and its input for tick t + lead.
        let mut seen = None;
        remote.update(
            now,
            1.0 / 60.0,
            |_, _| None,
            |_, p| seen = Some((p.pos, p.chassis_rot)),
        );
        let view = remote.clock.render_tick(now);
        let (sp, sr) = {
            let st = host
                .app
                .world
                .resource::<Physics>()
                .world
                .body_state(shooter_body);
            (st.pos, st.rot)
        };
        if let (Some((p, rot)), Some(v)) = (seen, view) {
            // Aim near the tail of the target as drawn, 1.8 m back from its
            // root along its heading: a shot judged against the target as it
            // is now passes behind it.
            let back = rot * Vec3::Z * 1.8;
            let point = Vec3::new(p[0] as f32, p[1] as f32 + 0.1, p[2] as f32) + back;
            let (aim_yaw, aim_pitch, aim_range) = aim.encode_aim_input(sp, sr, point);
            let fire = (120..320).contains(&(t + lead));
            let f = InputFrame {
                brake: 255,
                buttons: BUTTON_HANDBRAKE | if fire { BUTTON_FIRE } else { 0 },
                aim_yaw,
                aim_pitch,
                aim_range,
                ..Default::default()
            };
            planned.insert(t + lead, (f, v.floor().max(0.0) as u32));
        }
        // The server: tick t with the input planned for it.
        let mut inputs = host.scripted_inputs();
        let target_input = InputFrame {
            throttle: if t >= 20 { 127 } else { 0 },
            ..Default::default()
        };
        inputs[1] = target_input;
        if let Some((f, view_tick)) = planned.remove(&t) {
            inputs[0] = f;
            lag.note(0, t, 1, Some(view_tick), Some(rtt_ms as f32));
            lag_ticks = lag_ticks.max(t.saturating_sub(view_tick));
        }
        let rewinds: Vec<(usize, u32)> = if rewind {
            lag.rewind_tick(0, t).map(|r| (0, r)).into_iter().collect()
        } else {
            Vec::new()
        };
        // As the server does: the rewinds through `apply_rewinds`, recorded
        // in the match replay.
        apply_rewinds(&mut host.app.world, &rewinds);
        if let Some(r) = rec.as_mut() {
            r.record(t, &inputs);
            r.record_rewinds(t, rewinds.iter().map(|&(s, v)| (s as u8, v)).collect());
        }
        host.step(inputs);
        LagHistory::record(&mut host.app.world, t + 1);
        if let Some(r) = rec.as_mut() {
            // As the server does: net ids on its snapshot ticks, then a
            // checkpoint with the object hashes, which hold part health.
            if (t + 1).is_multiple_of(SNAPSHOT_EVERY) {
                NetIds::update(&mut host.app.world);
            }
            if (t + 1).is_multiple_of(60) {
                r.record_checkpoint(Checkpoint {
                    tick: t + 1,
                    hash: host.hash(),
                    objects: replica_hashes(&host.app.world),
                });
            }
        }
        let world = &host.app.world;
        let msgs = world.resource::<Messages<HitEvent>>();
        hits += cursor
            .read(msgs)
            .filter(|h| h.target_vehicle == target_entity)
            .count() as u32;
        // A snapshot of the target every other tick.
        if (t + 1).is_multiple_of(2) {
            let st = world.resource::<Physics>().world.body_state(target_body);
            let mut d = (t + 1).to_le_bytes().to_vec();
            for v in [
                st.pos.x,
                st.pos.y,
                st.pos.z,
                st.rot.x,
                st.rot.y,
                st.rot.z,
                st.rot.w,
                st.lin_vel.x,
                st.lin_vel.y,
                st.lin_vel.z,
                st.ang_vel.x,
                st.ang_vel.y,
                st.ang_vel.z,
            ] {
                d.extend_from_slice(&v.to_le_bytes());
            }
            down.send(now, &d);
        }
    }
    let fired = host
        .app
        .world
        .resource::<Armaments>()
        .0
        .get(&shooter_entity)
        .map_or(0, |a| a.mounts.iter().map(|m| m.fired).sum());
    let guard_trips = lag.player(0).map_or(0, |p| p.guard_trips);
    Outcome {
        fired,
        hits,
        lag_ticks,
        guard_trips,
        replay: rec.map(Recorder::finish),
    }
}

#[test]
fn shots_hit_what_the_shooter_saw_up_to_200_ms() {
    let only: Option<u64> = std::env::var("RTT").ok().and_then(|v| v.parse().ok());
    for (rtt, jitter) in [(0, 0), (100, 10), (150, 15), (200, 20)]
        .into_iter()
        .filter(|(r, _)| only.is_none_or(|o| o == *r))
    {
        let with = run(rtt, jitter, true, false);
        let without = run(rtt, jitter, false, false);
        let rate = |o: &Outcome| f64::from(o.hits) / f64::from(o.fired.max(1));
        eprintln!(
            "RTT {rtt} ms ± {jitter}, 2 % loss: view lag up to {} ticks (rewind clamped to 12); rewound {}/{} hit ({:.1} %), not rewound {}/{} ({:.1} %)",
            with.lag_ticks,
            with.hits,
            with.fired,
            100.0 * rate(&with),
            without.hits,
            without.fired,
            100.0 * rate(&without)
        );
        assert!(with.fired >= 15, "{} rounds", with.fired);
        assert_eq!(
            with.guard_trips, 0,
            "an honest client never trips the guard"
        );
        assert!(
            rate(&with) >= 0.95,
            "RTT {rtt}: {:.1} % confirmed",
            100.0 * rate(&with)
        );
        if rtt >= 150 {
            // Without the rewind the shooter's view is too stale to hit.
            assert!(
                rate(&without) < 0.5,
                "RTT {rtt}: {:.1} % without rewind",
                100.0 * rate(&without)
            );
        }
    }
}

/// Plays `replay` back the way the replay viewer does (FATE-64 part 2):
/// its scenario built with no script, inputs, terrain events and rewinds
/// from the replay. Returns (checkpoints matched, first mismatch).
fn play_back(replay: Replay) -> (usize, Option<(u32, u64, u64)>) {
    let mut app = fate_core::App::new();
    let mut scenario = fate_game::scenarios::make(&replay.header.scenario).expect("scenario");
    scenario.build(&mut app, replay.header.seed);
    let ticks = replay.ticks();
    playback::install(&mut app, std::sync::Arc::new(replay));
    app.step_ticks(ticks);
    let p = app.world.resource::<playback::Playback>();
    (p.checked, p.mismatch)
}

/// FATE-64 part 2: a match with rewound hits replays to the same hashes,
/// because the replay holds the server's rewind decisions. Played back
/// without them, the same inputs diverge: the hits land elsewhere and the
/// target's part health (in the object hashes) differs.
#[test]
fn a_match_with_rewound_hits_replays_to_the_same_hashes() {
    let run = run(150, 15, true, true);
    assert!(run.hits > 0, "no rewound hits to replay");
    let replay = run.replay.expect("a recording");
    assert!(!replay.rewinds.is_empty(), "no rewinds recorded");
    let checkpoints = replay.match_log.as_ref().unwrap().checkpoints.len();
    // Through the file format (version 5), as a server writes it.
    let replay = Replay::from_bytes(&replay.to_bytes().expect("encode")).expect("decode");
    let (checked, mismatch) = play_back(replay.clone());
    assert_eq!(mismatch, None, "the replay diverged");
    assert_eq!(checked, checkpoints);
    let mut bare = replay;
    bare.rewinds.clear();
    let (_, mismatch) = play_back(bare);
    assert!(
        mismatch.is_some(),
        "the rewinds made no difference to the replay"
    );
}
