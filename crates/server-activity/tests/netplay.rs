//! FATE-57 acceptance: one activity server and headless clients on
//! loopback, over WebTransport. The clients predict their own vehicles,
//! interpolate the other, drive and shoot, take the server's damage, and
//! end with their own vehicle where the server has it. A player can come in
//! after the start, or come back within the grace window, and play on from
//! the world the server sends; two vehicles can push each other with few
//! corrections.
//!
//! The tests run in simulated time: each turn of a loop is one server tick
//! and one client frame, 1/60 s, and the server's `TimeSync` and the
//! clients' clocks read that time. Packets still cross a real loopback, so a
//! busy machine only slows a test down: it cannot make the round trip
//! seconds long, which wall time would.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fate_core::{InputFrame, Quat};
use fate_game::aim::AimConfig;
use fate_game::sim_host::SimHost;
use fate_game::vehicle::Vehicles;
use fate_game::weapons::BUTTON_FIRE;
use fate_net::netplay::NetPlay;
use fate_net::predict::Chassis;
use fate_server_activity::ActivityServer;
use fate_server_activity::netlink::NetLink;
use fate_server_activity::server::HOLD;
use fate_sim::PhysicsWorld;
use fate_transport::native::{ClientOptions, NativeClient, PLAY_PATH, PLAY_WS_PATH, WT_TIMEOUT};
use fate_transport::{Incoming, Transport};

const SCENE: &str = "test.lagcomp.strafe";
const PLAY_TICKS: u32 = 600;

/// The server's chassis of each player's vehicle, by completed tick.
type Truth = Vec<(u32, Vec<Chassis>)>;

/// Each vehicle's parts: (attached, health share).
type Parts = Vec<Vec<(bool, f32)>>;

/// One simulated tick, µs.
const TICK_US: u64 = 16_667;

fn parts_of(world: &bevy_ecs::world::World) -> Parts {
    world
        .resource::<Vehicles>()
        .0
        .iter()
        .map(|v| {
            v.assembly
                .parts
                .iter()
                .map(|p| {
                    (
                        p.attached,
                        if p.max_health > 0.0 {
                            p.health / p.max_health
                        } else {
                            0.0
                        },
                    )
                })
                .collect()
        })
        .collect()
}

fn chassis_of(host: &SimHost) -> Vec<Chassis> {
    let w = &host.app.world;
    let p = w.resource::<fate_game::physics::Physics>();
    w.resource::<Vehicles>()
        .0
        .iter()
        .map(|v| {
            let s = p.world.body_state(v.assembly.root);
            Chassis {
                pos: [f64::from(s.pos.x), f64::from(s.pos.y), f64::from(s.pos.z)],
                rot: s.rot,
                ..Default::default()
            }
        })
        .collect()
}

fn angle_deg(a: Quat, b: Quat) -> f32 {
    2.0 * a.dot(b).abs().min(1.0).acos().to_degrees()
}

/// A headless client: its connection, its netcode and its world.
struct Client {
    link: NativeClient,
    np: NetPlay,
    host: SimHost,
}

/// The server, stepped by the test in simulated time.
struct Sim {
    server: ActivityServer,
    link: NetLink,
    clock: Arc<AtomicU64>,
    /// Simulated time now, µs.
    now_us: u64,
    truth: Truth,
    started: Instant,
}

impl Sim {
    fn new(activity: &str) -> Self {
        let local = "127.0.0.1:0".parse().unwrap();
        let mut link = NetLink::listen(local, Some(local), None).expect("listen");
        link.activity = activity.into();
        link.seed = 1;
        let clock = Arc::new(AtomicU64::new(0));
        link.clock = Some(clock.clone());
        Self {
            server: ActivityServer::new(activity, 1).expect("activity"),
            link,
            clock,
            now_us: 0,
            truth: Vec::new(),
            started: Instant::now(),
        }
    }

