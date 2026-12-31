//! Phase 3 gate, row 5 (FATE-67): own-vehicle prediction stays under 3 cm
//! of mean visual error at 100 ms RTT with 2 % loss.
//!
//! The real vehicle simulation on both ends (`test.pickup.slalom`: the
//! 25-part pickup on its slalom script): the server steps the inputs as
//! they arrive, the client predicts them with fate-net's `Predictor` (the
//! prediction ring and reconciler) and draws through its `Smoother`. Everything crosses `sim_link` through
//! the real protocol: inputs up, snapshots, `OwnVehicleState` and
//! `TimeSync` down, each way 50 ms ± 10 ms with 2 % loss. The visual error
//! is the drawn chassis against the server's chassis at the same tick.
//!
//! When an `OwnVehicleState` arrives, the client resets to the server's
//! exact state at its tick. The message on the wire carries the chassis;
//! the test hands the client the server's whole saved state for that tick
//! (the rewind state, which a full part list would carry), so the test
//! measures prediction and reconciliation, not a partial reset.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use fate_core::{App, InputFrame, Tick, WorldOrigin, WorldPos};
use fate_game::rewind::RewindState;
use fate_game::scenarios::{self, Scenario};
use fate_game::sim_host::SimHost;
use fate_game::vehicle::Vehicles;
use fate_net::NetConfig;
use fate_net::entity::{EntityKind, EntityState, NetEntity, NetId};
use fate_net::messages::{BodyState, Input, OwnVehicleState, Ping, TimeSync};
use fate_net::predict::{Chassis, ClockSync, PredictedSim, PredictionConfig, Predictor, TICK_US};
use fate_net::session::{ClientConn, ClientIncoming, Observer, ServerConn, ServerIncoming};
use fate_net::sim_link::{LinkConfig, SimLink};
use fate_net::snapshot::find;
use fate_sim::PhysicsWorld;

const SCENE: &str = "test.pickup.slalom";
const SEED: u64 = 3;
/// Server ticks of the scripted drive measured, after the warm-up.
const MEASURED_TICKS: u32 = 600;
/// Ticks before measuring: the clock syncs and the first resets land.
const WARM_TICKS: u32 = 120;

/// The server's saved states by tick, which stand in for the full part list
/// an `OwnVehicleState` would carry.
type Saved = Rc<RefCell<BTreeMap<u32, RewindState>>>;

/// The vehicle's chassis in `host`, absolute.
fn chassis_of(host: &SimHost) -> Chassis {
    let w = &host.app.world;
    let root = w.resource::<Vehicles>().0[0].assembly.root;
    let s = w
        .resource::<fate_game::physics::Physics>()
        .world
        .body_state(root);
    let origin = w.get_resource::<WorldOrigin>().copied().unwrap_or_default();
    let p: WorldPos = origin.to_world(s.pos);
    let a = |k: usize| p.chunk[k] as f64 * f64::from(fate_core::CHUNK_SIZE) + f64::from(p.local[k]);
    Chassis {
        pos: [a(0), a(1), a(2)],
        rot: s.rot,
        vel: Some(s.lin_vel),
        ..Default::default()
    }
}

/// The vehicle's chassis velocity in `host`.
fn vel_of(host: &SimHost) -> glam::Vec3 {
    let w = &host.app.world;
    let root = w.resource::<Vehicles>().0[0].assembly.root;
    w.resource::<fate_game::physics::Physics>()
        .world
        .body_state(root)
        .lin_vel
}

/// The client's predicted vehicle: the real simulation, rewound exactly.
struct Vehicle {
    host: SimHost,
    saved: Saved,
}

impl PredictedSim for Vehicle {
    type State = RewindState;
    fn save(&self) -> RewindState {
        self.host.save_rewind()
    }
    fn load(&mut self, s: &RewindState) {
        self.host.load_rewind(s);
    }
    fn apply_server(&mut self, own: &OwnVehicleState) {
        let s = self.saved.borrow().get(&own.tick).cloned();
        if let Some(s) = s {
            self.host.load_rewind(&s);
        }
    }
    fn step(&mut self, input: &InputFrame) {
        self.host.step(vec![*input]);
    }
    fn chassis(&self) -> Chassis {
        chassis_of(&self.host)
    }
}

