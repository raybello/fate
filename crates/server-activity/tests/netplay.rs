//! FATE-57 acceptance: one activity server and headless clients on
//! loopback, over WebTransport. The clients predict their own vehicles,
//! interpolate the other, drive and shoot, take the server's damage, and
//! end with their own vehicle where the server has it. A player can come in
//! after the start, or come back within the grace window, and play on from
//! the world the server sends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
type Truth = Arc<Mutex<Vec<(u32, Vec<Chassis>)>>>;

/// Each vehicle's parts: (attached, health share).
type Parts = Vec<Vec<(bool, f32)>>;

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

/// Where the server listens.
#[derive(Clone)]
struct Addr {
    wt: u16,
    ws: u16,
    hash: [u8; 32],
}

fn connect(a: &Addr, name: &str) -> Client {
    let link = NativeClient::connect(ClientOptions {
        wt_url: Some(format!("https://127.0.0.1:{}{PLAY_PATH}", a.wt)),
        cert_hashes: vec![a.hash],
        ws_url: Some(format!("ws://127.0.0.1:{}{PLAY_WS_PATH}", a.ws)),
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

/// The server on its own thread at 60 Hz until `stop`; it returns its input
/// stats and the parts of every vehicle.
struct Running {
    addr: Addr,
    truth: Truth,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<(Vec<fate_server_activity::input_queue::InputStats>, Parts)>,
}

fn serve(activity: &'static str) -> Running {
    let local = "127.0.0.1:0".parse().unwrap();
    let mut link = NetLink::listen(local, Some(local), None).expect("listen");
    link.activity = activity.into();
    link.seed = 1;
    let addr = Addr {
        wt: link.transport().wt_addr().port(),
        ws: link.transport().ws_addr().unwrap().port(),
        hash: link.transport().cert_hash(),
    };
    let truth: Truth = Arc::default();
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let (truth, stop) = (truth.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut server = ActivityServer::new(activity, 1).expect("activity");
            let start = Instant::now();
            let mut t = 0u32;
            while !stop.load(Ordering::Relaxed) {
                let due = start + Duration::from_secs_f64(f64::from(t) / 60.0);
                if let Some(w) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(w);
                }
                server.tick(&mut link);
                t += 1;
                truth
                    .lock()
                    .unwrap()
                    .push((server.next_tick(), chassis_of(server.host())));
            }
            (server.input_stats(), parts_of(&server.host().app.world))
        })
    };
    Running {
        addr,
        truth,
        stop,
        thread,
    }
}

