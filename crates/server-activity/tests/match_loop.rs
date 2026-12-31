//! The MVP's match loop end to end (FATE-60, FATE-61): two headless players
//! queue for `activity.net_duel` with a garage vehicle, the orchestrator
//! starts a real `fate-server-activity` and hands out tokens, both join over
//! WebTransport and play the 45 s duel, the server signs its match report,
//! and each player reads their result and sees their drops arrive in
//! `my_items`. Then one of them salvages a worn tyre, repairs another with
//! it and queues again: the Phase 3 gate's whole session.
//!
//! Twice: on the memory store (the dev host delivers the spooled report),
//! and on a local SpacetimeDB when `FATE_SPACETIME_URL` is set
//! (`tools/dev/spacetime.sh match-loop`), where the server delivers its own
//! report and the players' lobby is the SpacetimeDB client with pushed
//! `my_ticket` and `my_items`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fate_meta::{ActivityId, Credential, ItemId, MetaStore, Session, TicketStatus};
use fate_net::lobby::{Action, LobbyBackend, MatchFlow, Stage, StoreBackend};
use fate_tools::dev_match::{DevFiles, DevMatch, Seat, now_ms, orchestrator_key, rival_input};
use fate_tools::orchestrator::{Machine, Orchestrator, Tuning};
use pollster::block_on;

const DUEL: &str = "activity.net_duel";

struct Player {
    name: String,
    flow: MatchFlow,
    backend: Box<dyn LobbyBackend>,
    seat: Option<Seat>,
    /// Stages seen, in order, without repeats.
    seen: Vec<&'static str>,
}

impl Player {
    fn queue(name: &str, mut backend: Box<dyn LobbyBackend>, nonce: u128) -> Self {
        // A backend with subscriptions fills its garage once it is in.
        let start = Instant::now();
        let car = loop {
            let _ = backend.update();
            // An error until the store has signed the player in.
            if let Ok(g) = backend.garage()
                && let Some(v) = g.first()
            {
                break v.id;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "no garage");
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut flow = MatchFlow::new(nonce);
        flow.queue(&mut *backend, ActivityId::of(DUEL), car)
            .expect("queues");
        Self {
            name: name.into(),
            flow,
            backend,
            seat: None,
            seen: vec!["queued"],
        }
    }
}

fn stage_name(s: &Stage) -> &'static str {
    match s {
        Stage::Idle => "idle",
        Stage::Queued { .. } => "queued",
        Stage::Starting { .. } => "starting",
        Stage::Ready { .. } => "ready",
        Stage::Playing { .. } => "playing",
        Stage::Reporting { .. } => "reporting",
        Stage::Results(_) => "results",
        Stage::Failed(_) => "failed",
    }
}

