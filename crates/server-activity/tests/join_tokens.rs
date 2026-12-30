//! Signed join tokens over the real transport (FATE-60): the whole way from
//! the queue to a match and back, and who the door turns away.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fate_core::InputFrame;
use fate_game::activity::{self, ActivityDef};
use fate_game::sim_host::SimHost;
use fate_meta::conformance::{FixtureRoller, catalog};
use fate_meta::{
    ActivityId, Credential, JoinToken, MetaRules, MetaStore, ServerRole, ServerVerifier, Session,
    SignedToken, TicketStatus, signing, wire,
};
use fate_meta_memory::{MemoryConfig, MemoryStore, SystemClock};
use fate_meta_spacetime::ServerKey;
use fate_net::events::{Event, KickReason};
use fate_net::netplay::NetPlay;
use fate_server_activity::ActivityServer;
use fate_server_activity::door::Door;
use fate_server_activity::netlink::NetLink;
use fate_server_activity::rules::WreckRules;
use fate_server_activity::server::HOLD;
use fate_tools::orchestrator::{Orchestrator, ThisMachine, Tuning};
use fate_transport::native::{ClientOptions, NativeClient, PLAY_PATH, dev_identity};
use fate_transport::{Incoming, Transport, TransportKind};
use pollster::block_on;

const DUEL: &str = "activity.net_duel";
const PLAY_TICKS: u32 = 600;

/// The real signatures, for one registered orchestrator.
struct Only(ServerKey);

impl ServerVerifier for Only {
    fn verify(&self, id: u32, role: ServerRole, msg: &[u8], sig: &[u8]) -> bool {
        // ed25519 signs deterministically, so signing again checks it.
        id == self.0.server_id && role == self.0.role && self.0.sign(msg).signature == sig
    }
}

fn key(secret: u8) -> ServerKey {
    ServerKey::from_secret(3, ServerRole::Orchestrator, [secret; 32])
}

fn now_ms() -> u64 {
    let d = SystemTime::now().duration_since(UNIX_EPOCH);
    d.expect("after 1970").as_millis() as u64
}

fn connect(port: u16, cert: [u8; 32], token: &[u8]) -> NativeClient {
    let c = NativeClient::connect(ClientOptions {
        wt_url: Some(format!("https://127.0.0.1:{port}{PLAY_PATH}")),
        cert_hashes: vec![cert],
        ws_url: None,
        // No fallback here, so a busy machine gets more than the usual 3 s.
        wt_timeout: Duration::from_secs(20),
        join: NetPlay::join(token),
    })
    .expect("connects");
    assert_eq!(c.kind(), TransportKind::WebTransport);
    c
}

/// A headless client: its link, its half of the match and its world.
struct Player {
    link: Option<NativeClient>,
    net: NetPlay,
    host: SimHost,
    start: Instant,
    last: Instant,
}

impl Player {
    fn new(link: NativeClient, def: &ActivityDef) -> Self {
        let host = SimHost::new(&def.scenario, 1).expect("scene");
        let now = Instant::now();
        Self {
            link: Some(link),
            net: NetPlay::new(usize::from(host.players()), HOLD),
            host,
            start: now,
            last: now,
        }
    }

    /// One frame of driving in a curve.
    fn frame(&mut self) {
        let Some(link) = &mut self.link else { return };
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().max(1e-4);
        self.last = now;
        let now_us = (now - self.start).as_micros() as u64;
        for i in link.poll() {
            match i {
                Incoming::Datagram(d) => self.net.on_datagram(&mut self.host.app, &d, now_us),
                Incoming::Event(e) => self.net.on_event(&mut self.host.app, &e),
                Incoming::Closed(why) => panic!("closed: {why}, {:?}", self.net.kicked()),
            }
        }
        let live = InputFrame {
            throttle: 100,
            steer: 30,
            ..Default::default()
        };
        for d in self.net.frame(&mut self.host.app, now_us, dt, live) {
            link.send_datagram(&d);
        }
    }

