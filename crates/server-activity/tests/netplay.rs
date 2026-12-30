//! FATE-57 part 3 acceptance: one activity server and two headless clients
//! on loopback, over WebTransport. The clients predict their own vehicles,
//! interpolate the other, drive and shoot for 600 ticks of play, and end
//! with their own vehicle where the server has it.
//!
//! The test runs in simulated time: each turn of its loop is one server
//! tick and one client frame, 1/60 s, and the server's `TimeSync` and the
//! clients' clocks read that time. Packets still cross a real loopback, so a
//! busy machine only slows the test down: it cannot make the round trip
//! seconds long, which wall time would.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fate_core::{InputFrame, Quat};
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

const ACTIVITY: &str = "activity.net_duel";
const SCENE: &str = "test.lagcomp.strafe";
const PLAY_TICKS: u32 = 600;

/// The server's chassis of each player's vehicle, by completed tick.
type Truth = Vec<(u32, Vec<Chassis>)>;

/// One simulated tick, µs.
const TICK_US: u64 = 16_667;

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
}

/// One frame of a client at the simulated time: what arrived, then predict
/// and send.
fn pump(c: &mut Client, now_us: u64, input: InputFrame) {
    for i in c.link.poll() {
        match i {
            Incoming::Datagram(d) => c.np.on_datagram(&mut c.host.app, &d, now_us),
            Incoming::Event(e) => c.np.on_event(&mut c.host.app, &e),
            Incoming::Closed(why) => panic!("closed: {why}"),
        }
    }
    for d in c.np.frame(&mut c.host.app, now_us, 1.0 / 60.0, input) {
        c.link.send_datagram(&d);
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
    let mut sim = Sim::new(ACTIVITY);
    let mut clients: Vec<Client> = (0..2)
        .map(|i| sim.connect(&format!("player-{i}")))
        .collect();
    let mut played_from = None;
    loop {
        sim.step();
        for c in clients.iter_mut() {
            let t = c.host.app.tick().0;
            // Slot 0 backs away on a slow turn, firing over the yard (aimed
            // 20° up: damage is not replicated into the clients' worlds yet,
            // so hits stay out of this test); slot 1 drives a weave.
            let input = match c.np.overlay().slot {
                Some(0) => InputFrame {
                    throttle: -50,
                    steer: 40,
                    buttons: BUTTON_FIRE,
                    aim_pitch: 3641,
                    ..Default::default()
                },
                _ => InputFrame {
                    throttle: 100,
                    steer: (((t / 40) % 5) as i8 - 2) * 30,
                    ..Default::default()
                },
            };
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