/// Plays the loop until every player has their results and drops, then
/// until the match closes. `deliver` runs with each orchestrator poll.
fn play<M: Machine>(
    o: &mut Orchestrator<'_, M>,
    players: &mut [Player],
    cert_hash: [u8; 32],
    mut deliver: impl FnMut(),
) {
    let def = fate_game::activity::find(DUEL).expect("activity");
    let start = Instant::now();
    let mut last_poll = 0;
    let mut frames = 0u32;
    loop {
        let now = now_ms();
        if now - last_poll >= 500 {
            last_poll = now;
            block_on(o.poll(now)).expect("polls");
            deliver();
        }
        for p in players.iter_mut() {
            if let Some(seat) = &mut p.seat
                && !seat.frame(rival_input())
            {
                let o = seat.net.overlay();
                eprintln!(
                    "{}: slot {:?}, {} snapshots, {} corrections, {} hits confirmed",
                    p.name, o.slot, o.snapshots, o.corrections, o.hits_confirmed
                );
                assert!(o.snapshots > 500, "{} snapshots", o.snapshots);
                p.seat = None;
                p.flow.match_over(now);
            }
            if let Some(Action::Connect { addr, token, .. }) = p.flow.poll(&mut *p.backend, now) {
                p.seat = Some(Seat::join(&addr, &token, cert_hash, &def.scenario).expect("joins"));
                p.flow.playing();
            }
            let name = stage_name(p.flow.stage());
            if p.seen.last() != Some(&name) {
                p.seen.push(name);
            }
            assert!(
                !matches!(p.flow.stage(), Stage::Failed(_)),
                "{}: {:?}",
                p.name,
                p.flow.stage()
            );
        }
        let done = players.iter().all(|p| match p.flow.stage() {
            Stage::Results(r) => r.all_arrived(),
            _ => false,
        });
        if done {
            break;
        }
        frames += 1;
        assert!(
            start.elapsed() < Duration::from_secs(240),
            "stuck: {:?}",
            players
                .iter()
                .map(|p| p.flow.stage().clone())
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(4));
    }
    eprintln!("{frames} frames, {:.0} s", start.elapsed().as_secs_f32());
    for p in players.iter() {
        let Stage::Results(r) = p.flow.stage() else {
            unreachable!()
        };
        eprintln!(
            "{}: {:?}; placement {}, role {}, contribution {}, mmr {} -> {}, {} item drops ({} arrived), {} materials",
            p.name,
            p.seen,
            r.row.line.placement,
            r.row.line.role,
            r.row.line.contribution,
            r.row.mmr_before,
            r.row.mmr_after,
            r.row.receipt.items.len(),
            r.arrived.len(),
            r.row.receipt.materials.len()
        );
        let order = [
            "queued",
            "starting",
            "ready",
            "playing",
            "reporting",
            "results",
        ];
        let expected: Vec<&str> = order
            .iter()
            .filter(|s| p.seen.contains(s))
            .copied()
            .collect();
        assert_eq!(p.seen, expected, "in order");
        assert!(p.seen.contains(&"playing") && p.seen.contains(&"results"));
        assert_eq!(r.row.activity, ActivityId::of(DUEL));
        assert!(r.row.line.completed, "played to the end");
        // The table's base drop: an item or materials.
        let got = r.row.receipt.items.len() + r.row.receipt.materials.len();
        assert!(got > 0, "at least the base drop");
        assert!(r.all_arrived());
    }
    // The match closes and the vehicles are free again.
    let until = Instant::now();
    while o.running() > 0 {
        block_on(o.poll(now_ms())).expect("polls");
        deliver();
        assert!(
            until.elapsed() < Duration::from_secs(30),
            "the match never closed"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The session after the drops: `p` salvages one of their pickup's worn
/// tyres, repairs another with the rubber, and queues again.
fn repair_and_queue_again(store: &dyn MetaStore, s: &Session, p: &mut Player) {
    let req = |n: u128| u128::from(now_ms()) << 32 | n;
    let car = block_on(store.garage(s)).expect("garage").remove(0);
    let condition = |id: ItemId| {
        let inv = block_on(store.inventory(s)).expect("inventory");
        inv.items.iter().find(|i| i.id == id).map(|i| i.condition)
    };
    let worn: Vec<ItemId> = car
        .fitted
        .iter()
        .map(|f| f.1)
        .filter(|&id| condition(id).is_some_and(|c| c < 1000))
        .collect();
    assert!(worn.len() >= 2, "the starter tyres are worn");
    let grams = block_on(store.salvage_item(req(1), s, worn[0])).expect("salvages");
    assert!(!grams.is_empty());
    let before = condition(worn[1]);
    block_on(store.repair(req(2), s, worn[1])).expect("repairs");
    assert_eq!(condition(worn[1]), Some(1000));

    p.flow.done();
    assert!(matches!(p.flow.stage(), Stage::Idle));
    p.flow
        .queue(&mut *p.backend, ActivityId::of(DUEL), car.id)
        .expect("queues again");
    let start = Instant::now();
    while !matches!(
        block_on(store.ticket(s)).expect("ticket"),
        TicketStatus::Queued { .. }
    ) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "not in the queue"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    eprintln!(
        "{}: salvaged a tyre, repaired another from {before:?} to 1000, queued again",
        p.name
    );
    p.flow.cancel(&mut *p.backend).expect("leaves the queue");
}

#[test]
fn two_players_queue_play_a_duel_and_get_results_and_drops() {
    let dir = std::env::temp_dir().join(format!("fate-match-loop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut dev = DevMatch::new(&dir).expect("the dev store");
    let store = dev.store.clone();
    let def = fate_game::activity::find(DUEL).expect("activity");
    let mut o = Orchestrator::new(
        &*store,
        orchestrator_key(),
        Tuning::load().expect("tuning"),
        vec![def],
        vec![dev.machine(
            env!("CARGO_BIN_EXE_fate-server-activity").into(),
            "127.0.0.1",
        )],
    );
    let mut players: Vec<Player> = ["Ada", "Bo"]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let session = block_on(store.sign_in(Credential::Dev {
                subject: name.to_string(),
                display_name: name.to_string(),
            }))
            .expect("signs in");
            let backend = StoreBackend {
                store: store.clone(),
                session,
            };
            Player::queue(name, Box::new(backend), u128::from(now_ms()) + i as u128)
        })
        .collect();
    let hash = dev.cert_hash;
    let mut delivered = Vec::new();
    play(&mut o, &mut players, hash, || {
        for (id, r) in dev.deliver() {
            eprintln!("match {id}: report {r:?}");
            r.expect("the store takes the report");
            delivered.push(id);
        }
    });
    assert_eq!(delivered.len(), 1, "one report");
    let ada = block_on(store.sign_in(Credential::Dev {
        subject: "Ada".into(),
        display_name: "Ada".into(),
    }))
    .expect("signs in again");
    repair_and_queue_again(&*store, &ada, &mut players[0]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same loop on a local SpacetimeDB (`tools/dev/spacetime.sh up`, then
/// `tools/dev/spacetime.sh match-loop`): the orchestrator and the server's
/// report go to the production build, and each player's lobby is the
/// SpacetimeDB client, its ticket and items pushed. Skips without
/// `FATE_SPACETIME_URL`.
#[test]
fn the_loop_on_spacetimedb() {
    use fate_meta::ServerRole;
    use fate_meta_spacetime::lobby::SpacetimeLobby;
    use fate_meta_spacetime::{ServerKey, SpacetimeStore};
    let Ok(url) = std::env::var("FATE_SPACETIME_URL") else {
        eprintln!("skipped: no FATE_SPACETIME_URL");
        return;
    };
    let db = std::env::var("FATE_SPACETIME_PROD_DB").unwrap_or_else(|_| "fate-meta-prod".into());
    let owner = std::env::var("FATE_SPACETIME_OWNER_TOKEN")
        .expect("FATE_SPACETIME_OWNER_TOKEN (run through tools/dev/spacetime.sh match-loop)");
    let store = Arc::new(SpacetimeStore::new(&url, &db).with_service_token(owner));
    // Fresh keys and server ids per run, so runs against one database
    // never clash.
    let nonce = now_ms();
    let secret = |tag: u8| {
        let mut s = [tag; 32];
        s[..8].copy_from_slice(&nonce.to_le_bytes());
        s
    };
    let id = 2_000_000 + (nonce % 1_000_000) as u32 * 4;
    let activity = ServerKey::from_secret(id + 1, ServerRole::Activity, secret(1));
    let orchestrator = ServerKey::from_secret(id + 3, ServerRole::Orchestrator, secret(3));
    block_on(async {
        store.register_server(&activity).await.expect("register");
        store
            .register_server(&orchestrator)
            .await
            .expect("register");
    });
    let dir = std::env::temp_dir().join(format!("fate-match-loop-stdb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files = DevFiles::new(&dir, secret(1)).expect("files");
    let def = fate_game::activity::find(DUEL).expect("activity");
    let mut o = Orchestrator::new(
        &*store,
        orchestrator,
        Tuning::load().expect("tuning"),
        vec![def],
        vec![files.machine(
            env!("CARGO_BIN_EXE_fate-server-activity").into(),
            "127.0.0.1",
            activity.server_id,
            Some((url.clone(), db.clone())),
        )],
    );
    let tokens = Arc::new(Mutex::new(vec![None; 2]));
    let mut players: Vec<Player> = ["Ada", "Bo"]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let kept = tokens.clone();
            let lobby =
                SpacetimeLobby::connect(&url, &db, None, &format!("{name} {nonce}"), move |t| {
                    kept.lock().unwrap()[i] = Some(t.to_string());
                })
                .expect("connects");
            Player::queue(name, Box::new(lobby), u128::from(nonce) * 4 + i as u128)
        })
        .collect();
    play(&mut o, &mut players, files.cert_hash, || {});
    let token = tokens.lock().unwrap()[0].clone().expect("Ada's token");
    let ada = block_on(store.sign_in(Credential::Token(token))).expect("signs in again");
    repair_and_queue_again(&*store, &ada, &mut players[0]);
    let _ = std::fs::remove_dir_all(&dir);
}
