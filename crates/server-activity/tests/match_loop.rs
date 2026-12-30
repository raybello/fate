//! The MVP's match loop end to end on the memory store (FATE-60, FATE-61):
//! two headless players queue for `activity.net_duel` with a garage vehicle,
//! the orchestrator starts a real `fate-server-activity` and hands out
//! tokens, both join over WebTransport and play the 45 s duel, the server
//! signs its match report, and each player reads their result and sees
//! their drops arrive in `my_items`.

use std::time::{Duration, Instant};

use fate_meta::{ActivityId, Credential, MetaStore};
use fate_net::lobby::{Action, LobbyBackend, MatchFlow, Stage, StoreBackend};
use fate_tools::dev_match::{DevMatch, Seat, now_ms, orchestrator_key, rival_input};
use fate_tools::orchestrator::{Orchestrator, Tuning};
use pollster::block_on;

const DUEL: &str = "activity.net_duel";

struct Player {
    name: String,
    flow: MatchFlow,
    backend: StoreBackend<std::sync::Arc<fate_meta_memory::MemoryStore>>,
    seat: Option<Seat>,
    /// Stages seen, in order, without repeats.
    seen: Vec<&'static str>,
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
        vec![def.clone()],
        vec![dev.machine(
            env!("CARGO_BIN_EXE_fate-server-activity").into(),
            "127.0.0.1",
        )],
    );
    let duel = ActivityId::of(DUEL);
    let mut players: Vec<Player> = ["Ada", "Bo"]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let session = block_on(store.sign_in(Credential::Dev {
                subject: name.to_string(),
                display_name: name.to_string(),
            }))
            .expect("signs in");
            let mut backend = StoreBackend {
                store: store.clone(),
                session,
            };
            let car = backend.garage().expect("garage")[0].id;
            let mut flow = MatchFlow::new(u128::from(now_ms()) + i as u128);
            flow.queue(&mut backend, duel, car).expect("queues");
            Player {
                name: name.to_string(),
                flow,
                backend,
                seat: None,
                seen: vec!["queued"],
            }
        })
        .collect();

    let start = Instant::now();
    let mut last_poll = 0;
    let mut frames = 0u32;
    loop {
        let now = now_ms();
        if now - last_poll >= 500 {
            last_poll = now;
            block_on(o.poll(now)).expect("polls");
            for (id, r) in dev.deliver() {
                eprintln!("match {id}: report {r:?}");
                r.expect("the store takes the report");
            }
        }
        for p in &mut players {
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
            if let Some(Action::Connect { addr, token, .. }) = p.flow.poll(&mut p.backend, now) {
                p.seat =
                    Some(Seat::join(&addr, &token, dev.cert_hash, &def.scenario).expect("joins"));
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
    assert_eq!(dev.delivered.len(), 1, "one report");
    for p in &players {
        let Stage::Results(r) = p.flow.stage() else {
            unreachable!()
        };
        eprintln!(
            "{}: {:?}; placement {}, role {}, contribution {}, mmr {} -> {}, {} drops ({} arrived)",
            p.name,
            p.seen,
            r.row.line.placement,
            r.row.line.role,
            r.row.line.contribution,
            r.row.mmr_before,
            r.row.mmr_after,
            r.row.receipt.items.len(),
            r.arrived.len()
        );
        assert_eq!(
            p.seen,
            [
                "queued",
                "starting",
                "ready",
                "playing",
                "reporting",
                "results"
            ]
            .iter()
            .filter(|s| p.seen.contains(s))
            .copied()
            .collect::<Vec<_>>(),
            "in order"
        );
        assert!(p.seen.contains(&"playing") && p.seen.contains(&"results"));
        assert_eq!(r.row.activity, duel);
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
        assert!(
            until.elapsed() < Duration::from_secs(30),
            "the match never closed"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
