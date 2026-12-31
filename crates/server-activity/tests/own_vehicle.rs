//! Players' own garage vehicles in a match (FATE-60): the vehicle in the
//! join token is the one the server, every client and the replay build, with
//! its weapons and its wear. One that cannot play is refused with a reason.

mod common;

use std::time::{Duration, Instant};

use common::{HOOD, MG, driven, garage_vehicle};
use ed25519_dalek::{Signer, SigningKey};
use fate_core::InputFrame;
use fate_game::activity;
use fate_game::brawl::BrawlRun;
use fate_game::sim_host::SimHost;
use fate_meta::{BroughtVehicle, JoinToken, ServerAuth, SignedToken, signing, wire};
use fate_net::netplay::NetPlay;
use fate_replay::{Replay, playback};
use fate_server_activity::ActivityServer;
use fate_server_activity::door::Door;
use fate_server_activity::loopback::BotLink;
use fate_server_activity::netlink::NetLink;
use fate_server_activity::rules::rules_for;
use fate_server_activity::server::HOLD;
use fate_server_activity::session::Pass;
use fate_tools::replay_check::{Verdict, verify};
use fate_transport::native::{ClientOptions, NativeClient, PLAY_PATH, WT_TIMEOUT};
use fate_transport::{Incoming, Transport};

const SEDAN: &str = "vehicle.sedan";
const POLICE: &str = "vehicle.police_sedan";
const PICKUP: &str = "vehicle.pickup_4x4_art";
/// The scene's own gun.
const STOCK_MG: &str = "weapon.mg_light_heavy";

fn gun(part: &str) -> Vec<(String, String)> {
    vec![(HOOD.into(), part.into())]
}

/// Twelve bots in Scrapyard Brawl: three bring an armed sedan, a police
/// sedan and nothing; two bring what may not play.
#[test]
fn a_bot_match_spawns_the_vehicles_players_brought() {
    let mut def = activity::find("activity.scrapyard_brawl").expect("the activity");
    def.countdown_s = 0.5;
    def.duration_s = Some(15.0);
    def.results_s = 0.5;
    let mut server = ActivityServer::with_rules(&def, rules_for(&def), 1).expect("activity");
    server.record_match(7, &def.id, 0);

    let mut misfit = garage_vehicle(4, SEDAN, &[(HOOD, MG)]);
    // A tyre where the engine goes.
    let tyre = fate_meta::ArchetypeId::of("tire.street");
    let engine = fate_meta::MountSlot::of("ANCHOR_engine");
    let bad = misfit
        .items
        .iter_mut()
        .find(|i| i.equipped_on.is_some_and(|(_, s)| s == engine));
    bad.expect("an engine").archetype = tyre;
    let brings: [Option<BroughtVehicle>; 5] = [
        Some(garage_vehicle(1, SEDAN, &[(HOOD, MG)])),
        Some(garage_vehicle(2, POLICE, &[(HOOD, MG)])),
        None,
        Some(garage_vehicle(3, SEDAN, &[])),
        Some(misfit),
    ];
    let passes = (0..12)
        .map(|n| {
            let brought = brings.get(n).cloned().flatten();
            Pass {
                vehicle: brought.as_ref().map(|b| b.vehicle.id),
                brought: brought.map(Into::into),
                ..Pass::local(n as u64)
            }
        })
        .collect();
    let mut link = BotLink::new(&def.scenario, 12, 0.0, 1)
        .expect("scene")
        .with_passes(passes);
    server.tick(&mut link);
    let world = &server.host().app.world;
    let (class, weapons, health) = driven(world, 0);
    assert_eq!((class.as_str(), weapons), (SEDAN, gun(MG)));
    assert!(
        (health - 0.8).abs() < 0.01,
        "worn as in the garage: {health}"
    );
    let (class, weapons, _) = driven(world, 1);
    assert_eq!((class.as_str(), weapons), (POLICE, gun(MG)));
    for slot in 2..12 {
        let (class, weapons, health) = driven(world, slot);
        assert_eq!((class.as_str(), weapons), (PICKUP, gun(STOCK_MG)), "{slot}");
        assert!(health > 0.99);
    }
    let own = &world.resource::<BrawlRun>().own;
    assert!(own.contains_key(&0) && own.contains_key(&2));
    assert!(!own.contains_key(&3), "a stand-in is not theirs to lose");
    let told: Vec<usize> = link.notices.iter().map(|n| n.0).collect();
    assert_eq!(told, [3, 4], "{:?}", link.notices);
    assert_eq!(
        link.notices[0].1,
        "Car 3 cannot play: it has no weapon, and this activity takes armed vehicles only. You drive a stock vehicle."
    );
    assert!(
        link.notices[1].1.contains("ANCHOR_engine"),
        "{:?}",
        link.notices
    );

    // The match plays on, and its replay is the same match.
    while !server.closed() {
        server.tick(&mut link);
    }
    let bytes = server.finish().0.to_bytes().expect("encodes");
    let replay = Replay::from_bytes(&bytes).expect("decodes");
    assert_eq!(replay.loadouts.len(), 2);
    let checkpoints = replay.match_log.as_ref().map_or(0, |l| l.checkpoints.len());
    let ticks = replay.ticks();

    // The replay viewer steps it its own way, to the same states.
    let mut app = fate_core::App::new();
    fate_game::scenarios::make(&replay.header.scenario)
        .expect("scene")
        .build(&mut app, replay.header.seed);
    playback::install(&mut app, std::sync::Arc::new(replay.clone()));
    app.step_ticks(ticks);
    let p = app.world.resource::<playback::Playback>();
    assert_eq!((p.mismatch, p.checked), (None, checkpoints));

    assert_eq!(
        verify(replay, &mut |_, _| {}).expect("runs"),
        Verdict::Clean { checkpoints, ticks }
    );
}

