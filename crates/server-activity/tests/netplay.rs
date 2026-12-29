//! FATE-57 part 3 acceptance: one activity server and two headless clients
//! on loopback, over WebTransport. The clients predict their own vehicles,
//! interpolate the other, drive and shoot for 600 ticks of play, and end
//! with their own vehicle where the server has it.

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

const ACTIVITY: &str = "activity.net_duel";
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
            (server.input_stats(), parts_of(&server.host().app.world))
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
            let into_play = played_from.map_or(0, |p| t.saturating_sub(p));
            // Slot 0 stands and fires at the target where it draws it, for
            // 340 ticks; slot 1 drives straight across its line of fire.
            let live = match np.overlay().slot {
                Some(0) => {
                    let mut f = InputFrame {
                        brake: 255,
                        buttons: fate_game::vehicle::BUTTON_HANDBRAKE,
                        ..Default::default()
                    };
                    let seen = np
                        .remote
                        .get(fate_net::NetId(1))
                        .and_then(|v| v.buffer.newest())
                        .map(|s| s.pos);
                    if let (Some(p), Some(own)) = (seen, np.own_entity()) {
                        let w = &host.app.world;
                        let root = w
                            .resource::<Vehicles>()
                            .0
                            .iter()
                            .find(|v| v.entity == own)
                            .map(|v| v.assembly.root);
                        if let Some(root) = root {
                            let s = w
                                .resource::<fate_game::physics::Physics>()
                                .world
                                .body_state(root);
                            let point =
                                fate_core::Vec3::new(p[0] as f32, p[1] as f32 + 0.1, p[2] as f32);
                            (f.aim_yaw, f.aim_pitch, f.aim_range) =
                                AimConfig::builtin().encode_aim_input(s.pos, s.rot, point);
                            if (60..400).contains(&into_play) {
                                f.buttons |= BUTTON_FIRE;
                            }
                        }
                    }
                    f
                }
                _ => InputFrame {
                    throttle: 90,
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
    let (stats, server_parts) = server.join().unwrap();
    // Late events (the last snapshots' damage) land.
    let settle = Instant::now();
    while settle.elapsed() < Duration::from_millis(300) {
        let now_us = (Instant::now() - start).as_micros() as u64;
        for (link, np, host) in clients.iter_mut() {
            for i in link.poll() {
                match i {
                    Incoming::Datagram(d) => np.on_datagram(&mut host.app, &d, now_us),
                    Incoming::Event(e) => np.on_event(&mut host.app, &e),
                    Incoming::Closed(_) => {}
                }
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let damaged: usize = server_parts[1].iter().filter(|p| p.1 < 1.0).count();
    eprintln!(
        "server: target has {damaged} damaged parts, {} off",
        server_parts[1].iter().filter(|p| !p.0).count()
    );
    assert!(damaged > 0, "the target took no hits");
    for (_, np, host) in &clients {
        let mine = parts_of(&host.app.world);
        for (v, (a, b)) in mine.iter().zip(&server_parts).enumerate() {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                assert!(
                    x.0 == y.0 && (x.1 - y.1).abs() < 1e-3,
                    "slot {:?}: vehicle {v} part {i}: client {x:?}, server {y:?}",
                    np.overlay().slot
                );
            }
        }
    }
    let shooter = clients
        .iter()
        .find(|c| c.1.overlay().slot == Some(0))
        .unwrap();
    eprintln!(
        "shooter: {} hits confirmed",
        shooter.1.overlay().hits_confirmed
    );
    assert!(shooter.1.overlay().hits_confirmed > 0);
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
