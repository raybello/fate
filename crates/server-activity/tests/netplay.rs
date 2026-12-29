//! FATE-57 part 3 acceptance: one activity server and two headless clients
//! on loopback, over WebTransport. The clients predict their own vehicles,
//! interpolate the other, drive and shoot for 600 ticks of play, and end
//! with their own vehicle where the server has it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
type Truth = Arc<Mutex<Vec<(u32, Vec<Chassis>)>>>;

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

#[test]
fn two_clients_drive_and_shoot_and_agree_with_the_server() {
    let local = "127.0.0.1:0".parse().unwrap();
    let mut link = NetLink::listen(local, Some(local), None).expect("listen");
    link.activity = ACTIVITY.into();
    link.seed = 1;
    let wt = link.transport().wt_addr().port();
    let ws = link.transport().ws_addr().unwrap().port();
    let hash = link.transport().cert_hash();
    let truth: Truth = Arc::default();
    let stop = Arc::new(AtomicBool::new(false));
    let server = {
        let (truth, stop) = (truth.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut server = ActivityServer::new(ACTIVITY, 1).expect("activity");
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
            server.input_stats()
        })
    };
    let mut clients: Vec<(NativeClient, NetPlay, SimHost)> = (0..2)
        .map(|i| {
            let c = NativeClient::connect(ClientOptions {
                wt_url: Some(format!("https://127.0.0.1:{wt}{PLAY_PATH}")),
                cert_hashes: vec![hash],
                ws_url: Some(format!("ws://127.0.0.1:{ws}{PLAY_WS_PATH}")),
                wt_timeout: WT_TIMEOUT,
                join: NetPlay::join(format!("player-{i}").as_bytes()),
            })
            .expect("connect");
            (
                c,
                NetPlay::new(2, HOLD),
                SimHost::new(SCENE, 1).expect("scene"),
            )
        })
        .collect();
    let start = Instant::now();
    let mut last = start;
    let mut played_from = None;
    loop {
        let now = Instant::now();
        let dt = (now - last).as_secs_f32();
        last = now;
        let now_us = (now - start).as_micros() as u64;
        for (link, np, host) in clients.iter_mut() {
            for i in link.poll() {
                match i {
                    Incoming::Datagram(d) => np.on_datagram(&mut host.app, &d, now_us),
                    Incoming::Event(e) => np.on_event(&mut host.app, &e),
                    Incoming::Closed(why) => panic!("closed: {why}"),
                }
            }
            let t = host.app.tick().0;
            // Slot 0 backs away on a slow turn, firing over the yard (aimed
            // 20° up: damage is not replicated into the clients' worlds yet,
            // so hits stay out of this test); slot 1 drives a weave.
            let live = match np.overlay().slot {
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
            for d in np.frame(&mut host.app, now_us, dt.max(1e-4), live) {
                link.send_datagram(&d);
            }
        }
        let server_tick = truth.lock().unwrap().last().map_or(0, |x| x.0);
        if played_from.is_none() && clients.iter().all(|c| c.1.overlay().slot.is_some()) {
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
    stop.store(true, Ordering::Relaxed);
    let stats = server.join().unwrap();
    let truth = truth.lock().unwrap();
    for (_, np, _) in &clients {
        let o = np.overlay().clone();
        let slot = usize::from(o.slot.expect("joined"));
        // The newest server tick the client's ring still holds.
        let (tick, server) = truth
            .iter()
            .rev()
            .find(|(t, _)| np.predicted(*t).is_some())
            .map(|(t, c)| (*t, c[slot]))
            .expect("a tick both hold");
        let mine = np.predicted(tick).unwrap();
        let d = mine.distance(&server);
        let a = angle_deg(mine.rot, server.rot);
        eprintln!(
            "slot {slot}: at tick {tick} predicted vs server {d:.4} m, {a:.3}°; {} corrections (last {:.3} m); {} snapshots; RTT {:.1} ms; {} remotes, buffer {:.1}",
            o.corrections, o.last_error_m, o.snapshots, o.rtt_ms, o.remotes, o.buffer_depth
        );
        assert!(d < 0.05 && a < 2.0, "slot {slot} off by {d} m, {a}°");
        assert!(o.snapshots > 250, "{} snapshots", o.snapshots);
        assert_eq!(o.remotes, 1);
    }
    for s in &stats {
        eprintln!("server input stats: {s:?}");
    }
}
