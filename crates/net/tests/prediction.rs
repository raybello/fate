//! FATE-57 acceptance, with a toy vehicle in place of the physics engine:
//! a server and a predicting client over `sim_link`, through the real
//! protocol (inputs, snapshots, OwnVehicleState and TimeSync).

use fate_core::{InputFrame, Quat, Vec3, WorldPos};
use fate_net::NetConfig;
use fate_net::entity::{EntityKind, EntityState, NetEntity, NetId};
use fate_net::messages::{BodyState, Input, OwnVehicleState, Ping, TimeSync};
use fate_net::predict::{Chassis, ClockSync, PredictedSim, PredictionConfig, Predictor, TICK_US};
use fate_net::session::{ClientConn, ClientIncoming, Observer, ServerConn, ServerIncoming};
use fate_net::sim_link::{LinkConfig, SimLink};
use fate_net::snapshot::find;
use glam::I64Vec3;

const DT: f32 = 1.0 / 60.0;

/// A deterministic toy car: speed, heading and a lateral slip that decays.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Car {
    x: f32,
    z: f32,
    heading: f32,
    speed: f32,
    slip: f32,
}

impl Car {
    fn start() -> Self {
        Self {
            x: 3.0,
            z: 5.0,
            heading: 0.0,
            speed: 0.0,
            slip: 0.0,
        }
    }

    fn step(&mut self, i: &InputFrame) {
        self.speed += (i.throttle_f32() * 8.0 - self.speed * 0.15 - i.brake_f32() * 12.0) * DT;
        self.speed = self.speed.max(0.0);
        self.heading += i.steer_f32() * 0.9 * self.speed.min(12.0) / 12.0 * DT * 2.0;
        let (s, c) = self.heading.sin_cos();
        self.x += (s * self.speed + c * self.slip) * DT;
        self.z += (c * self.speed - s * self.slip) * DT;
        self.slip *= 0.95;
    }

    fn chassis(&self) -> Chassis {
        Chassis {
            pos: [f64::from(self.x), 0.5, f64::from(self.z)],
            rot: Quat::from_rotation_y(self.heading),
            ..Default::default()
        }
    }

    fn entity(&self) -> EntityState {
        EntityState {
            id: NetId(0),
            kind: EntityKind::Vehicle,
            pos: WorldPos::new(I64Vec3::ZERO, Vec3::new(self.x, 0.5, self.z)),
            rot: Quat::from_rotation_y(self.heading),
            ..Default::default()
        }
    }

    /// The exact state, as the server would send it.
    fn own(&self, tick: u32) -> OwnVehicleState {
        OwnVehicleState {
            tick,
            id: NetId(0),
            chunk: [0, 0, 0],
            bodies: vec![BodyState {
                local: [self.x, 0.5, self.z],
                ..Default::default()
            }],
            aux: vec![
                self.heading.to_bits(),
                self.speed.to_bits(),
                self.slip.to_bits(),
            ],
        }
    }
}

impl PredictedSim for Car {
    type State = Car;
    fn save(&self) -> Car {
        *self
    }
    fn load(&mut self, s: &Car) {
        *self = *s;
    }
    fn apply_server(&mut self, own: &OwnVehicleState) {
        let b = own.bodies[0];
        self.x = b.local[0];
        self.z = b.local[2];
        self.heading = f32::from_bits(own.aux[0]);
        self.speed = f32::from_bits(own.aux[1]);
        self.slip = f32::from_bits(own.aux[2]);
    }
    fn step(&mut self, i: &InputFrame) {
        Car::step(self, i);
    }
    fn chassis(&self) -> Chassis {
        Car::chassis(self)
    }
}

/// A scripted lap: accelerate, weave through four turns, brake.
fn lap_input(tick: u32) -> InputFrame {
    let t = tick % 1200;
    InputFrame {
        throttle: if t < 1000 { 110 } else { 0 },
        brake: if t >= 1000 { 120 } else { 0 },
        steer: match t / 150 {
            1 | 5 => 90,
            3 | 7 => -90,
            _ => 0,
        },
        ..Default::default()
    }
}

