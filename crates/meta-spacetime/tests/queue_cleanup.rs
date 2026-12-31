//! FATE-60: a queued ticket leaves the queue when the connection that
//! queued it closes, or five minutes after it was queued, on a real
//! SpacetimeDB with the conformance build (`tools/dev/spacetime.sh up`,
//! then `test`). Without `FATE_SPACETIME_URL` they skip.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fate_meta::lobby::LobbyBackend;
use fate_meta::{ActivityId, TicketStatus};
use fate_meta_spacetime::SpacetimeStore;
use fate_meta_spacetime::lobby::SpacetimeLobby;

fn server() -> Option<(String, String)> {
    let url = std::env::var("FATE_SPACETIME_URL").ok()?;
    let db = std::env::var("FATE_SPACETIME_DB").unwrap_or_else(|_| "fate-meta-test".into());
    Some((url, db))
}

fn nonce() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos()
}

/// Polls `f` for up to ten seconds.
fn until(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ready(url: &str, db: &str, token: Option<String>, name: &str) -> SpacetimeLobby {
    let mut lobby = SpacetimeLobby::connect(url, db, token, name, |_| {}).expect("connects");
    until("signed in with the views", || {
        lobby.update();
        assert_eq!(lobby.lost(), None, "lobby lost");
        lobby.connection_status().is_none()
    });
    lobby
}

fn queued(lobby: &mut SpacetimeLobby) -> bool {
    lobby.update();
    matches!(lobby.ticket(), Ok(TicketStatus::Queued { .. }))
}

/// Signs in a new player and queues their starter vehicle.
fn queue_one(url: &str, db: &str, name: &str) -> SpacetimeLobby {
    let mut lobby = ready(url, db, None, name);
    let car = lobby.garage().expect("garage")[0].id;
    lobby
        .enqueue(nonce(), ActivityId::of("activity.test"), car)
        .expect("enqueue");
    until("queued", || queued(&mut lobby));
    until("token", || lobby.token().is_some());
    lobby
}

#[test]
fn closing_the_queueing_connection_leaves_the_queue() {
    let Some((url, db)) = server() else {
        eprintln!("skipped: set FATE_SPACETIME_URL");
        return;
    };
    let n = nonce();
    let first = queue_one(&url, &db, &format!("leaver {n}"));
    let token = first.token();

    // Another socket of the same player closing leaves the ticket alone.
    let other = ready(&url, &db, token.clone(), "leaver");
    other.disconnect();
    std::thread::sleep(Duration::from_millis(500));
    let mut watch = ready(&url, &db, token.clone(), "leaver");
    assert!(queued(&mut watch), "an unrelated socket cleared the ticket");

    first.disconnect();
    until("the ticket left with its connection", || {
        watch.update();
        watch.ticket() == Ok(TicketStatus::None)
    });
    // A fresh sign-in reads the account as it is now.
    let after = ready(&url, &db, token, "leaver");
    assert_eq!(
        after.account().and_then(|a| a.selected),
        None,
        "the run lock stayed"
    );
}

#[test]
fn a_ticket_expires_after_five_minutes() {
    let Some((url, db)) = server() else {
        eprintln!("skipped: set FATE_SPACETIME_URL");
        return;
    };
    let owner = SpacetimeStore::new(&url, &db).with_service_token(
        std::env::var("FATE_SPACETIME_OWNER_TOKEN")
            .expect("FATE_SPACETIME_OWNER_TOKEN (run through tools/dev/spacetime.sh test)"),
    );
    let mut lobby = queue_one(&url, &db, &format!("waiter {}", nonce()));
    pollster::block_on(owner.dev_advance_clock(4 * 60)).expect("dev clock");
    std::thread::sleep(Duration::from_millis(500));
    assert!(queued(&mut lobby), "expired before five minutes");
    pollster::block_on(owner.dev_advance_clock(61)).expect("dev clock");
    until("the ticket expired", || {
        lobby.update();
        lobby.ticket() == Ok(TicketStatus::None)
    });
}