fn entity(c: &Chassis) -> EntityState {
    let chunk = fate_core::CHUNK_SIZE as f64;
    let split = |v: f64| {
        let k = (v / chunk).floor();
        (k as i64, (v - k * chunk) as f32)
    };
    let (cx, lx) = split(c.pos[0]);
    let (cy, ly) = split(c.pos[1]);
    let (cz, lz) = split(c.pos[2]);
    EntityState {
        id: NetId(0),
        kind: EntityKind::Vehicle,
        pos: WorldPos::new(glam::I64Vec3::new(cx, cy, cz), glam::Vec3::new(lx, ly, lz)),
        rot: c.rot,
        ..Default::default()
    }
}

struct Run {
    corrections: u32,
    snaps: u32,
    late_inputs: u32,
    lost: u64,
    mean_err_m: f64,
    max_err_m: f64,
    /// The predicted pose's largest error, before smoothing.
    raw_max_err_m: f64,
    measured: u32,
}

/// Knocks the server's pickup sideways (`dv` m/s) at the ticks in `kicks`,
/// which the client cannot know.
fn knock(host: &mut SimHost, dv: f32) {
    let w = &mut host.app.world;
    let root = w.resource::<Vehicles>().0[0].assembly.root;
    let mut p = w.resource_mut::<fate_game::physics::Physics>();
    let mut s = p.world.body_state(root);
    s.lin_vel.x += dv;
    s.sleeping = false;
    p.world.set_body_state(root, &s);
}

fn run(link: LinkConfig, seed: u64, kicks: &[u32]) -> Run {
    run_with(link, seed, kicks, PredictionConfig::builtin())
}

