//! The orchestrator against the memory store, with a machine the test plays
//! by hand (FATE-60).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use fate_game::activity::ActivityDef;
use fate_meta::conformance::{FixtureRoller, catalog};
use fate_meta::{
    ActivityId, Credential, MetaRules, MetaStore, ServerRole, ServerVerifier, Session, SignedToken,
    TicketStatus, signing, wire,
};
use fate_meta_memory::{MemoryConfig, MemoryStore, SystemClock};
use fate_meta_spacetime::ServerKey;
use fate_tools::orchestrator::{Launch, Machine, Orchestrator, Server, Tuning};
use pollster::block_on;

/// The real signatures, for one registered orchestrator.
struct Only(ServerKey);

impl ServerVerifier for Only {
    fn verify(&self, id: u32, role: ServerRole, msg: &[u8], sig: &[u8]) -> bool {
        // ed25519 signs deterministically, so signing again checks it.
        id == self.0.server_id && role == self.0.role && self.0.sign(msg).signature == sig
    }
}

fn key() -> ServerKey {
    ServerKey::from_secret(3, ServerRole::Orchestrator, [9; 32])
}

#[derive(Default)]
struct State {
    launches: Vec<Launch>,
    up: bool,
    exited: bool,
    stopped: usize,
}

struct Fake {
    state: Rc<RefCell<State>>,
    capacity: usize,
}

struct FakeServer(Rc<RefCell<State>>);

impl Machine for Fake {
    type Server = FakeServer;
    fn capacity(&self) -> usize {
        self.capacity
    }
    fn server_id(&self) -> u32 {
        1
    }
    fn start(&mut self, launch: &Launch) -> std::io::Result<FakeServer> {
        self.state.borrow_mut().launches.push(launch.clone());
        Ok(FakeServer(self.state.clone()))
    }
}

impl Server for FakeServer {
    fn addr(&self) -> String {
        "10.0.0.1:7000".into()
    }
    fn is_up(&mut self) -> bool {
        self.0.borrow().up
    }
    fn has_exited(&mut self) -> bool {
        self.0.borrow().exited
    }
    fn stop(&mut self) {
        self.0.borrow_mut().stopped += 1;
    }
}

const BRAWL: &str = "activity.test_brawl";

fn brawl() -> ActivityDef {
    ActivityDef {
        id: BRAWL.into(),
        min_players: 3,
        teams: 2,
        ..ActivityDef::free_run("server.yard30")
    }
}

fn store() -> MemoryStore {
    MemoryStore::new(MemoryConfig {
        rules: Arc::new(MetaRules::load(&MetaRules::repo_data_dir()).expect("rules")),
        catalog: Arc::new(catalog()),
        roller: Arc::new(FixtureRoller),
        verifier: Arc::new(Only(key())),
        clock: Arc::new(SystemClock),
        seed: 1,
        allow_sandbox: false,
    })
}

fn queue(store: &MemoryStore, n: u128) -> Session {
    let who = Credential::Dev {
        subject: format!("player{n}"),
        display_name: format!("Player {n}"),
    };
    let s = block_on(store.sign_in(who)).expect("signs in");
    let car = block_on(store.garage(&s)).expect("garage")[0].id;
    block_on(store.enqueue(n, &s, ActivityId::of(BRAWL), car)).expect("queues");
    s
}

fn orchestrator<'a>(
    store: &'a MemoryStore,
    state: &Rc<RefCell<State>>,
    capacity: usize,
) -> Orchestrator<'a, Fake> {
    let machine = Fake {
        state: state.clone(),
        capacity,
    };
    let tuning = Tuning::load().expect("tuning");
    Orchestrator::new(store, key(), tuning, vec![brawl()], vec![machine])
}

fn ticket(store: &MemoryStore, s: &Session) -> TicketStatus {
    block_on(store.ticket(s)).expect("ticket")
}

#[test]
fn queued_players_get_a_server_and_tokens_and_are_freed_at_the_end() {
    let store = store();
    let state = Rc::new(RefCell::new(State::default()));
    let mut o = orchestrator(&store, &state, 1);
    let mut players = vec![queue(&store, 1), queue(&store, 2)];
    block_on(o.poll(1_000)).expect("polls");
    assert!(state.borrow().launches.is_empty(), "two of three wait");

    players.push(queue(&store, 3));
    block_on(o.poll(2_000)).expect("polls");
    let launch = state.borrow().launches[0].clone();
    assert_eq!((launch.activity.as_str(), launch.players), (BRAWL, 3));
    let match_id = launch.match_id;
    assert_eq!(launch.key, key().public());
    block_on(o.poll(3_000)).expect("polls");
    assert_eq!(
        ticket(&store, &players[0]),
        TicketStatus::Starting { match_id }
    );

    state.borrow_mut().up = true;
    block_on(o.poll(4_000)).expect("polls");
    let mut teams = vec![];
    for p in &players {
        let TicketStatus::Ready { addr, token, .. } = ticket(&store, p) else {
            panic!("{:?}", ticket(&store, p));
        };
        assert_eq!(addr, "10.0.0.1:7000");
        let t: SignedToken = wire::decode(&token).expect("a token");
        assert_eq!(t.auth, key().sign(&signing::join_token(&t.token)));
        assert_eq!((t.token.match_id, t.token.account), (match_id, p.account));
        assert_eq!(t.token.exp_ms, 64_000);
        teams.push(t.token.team);
    }
    assert_eq!(teams, [0, 1, 1]);

    // The only place is taken, so the next three wait for it.
    let next: Vec<_> = (4..7).map(|n| queue(&store, n)).collect();
    block_on(o.poll(5_000)).expect("polls");
    assert_eq!(state.borrow().launches.len(), 1);
    state.borrow_mut().exited = true;
    block_on(o.poll(6_000)).expect("polls");
    assert_eq!(ticket(&store, &players[0]), TicketStatus::None);
    assert_eq!(state.borrow().launches.len(), 2);
    assert!(matches!(
        ticket(&store, &next[0]),
        TicketStatus::Starting { .. }
    ));
}

#[test]
fn a_server_that_never_comes_up_sends_its_players_back() {
    let store = store();
    let state = Rc::new(RefCell::new(State::default()));
    let mut o = orchestrator(&store, &state, 4);
    let first = queue(&store, 1);
    queue(&store, 2);
    queue(&store, 3);
    block_on(o.poll(1_000)).expect("polls");
    block_on(o.poll(21_001)).expect("polls");
    assert_eq!(state.borrow().stopped, 1);
    assert!(matches!(
        ticket(&store, &first),
        TicketStatus::Queued { .. }
    ));
    assert_eq!(state.borrow().launches.len(), 1, "it waits before the next");
    block_on(o.poll(31_001)).expect("polls");
    assert_eq!(state.borrow().launches.len(), 2);
}

#[test]
fn a_restarted_orchestrator_closes_what_it_left_open() {
    let store = store();
    let state = Rc::new(RefCell::new(State::default()));
    let p = [1, 2, 3].map(|n| queue(&store, n));
    let mut o = orchestrator(&store, &state, 4);
    block_on(o.poll(1_000)).expect("polls");
    drop(o);
    let o = orchestrator(&store, &state, 4);
    assert_eq!(block_on(o.recover()), Ok(1));
    assert!(matches!(ticket(&store, &p[0]), TicketStatus::Queued { .. }));
    assert_eq!(block_on(o.recover()), Ok(0));
}