struct Run {
    corrections: u32,
    snaps: u32,
    late_inputs: u32,
    mean_err_m: f64,
    max_err_m: f64,
    seconds: f64,
}

/// Runs `secs` seconds: the server simulates the car, kicked sideways at
/// the ticks in `kicks` (which the client cannot know), and the client
/// predicts it. The visual error is the drawn pose against the server's
/// pose at the same tick.
fn run(link: LinkConfig, secs: u32, kicks: &[(u32, f32)], seed: u64) -> Run {
    let cfg = NetConfig::builtin();
    let pcfg = PredictionConfig::builtin();
    let mut down = SimLink::new(link, seed);
    let mut up = SimLink::new(link, seed + 1);
    let mut server = ServerConn::new(&cfg);
    let mut client = ClientConn::new(&cfg);
    let mut clock = ClockSync::new(&pcfg);
    let mut truth: Vec<Car> = vec![Car::start()];
    let mut car = Car::start();
    let mut predictor: Option<Predictor<Car>> = None;
    let mut client_tick_f = 0.0f64;
    let mut drawn: Vec<(usize, [f64; 3])> = Vec::new();
    let mut out = Vec::new();
    let end_us = u64::from(secs) * 1_000_000;
    let mut server_tick = 0u32;
    let mut next_server_us = TICK_US;
    let mut last_frames: Vec<InputFrame> = Vec::new();
    let mut now = 0u64;
    while now < end_us {
        now += 1000; // 1 ms steps
        // The server ticks on its own clock.
        while now as f64 >= next_server_us {
            next_server_us += TICK_US;
            let input = server.inputs.take(server_tick);
            car.step(&input);
            if let Some(&(_, v)) = kicks.iter().find(|(t, _)| *t == server_tick) {
                car.slip += v;
            }
            server_tick += 1;
            truth.push(car);
            if server_tick.is_multiple_of(cfg.snapshot_every_ticks) {
                out.clear();
                let world = vec![NetEntity::quantise(&car.entity(), &cfg)];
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
            if server_tick.is_multiple_of(cfg.own_state_every_ticks) {
                let d = server.write_own_state(&car.own(server_tick), &cfg);
                down.send(now, &d);
            }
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
        // The client.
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
                    if let Some(p) = predictor.as_mut() {
                        let mut c = Car::start();
                        c.apply_server(&own);
                        p.on_own_state(&own, &c.chassis());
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
        // At join the clock jumps to the target; after that it slews.
        match clock.rate(client_tick_f, now) {
            Some(rate) if predictor.is_some() => client_tick_f += rate * 1000.0 / TICK_US,
            _ => client_tick_f = target,
        }
        let p = predictor.get_or_insert_with(|| {
            // Join: start predicting at the clock's tick. The server has had
            // no input yet, so its car is still where it started.
            Predictor::new(Car::start(), client_tick_f.floor() as u32, &pcfg)
        });
        // The clock's tick is the one whose input goes out now.
        while f64::from(p.tick()) <= client_tick_f.floor() {
            let t = p.tick();
            let input = lap_input(t);
            p.predict(input);
            last_frames.push(input);
            if last_frames.len() > 8 {
                last_frames.remove(0);
            }
            let m = Input {
                view_tick: None,
                first_tick: t + 1 - last_frames.len() as u32,
                frames: last_frames.clone(),
            };
            let d = client.write_input(&m, &cfg);
            up.send(now, &d);
            p.frame(1.0 / 60.0);
            // What is drawn for this tick, to compare with the server's
            // pose once it has simulated the tick.
            if now > 2_000_000 {
                drawn.push((p.tick() as usize, p.drawn().0));
            }
        }
    }
    let p = predictor.expect("predicting");
    let (mut err_sum, mut err_max, mut err_n) = (0.0f64, 0.0f64, 0u32);
    for (k, pos) in drawn.iter().filter(|(k, _)| *k < truth.len()) {
        let t = truth[*k].chassis().pos;
        let e = ((pos[0] - t[0]).powi(2) + (pos[2] - t[2]).powi(2)).sqrt();
        err_sum += e;
        err_max = err_max.max(e);
        err_n += 1;
    }
    eprintln!(
        "{secs} s, {} kicks: {} corrections ({} snaps), {} ticks without input, visual error mean {:.4} m, max {:.4} m",
        kicks.len(),
        p.stats.corrections,
        p.stats.snaps,
        server.inputs.missing,
        err_sum / f64::from(err_n.max(1)),
        err_max
    );
    Run {
        corrections: p.stats.corrections,
        snaps: p.stats.snaps,
        late_inputs: server.inputs.missing,
        mean_err_m: err_sum / f64::from(err_n.max(1)),
        max_err_m: err_max,
        seconds: f64::from(secs),
    }
}

#[test]
fn a_clean_network_needs_almost_no_corrections() {
    let r = run(
        LinkConfig {
            latency_us: 30_000,
            jitter_us: 2_000,
            ..LinkConfig::IDEAL
        },
        40,
        &[],
        1,
    );
    // 07b: at most 1 correction per 10 s on a clean network. The first
    // few ticks, before the clock has synced, may repeat an input.
    assert!(
        f64::from(r.corrections) <= r.seconds / 10.0,
        "{} corrections",
        r.corrections
    );
    assert!(
        r.mean_err_m < 0.01 && r.max_err_m < 0.05,
        "mean {} max {}",
        r.mean_err_m,
        r.max_err_m
    );
}

#[test]
fn a_scripted_lap_over_the_ci_link_stays_within_the_error_budget() {
    // 100 ms ± 20 ms, 2 % loss each way, 40 s: the lap is driven by inputs
    // only, so the client predicts it; a lost input packet is covered by
    // the 8 frames of redundancy, and the lead keeps inputs on time.
    let r = run(LinkConfig::CI, 40, &[], 2);
    assert!(
        r.late_inputs < 30,
        "{} ticks without an input",
        r.late_inputs
    );
    assert!(
        f64::from(r.corrections) <= 6.0 * r.seconds / 10.0,
        "{} corrections",
        r.corrections
    );
    assert!(r.mean_err_m < 0.03, "mean visual error {} m", r.mean_err_m);
    assert!(r.max_err_m < 0.10, "max visual error {} m", r.max_err_m);
}

#[test]
fn server_only_knocks_are_corrected_and_smoothed() {
    // The server's car is knocked sideways every 5 s, which the client
    // cannot predict: each costs one correction, and the visual error is
    // smoothed rather than jumping.
    let kicks: Vec<(u32, f32)> = (1..8).map(|i| (i * 300, 0.6)).collect();
    let r = run(LinkConfig::CI, 40, &kicks, 3);
    assert!(
        r.corrections >= 7 && f64::from(r.corrections) <= 6.0 * r.seconds / 10.0,
        "{} corrections",
        r.corrections
    );
    assert_eq!(r.snaps, 0);
    assert!(r.max_err_m < 0.25, "max visual error {} m", r.max_err_m);
}

#[test]
fn the_same_inputs_give_the_same_state_after_600_ticks() {
    // The determinism half of the acceptance, for the predictor's own
    // bookkeeping: predicting 600 ticks equals simulating them directly,
    // and a correction to the true state at tick 300 changes nothing.
    let pcfg = PredictionConfig::builtin();
    let mut p = Predictor::new(Car::start(), 0, &pcfg);
    let mut direct = Car::start();
    for t in 0..600 {
        p.predict(lap_input(t));
        direct.step(&lap_input(t));
        if t == 300 {
            let mut at = Car::start();
            for k in 0..=300 {
                at.step(&lap_input(k));
            }
            let own = at.own(301);
            assert!(!p.on_own_state(&own, &at.chassis()), "nothing to correct");
        }
    }
    assert_eq!(p.sim, direct);
    assert_eq!(p.stats.corrections, 0);
}