impl Running {
    fn tick(&self) -> u32 {
        self.truth.lock().unwrap().last().map_or(0, |x| x.0)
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
    let w = &c.host.app.world;
    let root = c.np.own_entity().and_then(|own| {
        w.resource::<Vehicles>()
            .0
            .iter()
            .find(|v| v.entity == own)
            .map(|v| v.assembly.root)
    });
    if let (Some(p), Some(root)) = (seen, root) {
        let s = w
            .resource::<fate_game::physics::Physics>()
            .world
            .body_state(root);
        let point = fate_core::Vec3::new(p[0] as f32, p[1] as f32 + 0.1, p[2] as f32);
        (f.aim_yaw, f.aim_pitch, f.aim_range) =
            AimConfig::builtin().encode_aim_input(s.pos, s.rot, point);
        if fire {
            f.buttons |= BUTTON_FIRE;
        }
    }
    f
}

/// One frame of a client: what arrived, then predict and send.
fn pump(c: &mut Client, start: Instant, dt: f32, input: InputFrame) {
    let now_us = (Instant::now() - start).as_micros() as u64;
    for i in c.link.poll() {
        match i {
            Incoming::Datagram(d) => c.np.on_datagram(&mut c.host.app, &d, now_us),
            Incoming::Event(e) => c.np.on_event(&mut c.host.app, &e),
            Incoming::Closed(why) => panic!("closed: {why}"),
        }
    }
    for d in c.np.frame(&mut c.host.app, now_us, dt.max(1e-4), input) {
        c.link.send_datagram(&d);
    }
}

/// Lets the last reliable events land after the server stops.
fn settle(clients: &mut [Client], start: Instant) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(300) {
        let now_us = (Instant::now() - start).as_micros() as u64;
        for c in clients.iter_mut() {
            for i in c.link.poll() {
                match i {
                    Incoming::Datagram(d) => c.np.on_datagram(&mut c.host.app, &d, now_us),
                    Incoming::Event(e) => c.np.on_event(&mut c.host.app, &e),
                    Incoming::Closed(_) => {}
                }
            }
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
    let truth = truth.lock().unwrap();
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
    let srv = serve("activity.net_duel");
    let mut clients: Vec<Client> = (0..2)
        .map(|i| connect(&srv.addr, &format!("player-{i}")))
        .collect();
    let start = Instant::now();
    let mut last = start;
    let mut played_from = None;
    loop {
        let now = Instant::now();
        let dt = (now - last).as_secs_f32();
        last = now;
        for c in clients.iter_mut() {
            let into_play = played_from.map_or(0, |p| c.host.app.tick().0.saturating_sub(p));
            let input = input_for(c, (60..400).contains(&into_play));
            pump(c, start, dt, input);
        }
        let server_tick = srv.tick();
        if played_from.is_none() && clients.iter().all(|c| c.np.overlay().slot.is_some()) {
            played_from = Some(server_tick);
        }
        if played_from.is_some_and(|p| server_tick >= p + PLAY_TICKS) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(40),
            "the match did not finish"
        );
        std::thread::sleep(Duration::from_millis(4));
    }
    srv.stop.store(true, Ordering::Relaxed);
    let (stats, server_parts) = srv.thread.join().unwrap();
    settle(&mut clients, start);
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
    agree(&clients, &srv.truth, 250);
    for s in &stats {
        eprintln!("server input stats: {s:?}");
    }
}

/// Slot 0 plays alone and shoots slot 1's empty vehicle; a second player
/// comes in 300 ticks after the start, takes the world (the damage
/// included) and drives; then drops and comes back with the same token
/// inside the grace window, and plays on in the same slot.
#[test]
fn a_late_joiner_and_a_reconnect_play_on_from_the_servers_world() {
    let srv = serve("activity.net_open");
    let start = Instant::now();
    let mut clients = vec![connect(&srv.addr, "host")];
    let mut last = start;
    let mut played_from = None;
    // (server tick, what happens): the late join, the drop and the return.
    let mut late_at = None;
    let mut dropped_at = None;
    let mut back_at = None;
    let mut late_world = None;
    loop {
        let now = Instant::now();
        let dt = (now - last).as_secs_f32();
        last = now;
        for c in clients.iter_mut() {
            let into_play = played_from.map_or(0, |p| c.host.app.tick().0.saturating_sub(p));
            let input = input_for(c, (60..240).contains(&into_play));
            pump(c, start, dt, input);
        }
        let t = srv.tick();
        if played_from.is_none()
            && let Some(f) = clients[0].np.playing_from()
            && t >= f
        {
            played_from = Some(f);
        }
        let Some(p) = played_from else {
            assert!(start.elapsed() < Duration::from_secs(20), "never started");
            std::thread::sleep(Duration::from_millis(4));
            continue;
        };
        if late_at.is_none() && t >= p + 300 {
            late_at = Some(t);
            clients.push(connect(&srv.addr, "late"));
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
            clients.push(connect(&srv.addr, "late"));
        }
        if back_at.is_some_and(|b| t >= b + 240) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the match did not get through"
        );
        std::thread::sleep(Duration::from_millis(4));
    }
    let back = clients[1].np.world_loaded().expect("the world on return");
    eprintln!("back in at tick {back}");
    assert_eq!(clients[1].np.overlay().slot, Some(1), "the same slot");
    srv.stop.store(true, Ordering::Relaxed);
    let (_, server_parts) = srv.thread.join().unwrap();
    settle(&mut clients, start);
    let damaged = server_parts[1].iter().filter(|p| p.1 < 1.0).count();
    eprintln!("server: the empty vehicle has {damaged} damaged parts");
    assert!(damaged > 0, "no damage to carry over");
    same_parts(&clients, &server_parts);
    agree(&clients, &srv.truth, 100);
}