fn run_with(link: LinkConfig, seed: u64, kicks: &[u32], pcfg: PredictionConfig) -> Run {
    let cfg = NetConfig::builtin();
    let mut down = SimLink::new(link, seed);
    let mut up = SimLink::new(link, seed + 1);
    let mut server = ServerConn::new(&cfg);
    let mut client = ClientConn::new(&cfg);
    let mut clock = ClockSync::new(&pcfg);
    let mut server_sim = SimHost::new(SCENE, SEED).expect("scenario");
    let saved: Saved = Rc::default();
    let mut truth: Vec<Chassis> = vec![chassis_of(&server_sim)];
    // The script, apart from either simulation, gives the input of any tick.
    let mut script: Box<dyn Scenario> = scenarios::make(SCENE).expect("scenario");
    script.build(&mut App::new(), SEED);
    let mut inputs: Vec<InputFrame> = Vec::new();
    let mut input_of = |t: u32| -> InputFrame {
        while inputs.len() <= t as usize {
            let f = script.inputs(Tick(inputs.len() as u32));
            inputs.push(f.first().copied().unwrap_or_default());
        }
        inputs[t as usize]
    };
    let mut predictor: Option<Predictor<Vehicle>> = None;
    let mut client_tick_f = 0.0f64;
    // (tick, drawn position after smoothing, predicted position before it)
    let mut drawn: Vec<(u32, [f64; 3], [f64; 3])> = Vec::new();
    let mut out = Vec::new();
    let mut server_tick = 0u32;
    let mut next_server_us = TICK_US;
    let mut last_frames: Vec<InputFrame> = Vec::new();
    let mut now = 0u64;
    // The chassis velocity in the last snapshot, for the early own state
    // after a hit (`NetConfig::own_state_due`), as the server keeps it.
    let mut snap_vel: Option<glam::Vec3> = None;
    let mut own_due = false;
    let end_tick = WARM_TICKS + MEASURED_TICKS;
    while server_tick < end_tick + 30 {
        now += 1000; // 1 ms steps
        // The server ticks on its own clock, on the inputs that arrived.
        while now as f64 >= next_server_us {
            next_server_us += TICK_US;
            let input = server.inputs.take(server_tick);
            if kicks.contains(&server_tick) {
                knock(&mut server_sim, 1.5);
            }
            server_sim.step(vec![input]);
            server_tick += 1;
            let c = chassis_of(&server_sim);
            truth.push(c);
            if server_tick.is_multiple_of(cfg.snapshot_every_ticks) {
                let v = vel_of(&server_sim);
                let before = snap_vel.replace(v);
                own_due = cfg.own_state_due(server_tick, before, v);
                out.clear();
                let world = vec![NetEntity::quantise(&entity(&c), &cfg)];
                let obs = Observer {
                    pos_mm: world[0].pos_mm,
                    own: Some(NetId(0)),
                    target: None,
                };
                server.write_snapshot(server_tick, &world, &obs, &cfg, &mut out);
                for d in &out {
                    down.send(now, d);
                }
            }
            if std::mem::take(&mut own_due) {
                saved
                    .borrow_mut()
                    .insert(server_tick, server_sim.save_rewind());
                let own = OwnVehicleState {
                    tick: server_tick,
                    id: NetId(0),
                    chunk: [0, 0, 0],
                    bodies: vec![BodyState {
                        local: [c.pos[0] as f32, c.pos[1] as f32, c.pos[2] as f32],
                        rot: c.rot.to_array(),
                        ..Default::default()
                    }],
                    aux: Vec::new(),
                };
                let d = server.write_own_state(&own, &cfg);
                down.send(now, &d);
            }
            // States older than the client's ring are never asked for.
            let keep_from = server_tick.saturating_sub(pcfg.ring_ticks + 60);
            saved.borrow_mut().retain(|t, _| *t >= keep_from);
        }
        while let Some(d) = up.poll(now) {
            if let Ok(ServerIncoming::Ping(p)) = server.receive(&d, &cfg) {
                let ts = TimeSync {
                    server_tick,
                    server_time_us: now,
                    echo_client_time_us: p.client_time_us,
                };
                let d = server.write_time_sync(&ts, &cfg);
                down.send(now, &d);
            }
        }
        // The client: what arrived.
        while let Some(d) = down.poll(now) {
            match client.receive(&d, &cfg) {
                Ok(ClientIncoming::TimeSync(ts)) => clock.on_time_sync(&ts, now),
                Ok(ClientIncoming::Snapshot {
                    tick,
                    complete: true,
                }) => {
                    if let (Some(p), Some(view)) = (predictor.as_mut(), client.view(tick))
                        && let Some(e) = find(view, NetId(0))
                    {
                        p.on_snapshot(tick, &Chassis::from_entity(&e.dequantise(&cfg)));
                    }
                }
                Ok(ClientIncoming::OwnVehicleState(own)) => {
                    if let Some(p) = predictor.as_mut()
                        && let Some(&server_c) = truth.get(own.tick as usize)
                    {
                        p.on_own_state(&own, &server_c);
                    }
                }
                _ => {}
            }
        }
        if now.is_multiple_of(250_000) {
            let d = client.write_ping(
                &Ping {
                    client_time_us: now as u32,
                },
                &cfg,
            );
            up.send(now, &d);
        }
        // The client's tick clock, slewed towards the target.
        let Some(target) = clock.target_tick(now) else {
            continue;
        };
        match clock.rate(client_tick_f, now) {
            Some(rate) if predictor.is_some() => client_tick_f += rate * 1000.0 / TICK_US,
            _ => client_tick_f = target,
        }
        let p = predictor.get_or_insert_with(|| {
            // Join: the client builds the same scene and fast-forwards it on
            // the script to the clock's tick (as a late joiner loads the
            // server's state).
            let start = client_tick_f.floor() as u32;
            let mut host = SimHost::new(SCENE, SEED).expect("scenario");
            for t in 0..start {
                host.step(vec![input_of(t)]);
            }
            Predictor::new(
                Vehicle {
                    host,
                    saved: saved.clone(),
                },
                start,
                &pcfg,
            )
        });
        while f64::from(p.tick()) <= client_tick_f.floor() {
            let t = p.tick();
            let input = input_of(t);
            p.predict(input);
            last_frames.push(input);
            if last_frames.len() > 8 {
                last_frames.remove(0);
            }
            let m = Input {
                first_tick: t + 1 - last_frames.len() as u32,
                frames: last_frames.clone(),
                view_tick: None,
            };
            let d = client.write_input(&m, &cfg);
            up.send(now, &d);
            p.frame(1.0 / 60.0);
            if (WARM_TICKS..end_tick).contains(&p.tick()) {
                drawn.push((p.tick(), p.drawn().0, p.sim.chassis().pos));
            }
        }
    }
    let p = predictor.expect("predicting");
    let dist = |a: &[f64; 3], b: &[f64; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    let (mut sum, mut max, mut raw_max, mut n) = (0.0f64, 0.0f64, 0.0f64, 0u32);
    // Per knock: the largest drawn error in the second after it, and how
    // many ticks after the knock it was.
    let mut per_kick: Vec<(f64, u32)> = vec![(0.0, 0); kicks.len()];
    for (k, pos, raw) in &drawn {
        let Some(t) = truth.get(*k as usize) else {
            continue;
        };
        let e = dist(pos, &t.pos);
        sum += e;
        max = max.max(e);
        raw_max = raw_max.max(dist(raw, &t.pos));
        n += 1;
        for (i, kick) in kicks.iter().enumerate() {
            // The knock acts during server tick `kick`: the state at
            // `kick + 1` is the first to show it.
            if (kick + 1..kick + 61).contains(k) && e > per_kick[i].0 {
                per_kick[i] = (e, k - kick - 1);
            }
        }
    }
    for (i, (e, after)) in per_kick.iter().enumerate() {
        eprintln!(
            "knock {i}: largest drawn error {:.4} m, {after} ticks ({:.0} ms) after it",
            e,
            f64::from(*after) * 1000.0 / 60.0
        );
    }
    let r = Run {
        corrections: p.stats.corrections,
        snaps: p.stats.snaps,
        late_inputs: server.inputs.missing,
        lost: up.lost + down.lost,
        mean_err_m: sum / f64::from(n.max(1)),
        max_err_m: max,
        raw_max_err_m: raw_max,
        measured: n,
    };
    eprintln!(
        "{} ticks measured: visual error mean {:.4} m, max {:.4} m (before smoothing {:.4} m); {} corrections ({} snaps); {} ticks without input; {} packets lost",
        r.measured,
        r.mean_err_m,
        r.max_err_m,
        r.raw_max_err_m,
        r.corrections,
        r.snaps,
        r.late_inputs,
        r.lost
    );
    r
}

/// 100 ms RTT: 50 ms ± 10 ms each way, 2 % loss each way.
const LINK: LinkConfig = LinkConfig {
    latency_us: 50_000,
    jitter_us: 10_000,
    loss: 0.02,
    duplicate: 0.0,
};

#[test]
fn prediction_error_under_100_ms_and_2_percent_loss() {
    let r = run(LINK, 5, &[]);
    assert!(r.measured >= MEASURED_TICKS - 10, "{} ticks", r.measured);
    assert!(r.lost > 0, "the link lost packets");
    assert!(r.mean_err_m < 0.03, "mean visual error {} m", r.mean_err_m);
    assert!(r.max_err_m < 0.10, "max visual error {} m", r.max_err_m);
    // 07b's correction budget on a lossy link: at most 6 per 10 s, none a
    // snap.
    let secs = f64::from(MEASURED_TICKS + WARM_TICKS) / 60.0;
    assert!(
        f64::from(r.corrections) <= 6.0 * secs / 10.0,
        "{} corrections in {secs} s",
        r.corrections
    );
    assert_eq!(r.snaps, 0);
}

#[test]
fn server_only_knocks_are_reconciled_within_the_budget() {
    // The server's pickup is knocked sideways at 1.5 m/s three times, which
    // the client cannot predict: each costs at most two corrections (the
    // snapshot and the own state that follow it), the smoother hides the
    // jump, and the error stays bounded.
    let kicks: Vec<u32> = (1..=3).map(|i| WARM_TICKS + i * 180).collect();
    let r = run(LINK, 7, &kicks);
    assert!(
        r.corrections >= 1 && r.corrections <= 2 * kicks.len() as u32,
        "{} corrections for {} knocks",
        r.corrections,
        kicks.len()
    );
    let secs = f64::from(MEASURED_TICKS + WARM_TICKS) / 60.0;
    assert!(
        f64::from(r.corrections) <= 6.0 * secs / 10.0,
        "{} corrections in {secs} s",
        r.corrections
    );
    assert_eq!(r.snaps, 0);
    assert!(r.mean_err_m < 0.03, "mean visual error {} m", r.mean_err_m);
    assert!(r.max_err_m < 0.25, "max visual error {} m", r.max_err_m);
}

#[test]
#[ignore = "an experiment: tighter correction thresholds, run by hand"]
fn knocks_with_tighter_thresholds() {
    let kicks: Vec<u32> = (1..=3).map(|i| WARM_TICKS + i * 180).collect();
    for pos in [0.05f32, 0.02, 0.01, 0.005] {
        let mut pcfg = PredictionConfig::builtin();
        pcfg.position_m = pos;
        pcfg.rotation_deg = 2.0 * pos / 0.05;
        eprintln!("position_m {pos}:");
        let _ = run_with(LINK, 7, &kicks, pcfg);
    }
}
