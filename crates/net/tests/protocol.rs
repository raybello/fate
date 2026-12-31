//! FATE-54 acceptance tests: round trips of every message with and without
//! a baseline, deltas against stale baselines, loss and reordering, the
//! size budgets of spec 07b §1, and decoders that never panic.

use fate_core::{InputFrame, Quat, Vec3, WorldPos};
use fate_net::bits::{BitReader, BitWriter};
use fate_net::entity::{EntityKind, EntityState, NetEntity, NetId, WheelState};
use fate_net::events::{Event, KickReason, decode_event, encode_event};
use fate_net::messages::{
    BodyState, DatagramHeader, Input, NetMessage, OwnVehicleState, Ping, TimeSync,
};
use fate_net::session::{ClientConn, ClientIncoming, Observer, ServerConn};
use fate_net::sim_link::{LinkConfig, SimLink};
use fate_net::snapshot::{Snapshot, find};
use fate_net::{DecodeError, NetConfig, synth};
use glam::I64Vec3;
use proptest::prelude::*;

fn cfg() -> NetConfig {
    NetConfig::builtin()
}

fn round_trip<M: NetMessage + PartialEq + std::fmt::Debug>(m: &M, base: Option<&M>) {
    let cfg = cfg();
    let mut buf = vec![0u8; 64 * 1024];
    let mut w = BitWriter::new(&mut buf);
    m.write(&mut w, base, &cfg);
    let n = w.finish().unwrap();
    let back = M::read(&mut BitReader::new(&buf[..n]), base, &cfg).unwrap();
    assert_eq!(&back, m);
}

fn arb_kind() -> impl Strategy<Value = EntityKind> {
    prop::sample::select(EntityKind::ALL.to_vec())
}

prop_compose! {
    fn arb_state(id: u32)(
        kind in arb_kind(),
        chunk in prop::array::uniform3(-30_000i64..30_000),
        local in prop::array::uniform3(0.0f32..16.0),
        q in prop::array::uniform4(-1.0f32..1.0),
        v in prop::array::uniform3(-60.0f32..60.0),
        w in prop::array::uniform3(-15.0f32..15.0),
        wheels in prop::collection::vec((-10.0f32..10.0, -0.8f32..0.8, 0.0f32..0.5), 0..=10),
        rpm in 0.0f32..8000.0,
        gear in -1i8..8,
        detached in any::<u32>(),
        vital in prop::collection::vec(0.0f32..=1.0, 0..=8),
    ) -> EntityState {
        let mut s = EntityState {
            id: NetId(id),
            kind,
            pos: WorldPos { chunk: I64Vec3::from_array(chunk), local: Vec3::from_array(local) },
            rot: Quat::from_array(q),
            lin_vel: Vec3::from_array(v),
            ang_vel: Vec3::from_array(w),
            wheel_count: wheels.len() as u8,
            rpm,
            gear,
            detached,
            vital_count: vital.len() as u8,
            ..Default::default()
        };
        for (i, (spin, steer, c)) in wheels.into_iter().enumerate() {
            s.wheels[i] = WheelState { spin, steer, compression_m: c };
        }
        for (i, h) in vital.into_iter().enumerate() {
            s.vital_health[i] = h;
        }
        s
    }
}

/// A view of distinct ids, ascending, as a client might hold it.
fn arb_view(max: usize) -> impl Strategy<Value = Vec<NetEntity>> {
    prop::collection::btree_set(0u32..200, 0..max)
        .prop_flat_map(|ids| {
            let states: Vec<_> = ids.into_iter().map(arb_state).collect();
            (states, prop::collection::vec(0u8..3, 0..=200))
        })
        .prop_map(|(states, details)| {
            let cfg = cfg();
            states
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    // An id keeps its class for the whole match.
                    let s = EntityState {
                        kind: EntityKind::ALL[s.id.0 as usize % 5],
                        ..*s
                    };
                    NetEntity::quantise(&s, &cfg).prepare(&cfg, *details.get(i).unwrap_or(&0), None)
                })
                .collect()
        })
}

