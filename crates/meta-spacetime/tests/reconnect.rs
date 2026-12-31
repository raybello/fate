//! The desktop lobby when the store goes away (FATE-60): it reports that it
//! is reconnecting instead of panicking, and comes back as the same account
//! with its saved token. A TCP proxy in front of a real SpacetimeDB
//! (`tools/dev/spacetime.sh up`, then `test`) cuts every socket and refuses
//! new ones for a while. Without `FATE_SPACETIME_URL` it skips.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fate_meta::lobby::LobbyBackend;
use fate_meta_spacetime::lobby::SpacetimeLobby;

/// Forwards 127.0.0.1:<port> to the store; `cut` closes every socket and
/// refuses new ones until `restore`.
struct Proxy {
    port: u16,
    down: Arc<AtomicBool>,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Proxy {
    fn start(upstream: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let down = Arc::new(AtomicBool::new(false));
        let open = Arc::new(Mutex::new(Vec::new()));
        let (d, o) = (down.clone(), open.clone());
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                if d.load(Ordering::SeqCst) {
                    let _ = client.shutdown(Shutdown::Both);
                    continue;
                }
                let Ok(server) = TcpStream::connect(&upstream) else {
                    continue;
                };
                let mut list = o.lock().expect("lock");
                list.push(client.try_clone().expect("clone"));
                list.push(server.try_clone().expect("clone"));
                pipe(
                    client.try_clone().expect("clone"),
                    server.try_clone().expect("clone"),
                );
                pipe(server, client);
            }
        });
        Self { port, down, open }
    }

    fn cut(&self) {
        self.down.store(true, Ordering::SeqCst);
        for s in self.open.lock().expect("lock").drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    fn restore(&self) {
        self.down.store(false, Ordering::SeqCst);
    }
}

fn pipe(mut from: TcpStream, mut to: TcpStream) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        while let Ok(n) = from.read(&mut buf) {
            if n == 0 || to.write_all(&buf[..n]).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
    });
}

/// Polls `f`, updating the lobby, for up to `secs`.
fn until(lobby: &mut SpacetimeLobby, secs: u64, what: &str, f: impl Fn(&SpacetimeLobby) -> bool) {
    let start = Instant::now();
    loop {
        lobby.update();
        if f(lobby) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(secs),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_lobby_reconnects_with_its_saved_token_when_the_store_comes_back() {
    let Ok(url) = std::env::var("FATE_SPACETIME_URL") else {
        eprintln!("skipped: set FATE_SPACETIME_URL");
        return;
    };
    let db = std::env::var("FATE_SPACETIME_DB").unwrap_or_else(|_| "fate-meta-test".into());
    let upstream = url
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    let proxy = Proxy::start(upstream);
    let via = format!("http://127.0.0.1:{}", proxy.port);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let kept = Arc::new(Mutex::new(Vec::<String>::new()));
    let keep = kept.clone();
    let mut lobby =
        SpacetimeLobby::connect(&via, &db, None, &format!("reconnect {nonce}"), move |t| {
            keep.lock().expect("lock").push(t.to_string());
        })
        .expect("connects");
    until(&mut lobby, 10, "signed in", |l| {
        l.connection_status().is_none()
    });
    let account = lobby.account().expect("account").id;

    proxy.cut();
    until(&mut lobby, 10, "the lobby sees the store go", |l| {
        l.connection_status()
            .is_some_and(|s| s.contains("reconnecting"))
    });
    assert!(
        lobby.garage().is_err(),
        "the garage answered while the store was gone"
    );
    // Attempts while it is still gone fail and back off; nothing panics.
    std::thread::sleep(Duration::from_secs(1));
    lobby.update();
    assert!(lobby.connection_status().is_some());

    proxy.restore();
    until(&mut lobby, 20, "signed in again", |l| {
        l.connection_status().is_none()
    });
    assert_eq!(
        lobby.account().map(|a| a.id),
        Some(account),
        "came back as another account"
    );
    assert!(!lobby.garage().expect("garage").is_empty());
    let tokens = kept.lock().expect("lock");
    assert!(
        tokens.len() >= 2 && tokens.iter().all(|t| *t == tokens[0]),
        "the token changed: {tokens:?}"
    );
}