    fn connect(&self, name: &str) -> Client {
        let t = self.link.transport();
        let link = NativeClient::connect(ClientOptions {
            wt_url: Some(format!(
                "https://127.0.0.1:{}{PLAY_PATH}",
                t.wt_addr().port()
            )),
            cert_hashes: vec![t.cert_hash()],
            ws_url: Some(format!(
                "ws://127.0.0.1:{}{PLAY_WS_PATH}",
                t.ws_addr().unwrap().port()
            )),
            wt_timeout: WT_TIMEOUT,
            join: NetPlay::join(name.as_bytes()),
        })
        .expect("connect");
        Client {
            link,
            np: NetPlay::new(2, HOLD),
            host: SimHost::new(SCENE, 1).expect("scene"),
        }
    }

    /// One server tick, then time moves on a tick.
    fn step(&mut self) {
        self.server.tick(&mut self.link);
        self.truth
            .push((self.server.next_tick(), chassis_of(self.server.host())));
        self.now_us += TICK_US;
        self.clock.store(self.now_us, Ordering::Relaxed);
    }

    fn tick(&self) -> u32 {
        self.truth.last().map_or(0, |x| x.0)
    }

    /// Gives packets in flight a moment to land, and fails a run that
    /// cannot get through at all.
    fn breathe(&self, limit_s: u64) {
        std::thread::sleep(Duration::from_millis(2));
        assert!(
            self.started.elapsed() < Duration::from_secs(limit_s),
            "the match did not get through in {limit_s} s"
        );
    }

    /// The server's part states now.
    fn parts(&self) -> Parts {
        parts_of(&self.server.host().app.world)
    }
}

/// Slot 0 stands and fires at slot 1's vehicle where it draws it while
/// `fire`; anyone else drives straight.
fn input_for(c: &Client, fire: bool) -> InputFrame {
    if c.np.overlay().slot != Some(0) {
        return InputFrame {
            throttle: 90,
            ..Default::default()
        };
    }
    let mut f = InputFrame {
        brake: 255,
        buttons: fate_game::vehicle::BUTTON_HANDBRAKE,
        ..Default::default()
    };
    let seen =
        c.np.remote
            .get(fate_net::NetId(1))
            .and_then(|v| v.buffer.newest())
            .map(|s| s.pos);
    if let (Some(p), Some(s)) = (seen, own_body(c)) {
        let point = fate_core::Vec3::new(p[0] as f32, p[1] as f32 + 0.1, p[2] as f32);
        (f.aim_yaw, f.aim_pitch, f.aim_range) =
            AimConfig::builtin().encode_aim_input(s.pos, s.rot, point);
        if fire {
            f.buttons |= BUTTON_FIRE;
        }
    }
    f
}

/// The own vehicle's chassis body in the client's world.
fn own_body(c: &Client) -> Option<fate_sim::BodyState> {
    let w = &c.host.app.world;
    let own = c.np.own_entity()?;
    let root = w
        .resource::<Vehicles>()
        .0
        .iter()
        .find(|v| v.entity == own)?
        .assembly
        .root;
    Some(
        w.resource::<fate_game::physics::Physics>()
            .world
            .body_state(root),
    )
}

/// What arrived for a client.
fn poll(c: &mut Client, now_us: u64) {
    for i in c.link.poll() {
        match i {
            Incoming::Datagram(d) => c.np.on_datagram(&mut c.host.app, &d, now_us),
            Incoming::Event(e) => c.np.on_event(&mut c.host.app, &e),
            Incoming::Closed(why) => panic!("closed: {why}"),
        }
    }
}

/// One frame of a client at the simulated time: what arrived, then predict
/// and send.
fn pump(c: &mut Client, now_us: u64, input: InputFrame) {
    poll(c, now_us);
    for d in c.np.frame(&mut c.host.app, now_us, 1.0 / 60.0, input) {
        c.link.send_datagram(&d);
    }
}