/// A player of a slot whose first player left before the start gets the
/// scene's vehicle, not the one left behind.
#[test]
fn the_next_player_of_a_slot_does_not_inherit_a_vehicle() {
    use fate_server_activity::link::{ConnId, Reply};
    use fate_server_activity::{Link, LinkEvent, Snapshot};
    struct Script(Vec<(u32, LinkEvent)>, u32);
    impl Link for Script {
        fn receive(&mut self, out: &mut Vec<LinkEvent>) {
            let now = self.1;
            out.extend(self.0.iter().filter(|e| e.0 == now).map(|e| e.1.clone()));
            self.1 += 1;
        }
        fn reply(&mut self, _: ConnId, _: Reply) {}
        fn send(&mut self, _: &std::sync::Arc<Snapshot>) {}
    }
    let mut def = activity::find("activity.net_duel").expect("the duel");
    def.reconnect_s = 0.1;
    let mut server = ActivityServer::with_rules(&def, rules_for(&def), 1).expect("activity");
    let first = Pass {
        vehicle: Some(1),
        brought: Some(garage_vehicle(1, SEDAN, &[]).into()),
        ..Pass::local(1)
    };
    let join = |n, pass| LinkEvent::Join {
        conn: ConnId(n),
        pass,
    };
    let mut link = Script(
        vec![
            (0, join(1, first)),
            (10, LinkEvent::Lost(ConnId(1))),
            (30, join(2, Pass::local(2))),
        ],
        0,
    );
    let mut class_at = |ticks| {
        while server.next_tick() < ticks {
            server.tick(&mut link);
        }
        driven(&server.host().app.world, 0).0
    };
    assert_eq!(class_at(5), SEDAN);
    assert_eq!(class_at(35), PICKUP);
}