    fn played(&self) -> u32 {
        let from = self.net.playing_from().unwrap_or(u32::MAX);
        self.host.app.tick().0.saturating_sub(from)
    }
}

/// Runs `step` every few milliseconds until it says it is done.
fn until(what: &str, limit_s: u64, mut step: impl FnMut() -> bool) {
    let start = Instant::now();
    while !step() {
        assert!(start.elapsed().as_secs() < limit_s, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(4));
    }
}

#[test]
fn queued_players_join_with_tokens_play_and_get_their_vehicles_back() {
    let store = MemoryStore::new(MemoryConfig {
        rules: Arc::new(MetaRules::load(&MetaRules::repo_data_dir()).expect("rules")),
        catalog: Arc::new(catalog()),
        roller: Arc::new(FixtureRoller),
        verifier: Arc::new(Only(key(9))),
        clock: Arc::new(SystemClock),
        seed: 1,
        allow_sandbox: false,
    });
    let dir = std::env::temp_dir().join(format!("fate-join-tokens-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let (cert, cert_key) = (dir.join("cert.pem"), dir.join("key.pem"));
    let identity = dev_identity();
    let leaf = &identity.certificate_chain().as_slice()[0];
    std::fs::write(&cert, leaf.to_pem()).expect("writes");
    std::fs::write(&cert_key, identity.private_key().to_secret_pem()).expect("writes");
    let hash = *leaf.hash().as_ref();

    let machine = ThisMachine {
        binary: env!("CARGO_BIN_EXE_fate-server-activity").into(),
        host: "127.0.0.1".into(),
        tls: Some((cert, cert_key)),
        // No report key here: the servers send no match report.
        server_id: 4,
        report: None,
    };
    let def = activity::find(DUEL).expect("activity");
    let tuning = Tuning::load().expect("tuning");
    let mut o = Orchestrator::new(&store, key(9), tuning, vec![def.clone()], vec![machine]);

    let duel = ActivityId::of(DUEL);
    let queued: Vec<(Session, _)> = (1..=2u128)
        .map(|n| {
            let who = Credential::Dev {
                subject: format!("player{n}"),
                display_name: format!("Player {n}"),
            };
            let s = block_on(store.sign_in(who)).expect("signs in");
            let car = block_on(store.garage(&s)).expect("garage")[0].id;
            block_on(store.enqueue(n, &s, duel, car)).expect("queues");
            (s, car)
        })
        .collect();

    // The orchestrator starts a server and hands out the tokens.
    let ticket = |s: &Session| block_on(store.ticket(s)).expect("ticket");
    until("a server", 30, || {
        block_on(o.poll(now_ms())).expect("polls");
        queued
            .iter()
            .all(|(s, _)| matches!(ticket(s), TicketStatus::Ready { .. }))
    });
    assert_eq!(o.running(), 1);
    let mut players: Vec<Player> = queued
        .iter()
        .map(|(s, _)| {
            let TicketStatus::Ready { addr, token, .. } = ticket(s) else {
                panic!("{:?}", ticket(s));
            };
            let port = addr.rsplit(':').next().and_then(|p| p.parse().ok());
            Player::new(connect(port.expect("a port"), hash, &token), &def)
        })
        .collect();

    until("600 ticks of play", 180, || {
        players.iter_mut().for_each(Player::frame);
        players.iter().all(|p| p.played() >= PLAY_TICKS)
    });
    let mut slots = Vec::new();
    for p in &players {
        let seen = p.net.overlay();
        eprintln!("{}", seen.lines());
        assert!(seen.snapshots > 250, "{} snapshots", seen.snapshots);
        // A snapshot that beats JoinAccepted makes the client count its own
        // vehicle too.
        assert!(seen.remotes >= 1);
        slots.push(seen.slot);
    }
    slots.sort_unstable();
    assert_eq!(slots, [Some(0), Some(1)]);
    block_on(o.poll(now_ms())).expect("polls");
    let (s, car) = &queued[0];
    assert!(
        block_on(store.enqueue(10, s, duel, *car)).is_err(),
        "locked while the match runs"
    );

    // Both leave, the match closes, and the vehicles are theirs again.
    for p in &mut players {
        if let Some(link) = p.link.take() {
            link.close();
        }
    }
    until("the match to close", 30, || {
        block_on(o.poll(now_ms())).expect("polls");
        o.running() == 0
    });
    for (n, (s, car)) in (20..).zip(&queued) {
        assert_eq!(ticket(s), TicketStatus::None);
        block_on(store.enqueue(n, s, duel, *car)).expect("free to queue again");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn token(signer: &ServerKey, match_id: u64, account: u64, exp_ms: u64) -> Vec<u8> {
    let token = JoinToken {
        match_id,
        account,
        vehicle: 1,
        team: 0,
        exp_ms,
    };
    let auth = signer.sign(&signing::join_token(&token));
    wire::encode(&SignedToken { token, auth })
}

/// The client's reliable events until its link closes.
fn events_until_closed(c: &mut NativeClient, mut tick: impl FnMut()) -> Vec<Event> {
    let mut got = Vec::new();
    until("the link to close", 10, || {
        tick();
        let mut closed = false;
        for i in c.poll() {
            match i {
                Incoming::Event(e) => got.push(e),
                Incoming::Closed(_) => closed = true,
                Incoming::Datagram(_) => {}
            }
        }
        closed
    });
    got
}

#[test]
fn the_door_says_why_and_the_end_of_a_match_reaches_the_client() {
    let def = ActivityDef {
        min_players: 1,
        join_wait_s: 60.0,
        countdown_s: 0.5,
        duration_s: Some(0.5),
        results_s: 0.5,
        ..ActivityDef::free_run("test.lagcomp.strafe")
    };
    let rules = Box::new(WreckRules::new(def.score));
    let mut server = ActivityServer::with_rules(&def, rules, 1).expect("activity");
    server.expect_players(1);
    let local = "127.0.0.1:0".parse().expect("an address");
    let mut link = NetLink::listen(local, None, None).expect("listens");
    link.set_door(Door::new(5, &key(9).public(), false).expect("a key"));
    let (port, hash) = (
        link.transport().wt_addr().port(),
        link.transport().cert_hash(),
    );

    let later = now_ms() + 60_000;
    let bad = [
        b"player-1".to_vec(),
        token(&key(8), 5, 42, later),
        token(&key(9), 6, 42, later),
        token(&key(9), 5, 42, now_ms() - 1),
    ];
    for t in &bad {
        let mut c = connect(port, hash, t);
        let got = events_until_closed(&mut c, || server.tick(&mut link));
        let reason = KickReason::BadToken;
        assert_eq!(got, [Event::Kick { reason }]);
    }
    assert_eq!(server.sessions().occupied(), 0);

    let mut c = connect(port, hash, &token(&key(9), 5, 42, later));
    // A second Join on the same connection takes no second slot.
    c.send_reliable(&NetPlay::join(&token(&key(9), 5, 43, later)));
    let mut link = Some(link);
    let mut most = 0;
    let got = events_until_closed(&mut c, || {
        if let Some(l) = &mut link {
            server.tick(l);
            most = most.max(server.sessions().occupied());
        }
        if server.closed()
            && let Some(l) = link.take()
        {
            l.close("match over");
        }
    });
    assert_eq!(most, 1);
    assert!(matches!(got[0], Event::JoinAccepted { player_id: 0, .. }));
    let spans: Vec<_> = got[1..]
        .iter()
        .map(|e| match e {
            Event::MatchPhase {
                playing_from,
                playing_until,
            } => (*playing_from, *playing_until),
            other => panic!("{other:?}"),
        })
        .collect();
    let (from, _) = spans[0];
    assert_eq!(spans, [(from, None), (from, Some(from + 30))]);
}