/// Lets the last reliable events land once the server has stopped.
fn settle(clients: &mut [Client], now_us: u64) {
    for _ in 0..60 {
        for c in clients.iter_mut() {
            poll(c, now_us);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Every client holds the server's part states.
fn same_parts(clients: &[Client], server: &Parts) {
    for c in clients {
        let mine = parts_of(&c.host.app.world);
        for (v, (a, b)) in mine.iter().zip(server).enumerate() {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                assert!(
                    x.0 == y.0 && (x.1 - y.1).abs() < 1e-3,
                    "slot {:?}: vehicle {v} part {i}: client {x:?}, server {y:?}",
                    c.np.overlay().slot
                );
            }
        }
    }
}

/// Each client's own vehicle is where the server had it, at the newest
/// tick both hold.
fn agree(clients: &[Client], truth: &Truth, min_snapshots: u32) {
    for c in clients {
        let o = c.np.overlay().clone();
        let slot = usize::from(o.slot.expect("joined"));
        let (tick, server) = truth
            .iter()
            .rev()
            .find(|(t, _)| c.np.predicted(*t).is_some())
            .map(|(t, s)| (*t, s[slot]))
            .expect("a tick both hold");
        let mine = c.np.predicted(tick).unwrap();
        let d = mine.distance(&server);
        let a = angle_deg(mine.rot, server.rot);
        eprintln!(
            "slot {slot}: at tick {tick} predicted vs server {d:.4} m, {a:.3}°; {} corrections (last {:.3} m); {} snapshots; RTT {:.1} ms; {} remotes, buffer {:.1}",
            o.corrections, o.last_error_m, o.snapshots, o.rtt_ms, o.remotes, o.buffer_depth
        );
        assert!(d < 0.05 && a < 2.0, "slot {slot} off by {d} m, {a}°");
        assert!(o.snapshots > min_snapshots, "{} snapshots", o.snapshots);
        assert_eq!(o.remotes, 1);
    }
}

#[test]
fn two_clients_drive_and_shoot_and_agree_with_the_server() {
    let mut sim = Sim::new("activity.net_duel");
    let mut clients: Vec<Client> = (0..2)
        .map(|i| sim.connect(&format!("player-{i}")))
        .collect();
    let mut played_from = None;
    loop {
        sim.step();
        for c in clients.iter_mut() {
            // Slot 0 stands and fires at the target where it draws it, for
            // 340 ticks; slot 1 drives straight across its line of fire.
            let into_play = played_from.map_or(0, |p| c.host.app.tick().0.saturating_sub(p));
            let input = input_for(c, (60..400).contains(&into_play));
            pump(c, sim.now_us, input);
        }
        if played_from.is_none() && clients.iter().all(|c| c.np.overlay().slot.is_some()) {
            played_from = Some(sim.tick());
        }
        if played_from.is_some_and(|p| sim.tick() >= p + PLAY_TICKS) {
            break;
        }
        sim.breathe(120);
    }
    settle(&mut clients, sim.now_us);
    let server_parts = sim.parts();
    let damaged: usize = server_parts[1].iter().filter(|p| p.1 < 1.0).count();
    eprintln!(
        "server: target has {damaged} damaged parts, {} off",
        server_parts[1].iter().filter(|p| !p.0).count()
    );
    assert!(damaged > 0, "the target took no hits");
    same_parts(&clients, &server_parts);
    let shooter = clients
        .iter()
        .find(|c| c.np.overlay().slot == Some(0))
        .unwrap();
    eprintln!(
        "shooter: {} hits confirmed",
        shooter.np.overlay().hits_confirmed
    );
    assert!(shooter.np.overlay().hits_confirmed > 0);
    agree(&clients, &sim.truth, 250);
    // The activity record (FATE-63) reached both clients, reliably.
    let want = sim.server.activity_state();
    for c in &clients {
        let view = c.np.activity();
        let got = view.state().expect("an activity record");
        assert_eq!(got.phase, fate_net::activity::ActivityPhase::Running);
        assert_eq!(got.players.len(), 2);
        assert!(got.players.iter().all(|p| p.connected));
        assert_eq!(got.activity, want.activity);
        assert!(view.updates() >= 2, "{} updates", view.updates());
    }
    for s in &sim.server.input_stats() {
        eprintln!("server input stats: {s:?}");
    }
}

/// Slot 0 plays alone and shoots slot 1's empty vehicle; a second player
/// comes in 300 ticks after the start, takes the world (the damage
/// included) and drives; then drops and comes back with the same token
/// inside the grace window, and plays on in the same slot.
#[test]
fn a_late_joiner_and_a_reconnect_play_on_from_the_servers_world() {
    let mut sim = Sim::new("activity.net_open");
    let mut clients = vec![sim.connect("host")];
    let mut played_from = None;
    let mut late_world = None;
    let mut dropped_at = None;
    let mut back_at = None;
    loop {
        sim.step();
        for c in clients.iter_mut() {
            let into_play = played_from.map_or(0, |p| c.host.app.tick().0.saturating_sub(p));
            let input = input_for(c, (60..240).contains(&into_play));
            pump(c, sim.now_us, input);
        }
        let t = sim.tick();
        if played_from.is_none()
            && let Some(f) = clients[0].np.playing_from()
            && t >= f
        {
            played_from = Some(f);
        }
        let Some(p) = played_from else {
            sim.breathe(60);
            continue;
        };
        if clients.len() == 1 && dropped_at.is_none() && t >= p + 300 {
            clients.push(sim.connect("late"));
        }
        if late_world.is_none()
            && let Some(w) = clients.get(1).and_then(|c| c.np.world_loaded())
        {
            late_world = Some(w);
            eprintln!("late joiner took the world at tick {w}");
        }
        if dropped_at.is_none() && late_world.is_some_and(|w| t >= w + 150) {
            // Gone without a word, back a moment later on the same token.
            dropped_at = Some(t);
            assert_eq!(clients[1].np.overlay().slot, Some(1));
            clients.pop();
        }
        if back_at.is_none() && dropped_at.is_some_and(|d| t >= d + 30) {
            back_at = Some(t);
            clients.push(sim.connect("late"));
        }
        if back_at.is_some_and(|b| t >= b + 240) {
            break;
        }
        sim.breathe(120);
    }
    let back = clients[1].np.world_loaded().expect("the world on return");
    eprintln!("back in at tick {back}");
    assert_eq!(clients[1].np.overlay().slot, Some(1), "the same slot");
    settle(&mut clients, sim.now_us);
    let server_parts = sim.parts();
    let damaged = server_parts[1].iter().filter(|p| p.1 < 1.0).count();
    eprintln!("server: the empty vehicle has {damaged} damaged parts");
    assert!(damaged > 0, "no damage to carry over");
    same_parts(&clients, &server_parts);
    agree(&clients, &sim.truth, 100);
}

/// Slot 1 steers into slot 0's vehicle, which stands, and keeps pushing
/// it for 20 s: the touching case. Corrections are counted for the impact
/// (its first 2.5 s) and for the push after it, per client.
#[test]
fn touching_vehicles_need_few_corrections() {
    const TOUCH_TICKS: u32 = 1200;
    const IMPACT_TICKS: u32 = 150;
    let mut sim = Sim::new("activity.net_duel");
    let mut clients: Vec<Client> = (0..2)
        .map(|i| sim.connect(&format!("player-{i}")))
        .collect();
    let corrections = |clients: &[Client]| -> Vec<u32> {
        clients.iter().map(|c| c.np.overlay().corrections).collect()
    };
    let mut touched_at: Option<u32> = None;
    // Corrections so far at the touch and at the impact's end.
    let mut at_touch = vec![0u32; 2];
    let mut at_push = None;
    let (mut touching, mut sampled) = (0u32, 0u32);
    loop {
        sim.step();
        for c in clients.iter_mut() {
            let input = match c.np.overlay().slot {
                Some(1) => ram_input(c),
                _ => InputFrame {
                    brake: 255,
                    buttons: fate_game::vehicle::BUTTON_HANDBRAKE,
                    ..Default::default()
                },
            };
            pump(c, sim.now_us, input);
        }
        let t = sim.tick();
        let gap = sim
            .truth
            .last()
            .filter(|(_, c)| c.len() > 1)
            .map_or(f32::MAX, |(_, c)| c[0].distance(&c[1]));
        if touched_at.is_none() && gap < 5.0 {
            touched_at = Some(t);
            at_touch = corrections(&clients);
        }
        if let Some(from) = touched_at {
            if at_push.is_none() && t >= from + IMPACT_TICKS {
                at_push = Some(corrections(&clients));
            }
            sampled += 1;
            if gap < 5.0 {
                touching += 1;
            }
            if t >= from + TOUCH_TICKS {
                break;
            }
        }
        sim.breathe(120);
    }
    let at_push = at_push.unwrap();
    let share = f64::from(touching) / f64::from(sampled.max(1));
    eprintln!(
        "touching from tick {}, {:.0}% of the window",
        touched_at.unwrap(),
        100.0 * share
    );
    assert!(share > 0.9, "they came apart");
    let push_minutes = f64::from(TOUCH_TICKS - IMPACT_TICKS) / 3600.0;
    for (i, c) in clients.iter().enumerate() {
        let o = c.np.overlay();
        let impact = at_push[i] - at_touch[i];
        let push = o.corrections - at_push[i];
        let rate = f64::from(push) / push_minutes;
        eprintln!(
            "slot {:?}: {impact} corrections in the impact, {push} in the push after ({rate:.1} a minute); last {:.3} m",
            o.slot, o.last_error_m
        );
        eprintln!("{}", o.lines());
        assert_eq!(
            o.near, 1,
            "the other vehicle is posed at the predicted tick"
        );
        // With `contact_radius_m: 0` (the other vehicle only interpolated):
        // 12 and 17 in the impact, then 0 and 96 a minute in the push.
        assert!(
            rate < 5.0,
            "slot {:?}: {rate:.1} corrections a minute",
            o.slot
        );
    }
    agree(&clients, &sim.truth, 250);
}

/// Steers slot 1 at slot 0's vehicle where it draws it, on part throttle.
fn ram_input(c: &Client) -> InputFrame {
    let mut f = InputFrame {
        throttle: 70,
        ..Default::default()
    };
    let seen =
        c.np.remote
            .get(fate_net::NetId(0))
            .and_then(|v| v.buffer.newest())
            .map(|s| s.pos);
    if let (Some(p), Some(s)) = (seen, own_body(c)) {
        let to = fate_core::Vec3::new(p[0] as f32 - s.pos.x, 0.0, p[2] as f32 - s.pos.z)
            .normalize_or_zero();
        let right = s.rot * fate_core::Vec3::X;
        f.steer = (to.dot(right) * 300.0).clamp(-127.0, 127.0) as i8;
    }
    f
}

/// FATE-128: the time of day in a match is the server's. A host and a
/// player who joins 600 ticks later each derive the hour from their own
/// estimate of the server's clock, and both see the same sun as the server
/// tick gives, not the hour of their own join.
#[test]
fn every_client_in_a_match_sees_the_same_sun() {
    use fate_render::day_night::{Clock, sample};

    let mut sim = Sim::new("activity.net_open");
    let mut clients = vec![sim.connect("host")];
    let mut compared = 0u32;
    let mut late_from = None;
    loop {
        sim.step();
        for c in clients.iter_mut() {
            pump(c, sim.now_us, InputFrame::default());
        }
        let t = sim.tick();
        if clients.len() == 1 && t >= 600 {
            clients.push(sim.connect("late"));
            late_from = Some(t);
        }
        let ticks: Vec<Option<f64>> = clients
            .iter()
            .map(|c| c.np.server_tick(sim.now_us))
            .collect();
        if clients.len() == 2
            && let [Some(a), Some(b)] = ticks[..]
        {
            // Each estimate is within a few ticks of the server's.
            for (who, est) in [("host", a), ("late", b)] {
                assert!(
                    (est - f64::from(t)).abs() < 8.0,
                    "{who}: server tick {t}, estimated {est:.2}"
                );
            }
            let (ha, hb) = (Clock::server_hour(a), Clock::server_hour(b));
            let (la, lb) = (sample(ha), sample(hb));
            let degrees = la.sun_dir.angle_between(lb.sun_dir).to_degrees();
            assert!(
                degrees < 0.05,
                "tick {t}: host {ha:.5} h, late {hb:.5} h, suns {degrees:.4}° apart"
            );
            assert_eq!(la.headlight, lb.headlight);
            compared += 1;
        }
        if compared >= 240 {
            break;
        }
        sim.breathe(120);
    }
    // The late player took the match's hour, not the activity's start
    // hour at its own join.
    let late = clients[1].np.server_tick(sim.now_us).expect("synced");
    let joined = late_from.expect("joined");
    assert!(
        late > f64::from(joined),
        "late clock {late:.1} from {joined}"
    );
    let start = Clock::server_hour(0.0);
    let now = Clock::server_hour(late);
    eprintln!("compared {compared} frames; start {start:.4} h, now {now:.4} h");
    assert!(now - start > 0.2, "the late player's sun is the start hour");
}