/// After the start (FATE-60): a late joiner drives the vehicle they
/// brought, the next player of that slot gets the scene's back, and the
/// replay of the match, with its loadouts mid-match, verifies.
#[test]
fn a_late_joiner_drives_their_own_vehicle() {
    use bevy_ecs::world::World;
    use fate_server_activity::link::{ConnId, Reply};
    use fate_server_activity::{Link, LinkEvent, Snapshot};
    struct Script(Vec<(u32, LinkEvent)>, u32);
    impl Link for Script {
        fn receive(&mut self, out: &mut Vec<LinkEvent>) {
            let now = self.1;
            out.extend(self.0.iter().filter(|e| e.0 == now).map(|e| e.1.clone()));
            self.1 += 1;
        }
        fn reply(&mut self, _: ConnId, _: Reply) {}
        fn send(&mut self, _: &std::sync::Arc<Snapshot>) {}
    }
    let mut def = activity::find("activity.net_duel").expect("the duel");
    def.reconnect_s = 0.1;
    def.countdown_s = 0.5;
    def.duration_s = Some(12.0);
    def.results_s = 0.5;
    assert!(def.late_join);
    let mut server = ActivityServer::with_rules(&def, rules_for(&def), 1).expect("activity");
    server.record_match(9, &def.id, 0);
    // The duel's own vehicles have no guns, so only their class is read.
    let class_of = |world: &World, slot: usize| {
        let v = fate_game::match_vehicle::vehicle_of(world, slot).expect("a vehicle");
        let e = world.resource::<fate_game::vehicle::Vehicles>().0[v].entity;
        let class = world.get::<fate_game::vehicle::Vehicle>(e).expect("its id");
        class.id.clone()
    };
    let scene = class_of(&server.host().app.world, 1);
    let join = |n, pass| LinkEvent::Join {
        conn: ConnId(n),
        pass,
    };
    let late = Pass {
        vehicle: Some(21),
        brought: Some(garage_vehicle(21, POLICE, &[(HOOD, MG)]).into()),
        ..Pass::local(3)
    };
    let mut link = Script(
        vec![
            (0, join(1, Pass::local(1))),
            (0, join(2, Pass::local(2))),
            (200, LinkEvent::Lost(ConnId(2))),
            (300, join(3, late)),
            (420, LinkEvent::Lost(ConnId(3))),
            (520, join(4, Pass::local(4))),
        ],
        0,
    );
    fn at<'a>(server: &'a mut ActivityServer, link: &mut impl Link, ticks: u32) -> &'a World {
        while server.next_tick() < ticks {
            server.tick(link);
        }
        assert!(server.phase().playing(), "still playing at {ticks}");
        &server.host().app.world
    }
    assert_eq!(class_of(at(&mut server, &mut link, 250), 1), scene);
    let (class, weapons, health) = driven(at(&mut server, &mut link, 360), 1);
    assert_eq!(
        (class.as_str(), weapons),
        (POLICE, gun(MG)),
        "the late joiner's own"
    );
    assert!(
        (health - 0.8).abs() < 0.01,
        "worn as in the garage: {health}"
    );
    let world = at(&mut server, &mut link, 560);
    assert_eq!(
        class_of(world, 1),
        scene,
        "the next player does not inherit it"
    );
    while !server.closed() {
        server.tick(&mut link);
    }

    let bytes = server.finish().0.to_bytes().expect("encodes");
    let replay = Replay::from_bytes(&bytes).expect("decodes");
    let ticks_built: Vec<u32> = replay.loadouts.iter().map(|l| l.0).collect();
    assert_eq!(
        ticks_built.len(),
        2,
        "the late joiner's, then the scene's back"
    );
    assert!(ticks_built.iter().all(|&t| t > 0), "{ticks_built:?}");
    let checkpoints = replay.match_log.as_ref().map_or(0, |l| l.checkpoints.len());
    let ticks = replay.ticks();
    assert_eq!(
        verify(replay, &mut |_, _| {}).expect("runs"),
        Verdict::Clean { checkpoints, ticks }
    );
}

struct Client {
    link: NativeClient,
    net: NetPlay,
    host: SimHost,
    start: Instant,
    notices: Vec<String>,
}