fn arb_frame() -> impl Strategy<Value = InputFrame> {
    (
        any::<i8>(),
        any::<u8>(),
        any::<i8>(),
        any::<u32>(),
        any::<i16>(),
        any::<i16>(),
        any::<u16>(),
    )
        .prop_map(
            |(throttle, brake, steer, buttons, aim_yaw, aim_pitch, aim_range)| InputFrame {
                throttle,
                brake,
                steer,
                buttons,
                aim_yaw,
                aim_pitch,
                aim_range,
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn inputs_round_trip(first_tick in any::<u32>(), frames in prop::collection::vec(arb_frame(), 1..=8)) {
        round_trip(&Input { view_tick: (first_tick % 3 != 0).then_some(first_tick / 3), first_tick, frames }, None);
    }

    #[test]
    fn pings_and_time_syncs_round_trip(a in any::<u32>(), b in any::<u32>(), c in any::<u64>()) {
        round_trip(&Ping { client_time_us: a }, None);
        round_trip(&TimeSync { server_tick: a, server_time_us: c, echo_client_time_us: b }, None);
    }

    #[test]
    fn own_vehicle_states_round_trip(
        tick in any::<u32>(),
        bodies in prop::collection::vec(prop::array::uniform13(-100.0f32..100.0), 0..20),
        aux in prop::collection::vec(any::<u32>(), 0..40),
    ) {
        let bodies = bodies
            .into_iter()
            .map(|v| BodyState {
                local: [v[0], v[1], v[2]],
                rot: [v[3], v[4], v[5], v[6]],
                lin_vel: [v[7], v[8], v[9]],
                ang_vel: [v[10], v[11], v[12]],
            })
            .collect();
        round_trip(&OwnVehicleState { tick, id: NetId(7), chunk: [1, -2, 3], bodies, aux }, None);
    }

    /// A snapshot part round-trips against no baseline and against any
    /// baseline: unchanged fields come from it, new ids are created.
    #[test]
    fn snapshots_round_trip_with_and_without_a_baseline(
        base in arb_view(24),
        next in arb_view(24),
        tick in 100u32..1_000_000,
    ) {
        let cfg = cfg();
        // Records as a server would prepare them against the baseline.
        let entities: Vec<NetEntity> = next
            .iter()
            .map(|e| e.prepare(&cfg, e.detail, find(&base, e.id)))
            .collect();
        let removed: Vec<NetId> = base.iter().map(|e| e.id).filter(|id| find(&next, *id).is_none()).collect();
        let snap = Snapshot { tick, baseline_tick: Some(tick - 4), part: 0, parts: 1, removed, entities: entities.clone() };
        let base_snap = Snapshot { entities: base.clone(), ..Default::default() };
        round_trip(&snap, Some(&base_snap));
        // Applying it to the baseline gives exactly the next view.
        let mut view = base.clone();
        snap.apply(&mut view);
        prop_assert_eq!(view, entities.clone());
        // And without a baseline.
        let full: Vec<NetEntity> = next.iter().map(|e| e.prepare(&cfg, e.detail, None)).collect();
        round_trip(&Snapshot { tick, baseline_tick: None, part: 0, parts: 1, removed: vec![], entities: full }, None);
    }

    #[test]
    fn events_round_trip(
        id in any::<u32>(), p in any::<u8>(), x in any::<f32>().prop_filter("not NaN", |x| !x.is_nan()),
        text in ".{0,40}", bytes in prop::collection::vec(any::<u8>(), 0..64), n in any::<u64>(),
    ) {
        let all = [
            Event::Join { protocol_version: 1, build_hash: n, token: bytes.clone() },
            Event::JoinAccepted { player_id: p, own_net_id: NetId(id), tick: id, world_seed: n, activity_cfg: text.clone() },
            Event::Spawn { id: NetId(id), kind: p % 5, def_id: text.clone(), driver: Some(p), chunk: [-1, 0, i16::from(p)], local: [x, 0.5, 31.0], rot: [0.0, 0.0, 0.0, 1.0] },
            Event::Despawn { id: NetId(id) },
            Event::HitConfirm { shooter: NetId(id), target: NetId(id ^ 1), part: u16::from(p), damage: x },
            Event::Damage { target: NetId(id), part: 3, health: x },
            Event::PartDetached { vehicle: NetId(id), part: 2, debris: Some(NetId(id / 2)) },
            Event::Wreck { vehicle: NetId(id) },
            Event::Possess { player: p, target: NetId(id) },
            Event::Pickup { player: p, item: n },
            Event::Chat { player: p, text: text.clone() },
            Event::Score { player: p, score: id as i32 },
            Event::MatchEnd { winner_team: None },
            Event::Kick { reason: KickReason::VersionMismatch { server_protocol: 1, server_build: n } },
            Event::Kick { reason: KickReason::Other(text.clone()) },
            Event::TerrainEdit { seq: id, edit: bytes.clone() },
            Event::MatchPhase { playing_from: id, playing_until: Some(id / 2) },
            Event::ActivityState(Box::new(fate_net::activity::ActivityState {
                activity: text.clone(),
                phase_until: Some(id),
                teams: vec![fate_net::activity::TeamScore { team: p, score: id as i32 }],
                players: vec![fate_net::activity::PlayerLine { slot: p, role: Some(text.clone()), contribution: -(id as i32 / 2), ..Default::default() }],
                quota: Some(fate_net::activity::Quota { done: id / 3, target: id }),
                feed: vec![fate_net::activity::FeedLine { tick: id, by: Some(p), victim: p / 2 }],
                ..Default::default()
            })),
            Event::Loadout { slot: p, loadout: bytes.clone() },
            Event::Notice { text: text.clone() },
        ];
        for e in all {
            prop_assert_eq!(decode_event(&encode_event(&e)).unwrap(), e);
        }
    }

    /// Quantisation error: position ≤ 1 mm near (half a step at 1 mm, plus
    /// half a step at 4 mm far), rotation ≤ 0.1°.
    #[test]
    fn quantisation_error_is_within_the_spec(s in arb_state(1)) {
        let cfg = cfg();
        let q = NetEntity::quantise(&s, &cfg);
        for detail in 0..3u8 {
            let d = q.prepare(&cfg, detail, None).dequantise(&cfg);
            let lim = if cfg.detail[usize::from(detail)].within_m > cfg.position.far_m { 0.0025 + 1e-5 } else { 0.0005 + 1e-5 };
            for a in 0..3 {
                let p = |w: WorldPos| w.chunk[a] as f64 * 16.0 + f64::from(w.local[a]);
                prop_assert!((p(d.pos) - p(s.pos)).abs() <= lim);
            }
            let r = s.rot.normalize();
            let dot = f64::from(r.dot(d.rot)).abs().min(1.0);
            prop_assert!(2.0 * dot.acos().to_degrees() <= 0.1);
        }
    }
}

/// One server, one client, over a link each way: the server snapshots its
/// world every other tick, the client sends input every tick.
struct Pair {
    cfg: NetConfig,
    server: ServerConn,
    client: ClientConn,
    down: SimLink,
    up: SimLink,
}

impl Pair {
    fn new(link: LinkConfig, seed: u64) -> Self {
        let cfg = cfg();
        Self {
            server: ServerConn::new(&cfg),
            client: ClientConn::new(&cfg),
            down: SimLink::new(link, seed),
            up: SimLink::new(link, seed + 1),
            cfg,
        }
    }

    /// Runs `ticks`; returns, per received tick, whether the client's view
    /// matched what the server meant it to hold.
    fn run(&mut self, ticks: u32, n: u32) -> Vec<(u32, bool)> {
        let mut checks = Vec::new();
        let mut out = Vec::new();
        for tick in 0..ticks {
            let now = u64::from(tick) * 16_667;
            let world = synth::world(n, tick, &self.cfg);
            if tick % self.cfg.snapshot_every_ticks == 0 {
                out.clear();
                let obs = synth::observer(&world, 0);
                self.server
                    .write_snapshot(tick, &world, &obs, &self.cfg, &mut out);
                for d in &out {
                    assert!(d.len() <= self.cfg.datagram_bytes);
                    self.down.send(now, d);
                }
            }
            while let Some(d) = self.down.poll(now) {
                match self.client.receive(&d, &self.cfg) {
                    Ok(ClientIncoming::Snapshot {
                        tick: t,
                        complete: true,
                    }) => {
                        let ok = self.client.view(t) == self.server.sent_view(t);
                        checks.push((t, ok));
                    }
                    Ok(_) | Err(DecodeError::MissingBaseline(_)) => {}
                    Err(e) => panic!("decode failed: {e}"),
                }
            }
            let input = Input {
                view_tick: None,
                first_tick: tick.saturating_sub(7),
                frames: vec![InputFrame::default(); 8.min(tick as usize + 1)],
            };
            let d = self.client.write_input(&input, &self.cfg);
            self.up.send(now, &d);
            while let Some(d) = self.up.poll(now) {
                self.server.receive(&d, &self.cfg).unwrap();
            }
        }
        checks
    }
}

#[test]
fn deltas_converge_under_the_ci_link() {
    // 100 ms ± 20 ms, 2 % loss, both ways; 30 vehicles for 20 s.
    let mut p = Pair::new(LinkConfig::CI, 11);
    let checks = p.run(1200, 30);
    assert!(checks.len() > 500, "{} snapshots arrived", checks.len());
    assert!(
        checks.iter().all(|c| c.1),
        "a client view differed from the server's"
    );
    // The server keeps delta-encoding: its newest acked baseline is recent.
    let acked = p.server.acked_tick().expect("something acked");
    assert!(1199 - acked <= 30, "newest acked tick {acked}");
    // Every vehicle reached the client.
    let (t, view) = p.client.latest().unwrap();
    assert!(t > 1150);
    assert_eq!(view.len(), 30);
}

#[test]
fn a_delta_against_a_baseline_the_client_lost_is_refused() {
    let cfg = cfg();
    let mut server = ServerConn::new(&cfg);
    let mut client = ClientConn::new(&cfg);
    let mut out = Vec::new();
    let w0 = synth::world(5, 0, &cfg);
    let obs = synth::observer(&w0, 0);
    server.write_snapshot(0, &w0, &obs, &cfg, &mut out);
    let full = out.remove(0);
    // The client acks a snapshot it then forgets (a fresh client).
    client.receive(&full, &cfg).unwrap();
    let ack = client.write_input(
        &Input {
            view_tick: None,
            first_tick: 0,
            frames: vec![InputFrame::default()],
        },
        &cfg,
    );
    server.receive(&ack, &cfg).unwrap();
    assert_eq!(server.acked_tick(), Some(0));
    let w2 = synth::world(5, 2, &cfg);
    server.write_snapshot(2, &w2, &obs, &cfg, &mut out);
    let delta = out.remove(0);
    let mut fresh = ClientConn::new(&cfg);
    assert_eq!(
        fresh.receive(&delta, &cfg),
        Err(DecodeError::MissingBaseline(0))
    );
    // The original client decodes it.
    assert!(matches!(
        client.receive(&delta, &cfg),
        Ok(ClientIncoming::Snapshot {
            tick: 2,
            complete: true
        })
    ));
    assert_eq!(client.view(2), server.sent_view(2));
}

#[test]
fn reordered_and_duplicated_parts_still_decode() {
    let link = LinkConfig {
        latency_us: 50_000,
        jitter_us: 40_000,
        loss: 0.05,
        duplicate: 0.05,
    };
    let mut p = Pair::new(link, 3);
    let checks = p.run(600, 30);
    assert!(checks.len() > 200);
    assert!(checks.iter().all(|c| c.1));
}

#[test]
fn nothing_acked_for_a_second_means_a_full_snapshot() {
    let cfg = cfg();
    let mut server = ServerConn::new(&cfg);
    let mut client = ClientConn::new(&cfg);
    let mut out = Vec::new();
    let w = synth::world(4, 0, &cfg);
    let obs = synth::observer(&w, 0);
    server.write_snapshot(0, &w, &obs, &cfg, &mut out);
    client.receive(&out[0], &cfg).unwrap();
    let ack = client.write_input(
        &Input {
            view_tick: None,
            first_tick: 0,
            frames: vec![InputFrame::default()],
        },
        &cfg,
    );
    server.receive(&ack, &cfg).unwrap();
    out.clear();
    let s = server.write_snapshot(2, &synth::world(4, 2, &cfg), &obs, &cfg, &mut out);
    assert_eq!(s.baseline_tick, Some(0));
    // No acks for more than full_after_ticks.
    let late = cfg.full_after_ticks + 4;
    let s = server.write_snapshot(late, &synth::world(4, late, &cfg), &obs, &cfg, &mut out);
    assert_eq!(s.baseline_tick, None);
}

/// Spec 07b §1 size budgets, with the synthetic 30-vehicle match.
#[test]
fn thirty_vehicles_fit_the_datagram_budgets() {
    let cfg = cfg();
    let mut server = ServerConn::new(&cfg);
    let mut client = ClientConn::new(&cfg);
    let mut out = Vec::new();
    let w = synth::world(30, 0, &cfg);
    let obs = synth::observer(&w, 0);
    let full = server.write_snapshot(0, &w, &obs, &cfg, &mut out);
    // A full snapshot of 30 tier-1 vehicles: every one sent, ≤ 3 datagrams.
    assert_eq!(full.deferred, 0, "{full:?}");
    assert!(full.datagrams <= 3, "{full:?}");
    for d in &out {
        assert!(d.len() <= cfg.datagram_bytes);
        client.receive(d, &cfg).unwrap();
    }
    let ack = client.write_input(
        &Input {
            view_tick: None,
            first_tick: 0,
            frames: vec![InputFrame::default()],
        },
        &cfg,
    );
    server.receive(&ack, &cfg).unwrap();
    // Steady state: one datagram per snapshot, every vehicle updated.
    out.clear();
    let w2 = synth::world(30, 2, &cfg);
    let delta = server.write_snapshot(2, &w2, &obs, &cfg, &mut out);
    assert_eq!(delta.datagrams, 1);
    assert_eq!(delta.deferred, 0, "{delta:?}");
    // About 36 KB/s at 30 Hz: one 1,200-byte datagram per snapshot.
    assert!(delta.bytes * 30 <= 36_000, "{} B per snapshot", delta.bytes);
}

#[test]
fn the_own_vehicle_is_always_sent_first_at_full_detail() {
    let mut cfg = cfg();
    // A tiny datagram: only a couple of records fit.
    cfg.datagram_bytes = 120;
    cfg.burst_datagrams = 1;
    let mut server = ServerConn::new(&cfg);
    let mut out = Vec::new();
    let w = synth::world(30, 0, &cfg);
    let obs = Observer {
        own: Some(NetId(17)),
        ..synth::observer(&w, 17)
    };
    server.write_snapshot(0, &w, &obs, &cfg, &mut out);
    let view = server.sent_view(0).unwrap();
    let own = find(view, NetId(17)).expect("own vehicle sent");
    assert_eq!(own.detail, NetConfig::FULL);
    assert!(view.len() < 30);
}

#[test]
fn deferred_entities_get_their_turn() {
    // With room for a few records per snapshot, the accumulator rotates
    // through every vehicle.
    let mut cfg = cfg();
    cfg.datagram_bytes = 200;
    cfg.burst_datagrams = 1;
    let mut p = Pair {
        server: ServerConn::new(&cfg),
        client: ClientConn::new(&cfg),
        down: SimLink::new(LinkConfig::IDEAL, 1),
        up: SimLink::new(LinkConfig::IDEAL, 2),
        cfg,
    };
    let checks = p.run(240, 30);
    assert!(checks.iter().all(|c| c.1));
    assert_eq!(p.client.latest().unwrap().1.len(), 30);
}

#[test]
fn decoders_never_panic_on_garbage() {
    let cfg = cfg();
    let mut rng = fate_core::rng::stream(99, 1);
    use fate_core::rng::Rng;
    let mut server = ServerConn::new(&cfg);
    let mut client = ClientConn::new(&cfg);
    let mut buf = [0u8; 256];
    for i in 0..50_000u32 {
        let n = (rng.next_u32() % 256) as usize;
        for b in &mut buf[..n] {
            *b = rng.next_u32() as u8;
        }
        if n > 0 {
            buf[0] = (i % 6) as u8; // hit every kind
        }
        let d = &buf[..n];
        let _ = client.receive(d, &cfg);
        let _ = server.receive(d, &cfg);
        let _ = DatagramHeader::read(d);
        let _ = decode_event(d);
        let _ = Snapshot::read(&mut BitReader::new(d), None, &cfg);
    }
}