impl Client {
    fn frame(&mut self) {
        let now = self.start.elapsed().as_micros() as u64;
        for i in self.link.poll() {
            match i {
                Incoming::Datagram(d) => self.net.on_datagram(&mut self.host.app, &d, now),
                Incoming::Event(e) => self.net.on_event(&mut self.host.app, &e),
                Incoming::Closed(why) => panic!("closed: {why}"),
            }
        }
        assert_eq!(self.net.kicked(), None);
        self.notices.extend(self.net.take_notices());
        let input = InputFrame {
            throttle: 60,
            ..Default::default()
        };
        for d in self.net.frame(&mut self.host.app, now, 1.0 / 60.0, input) {
            self.link.send_datagram(&d);
        }
    }
}

/// Three real clients over WebTransport with signed tokens. The second joins
/// after the first is in, so the first swaps a vehicle in a live world. The
/// third joins once the match runs: it takes the server's world, swapped
/// vehicles and all, and drives its own vehicle too.
#[test]
fn native_clients_see_each_other_in_their_own_vehicles() {
    let key = SigningKey::from_bytes(&[9; 32]);
    let def = activity::ActivityDef {
        min_players: 2,
        join_wait_s: 60.0,
        countdown_s: 0.5,
        ..activity::find("activity.net_trio").expect("the trio")
    };
    let mut server = ActivityServer::with_rules(&def, rules_for(&def), 1).expect("activity");
    server.expect_players(2);
    let local = "127.0.0.1:0".parse().expect("an address");
    let mut link = NetLink::listen(local, None, None).expect("listens");
    link.activity.clone_from(&def.id);
    link.seed = 1;
    link.set_door(Door::new(5, &key.verifying_key().to_bytes(), false).expect("a key"));
    let port = link.transport().wt_addr().port();
    let hash = link.transport().cert_hash();

    let brings = [
        garage_vehicle(11, SEDAN, &[(HOOD, MG)]),
        garage_vehicle(12, POLICE, &[]),
        garage_vehicle(13, SEDAN, &[]),
    ];
    let start = Instant::now();
    let mut clients: Vec<Client> = Vec::new();
    let step = |server: &mut ActivityServer, link: &mut NetLink, clients: &mut Vec<Client>| {
        server.tick(link);
        clients.iter_mut().for_each(Client::frame);
        std::thread::sleep(Duration::from_millis(4));
        assert!(start.elapsed() < Duration::from_secs(150), "stuck");
    };
    for b in brings {
        let token = JoinToken {
            match_id: 5,
            account: b.vehicle.id,
            vehicle: b.vehicle.id,
            team: 0,
            exp_ms: u64::MAX,
            brought: Some(b),
        };
        let auth = ServerAuth {
            server_id: 3,
            signature: key.sign(&signing::join_token(&token)).to_bytes().to_vec(),
        };
        let link_c = NativeClient::connect(ClientOptions {
            wt_url: Some(format!("https://127.0.0.1:{port}{PLAY_PATH}")),
            cert_hashes: vec![hash],
            ws_url: None,
            wt_timeout: WT_TIMEOUT,
            join: NetPlay::join(&wire::encode(&SignedToken { token, auth })),
        })
        .expect("connects");
        clients.push(Client {
            link: link_c,
            net: NetPlay::new(3, HOLD),
            host: SimHost::new(&def.scenario, 1).expect("scene"),
            start: Instant::now(),
            notices: Vec::new(),
        });
        while clients.last().expect("it").net.own_entity().is_none() {
            step(&mut server, &mut link, &mut clients);
        }
        // The third comes a while after the start.
        while clients.len() == 2 && clients.iter().any(|c| c.net.overlay().tick < 180) {
            step(&mut server, &mut link, &mut clients);
        }
    }
    let end = server.next_tick() + 180;
    while clients.iter().any(|c| c.net.overlay().tick < end) {
        step(&mut server, &mut link, &mut clients);
    }
    assert!(clients[2].net.world_loaded().is_some());

    let want = [(SEDAN, gun(MG)), (POLICE, vec![]), (SEDAN, vec![])];
    let worlds =
        std::iter::once(&server.host().app.world).chain(clients.iter().map(|c| &c.host.app.world));
    for (w, world) in worlds.enumerate() {
        for (slot, (class, weapons)) in want.iter().enumerate() {
            let (c, g, health) = driven(world, slot);
            assert_eq!(
                (c.as_str(), &g),
                (*class, weapons),
                "world {w}, slot {slot}"
            );
            assert!(
                (health - 0.8).abs() < 0.05,
                "world {w}, slot {slot}: {health}"
            );
        }
    }
    for (slot, c) in clients.iter().enumerate() {
        let o = c.net.overlay();
        eprintln!("{}", o.lines());
        assert_eq!(o.slot, Some(slot as u8));
        assert_eq!(o.remotes, 2);
        assert!(
            o.last_error_m < 0.5,
            "slot {slot} predicts its own vehicle: off by {} m",
            o.last_error_m
        );
    }
    assert!(
        clients.iter().all(|c| c.notices.is_empty()),
        "{:?}",
        clients.iter().map(|c| &c.notices).collect::<Vec<_>>()
    );
    let lost: Vec<_> = server.standings().iter().map(|s| s.vehicle).collect();
    assert_eq!(lost, [Some(11), Some(12), Some(13)]);
}

/// On the web the token travels in the page's URL as hex, and hosts refuse
/// URLs over 16 KB.
#[test]
fn a_token_with_a_big_vehicle_fits_in_a_url() {
    for class in ["vehicle.city_bus", "vehicle.semi_tractor", PICKUP] {
        let token = JoinToken {
            match_id: u64::MAX,
            account: u64::MAX,
            vehicle: u64::MAX,
            team: 1,
            exp_ms: u64::MAX,
            brought: Some(garage_vehicle(u64::MAX / 2000, class, &[(HOOD, MG)])),
        };
        let auth = ServerAuth {
            server_id: 3,
            signature: vec![0; 64],
        };
        let bytes = wire::encode(&SignedToken { token, auth }).len();
        eprintln!("{class}: {bytes} B");
        assert!(bytes * 2 < 8 * 1024, "{class}: {bytes} B");
    }
}

/// A new account's own pickup plays anywhere: it comes with a gun. The
/// loaner plays where no weapon is asked for.
#[test]
fn a_new_accounts_vehicles_may_play() {
    use fate_game::garage::store::Keys;
    use fate_game::match_vehicle::loadout_for;
    use fate_meta::{Credential, MetaStore};
    let dir = std::env::temp_dir().join(format!("fate-own-vehicle-{}", std::process::id()));
    let dev = fate_tools::dev_match::DevMatch::new(&dir).expect("the dev store");
    let s = pollster::block_on(dev.store.sign_in(Credential::Dev {
        subject: "ada".into(),
        display_name: "Ada".into(),
    }))
    .expect("signs in");
    let vehicle = pollster::block_on(dev.store.garage(&s)).expect("garage")[0].clone();
    let inv = pollster::block_on(dev.store.inventory(&s)).expect("items");
    let fitted = |i: &fate_meta::ItemView| vehicle.fitted.iter().any(|f| f.1 == i.id);
    let mut b = BroughtVehicle {
        items: inv.items.iter().filter(|i| fitted(i)).cloned().collect(),
        vehicle: vehicle.clone(),
    };
    let l = loadout_for(Keys::solo(), &b, false).expect("the starter plays");
    assert_eq!(l.vehicle, PICKUP);
    assert!((l.fitted["ANCHOR_wheel_fl"].health - 0.45).abs() < 1e-3);
    // It comes with a gun (FATE-62), so it plays where one is asked for.
    let armed = loadout_for(Keys::solo(), &b, true).expect("the starter is armed");
    let gun = &armed.fitted["ANCHOR_mount_hood"];
    assert_eq!(gun.archetype, "weapon.mg_light_rapid");
    assert!((gun.health - 1.0).abs() < 1e-3, "a new gun");

    b.vehicle.loaner = true;
    b.vehicle.fitted.clear();
    b.items.clear();
    assert!(loadout_for(Keys::solo(), &b, false).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}
