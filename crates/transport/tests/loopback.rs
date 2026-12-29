//! FATE-55 loopback harness: a native client and the server on 127.0.0.1,
//! over WebTransport and over the WebSocket fallback.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use fate_net::NetId;
use fate_net::events::Event;
use fate_net::messages::{DatagramHeader, DatagramKind};
use fate_transport::native::{
    ClientOptions, NativeClient, PLAY_PATH, PLAY_WS_PATH, Server, ServerEvent, ServerOptions,
    WT_TIMEOUT,
};
use fate_transport::{Incoming, Transport, TransportKind};

fn local() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

fn server() -> Server {
    Server::start(ServerOptions {
        wt_addr: local(),
        ws_addr: Some(local()),
        identity: None,
    })
    .expect("server starts")
}

fn join() -> Event {
    Event::Join {
        protocol_version: fate_net::PROTOCOL_VERSION,
        build_hash: 1,
        token: b"dev".to_vec(),
    }
}

fn wt_options(s: &Server) -> ClientOptions {
    ClientOptions {
        wt_url: Some(format!(
            "https://127.0.0.1:{}{PLAY_PATH}",
            s.wt_addr().port()
        )),
        cert_hashes: vec![s.cert_hash()],
        ws_url: Some(format!(
            "ws://127.0.0.1:{}{PLAY_WS_PATH}",
            s.ws_addr().unwrap().port()
        )),
        wt_timeout: WT_TIMEOUT,
        join: join(),
    }
}

/// A fate-net-shaped datagram: a header with `seq`, then a body.
fn datagram(seq: u16, len: usize) -> Vec<u8> {
    let mut b = vec![(seq % 251) as u8; len.max(DatagramHeader::BYTES)];
    DatagramHeader {
        kind: DatagramKind::Input,
        seq,
        ack: 0,
        ack_bits: 0,
    }
    .write(&mut b);
    b
}

/// Waits for the client to show up on the server, with its Join.
fn accept(s: &mut Server) -> u64 {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut id = None;
    while Instant::now() < deadline {
        for e in s.poll() {
            match e {
                ServerEvent::Connected { id: i, .. } => id = Some(i),
                ServerEvent::Incoming(i, Incoming::Event(Event::Join { .. })) if Some(i) == id => {
                    return i;
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("no client joined");
}

/// Sends `n` datagrams of `len` bytes, at most `window` unanswered, and
/// the server echoes each. Returns how many came back.
fn echo(s: &mut Server, id: u64, c: &mut NativeClient, n: u16, len: usize, window: u16) -> u16 {
    let (mut sent, mut back) = (0u16, 0u16);
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut idle = Instant::now();
    while back < n && Instant::now() < deadline {
        while sent < n && sent - back < window {
            c.send_datagram(&datagram(sent, len));
            sent += 1;
        }
        for e in s.poll() {
            if let ServerEvent::Incoming(i, Incoming::Datagram(d)) = e {
                assert_eq!(i, id);
                s.send_datagram(id, &d);
            }
        }
        let mut got = false;
        for i in c.poll() {
            if let Incoming::Datagram(d) = i {
                assert_eq!(d.len(), len);
                back += 1;
                got = true;
            }
        }
        if got {
            idle = Instant::now();
        } else if idle.elapsed() > Duration::from_millis(500) && sent == n {
            break; // the rest were lost
        } else {
            std::thread::yield_now();
        }
    }
    back
}

#[test]
fn ten_thousand_datagrams_round_trip_over_webtransport() {
    let mut s = server();
    let mut c = NativeClient::connect(wt_options(&s)).expect("connects");
    assert_eq!(c.kind(), TransportKind::WebTransport);
    assert!(
        c.connect_time() < Duration::from_millis(300),
        "connect {:?}",
        c.connect_time()
    );
    let id = accept(&mut s);
    // fate-net's largest datagram goes through from the first packet.
    assert_eq!(echo(&mut s, id, &mut c, 10, 1200, 4), 10);
    let n = 10_000;
    let back = echo(&mut s, id, &mut c, n, 200, 64);
    // Loopback loses nothing; allow a little for a busy CI runner.
    assert!(back >= n - 20, "{back} of {n} came back");
    std::thread::sleep(Duration::from_millis(300));
    let cs = c.stats();
    let ss = s.stats(id).expect("connected");
    assert_eq!(cs.datagrams_out, u64::from(n) + 10);
    assert_eq!(cs.datagrams_dropped, 0);
    assert_eq!(cs.datagrams_in, u64::from(back) + 10);
    assert_eq!(ss.datagrams_in, ss.datagrams_out);
    assert!(cs.rtt_ms > 0.0 && cs.rtt_ms < 50.0, "rtt {}", cs.rtt_ms);
    assert!(cs.loss <= 0.01, "loss {}", cs.loss);
    // QUIC and WebTransport overhead per datagram, acks included.
    let overhead = (cs.wire_bytes_out - cs.bytes_out) as f64 / cs.datagrams_out as f64;
    assert!(overhead <= 60.0, "{overhead:.1} B per datagram");
    c.close();
    s.shutdown();
}

#[test]
fn reliable_events_arrive_in_order_both_ways() {
    let mut s = server();
    let mut c = NativeClient::connect(wt_options(&s)).expect("connects");
    let id = accept(&mut s);
    for k in 0..200u8 {
        c.send_reliable(&Event::Chat {
            player: k,
            text: format!("c{k}"),
        });
        s.send_reliable(
            id,
            &Event::Score {
                player: k,
                score: i32::from(k),
            },
        );
    }
    let (mut at_s, mut at_c) = (Vec::new(), Vec::new());
    let deadline = Instant::now() + Duration::from_secs(10);
    while (at_s.len() < 200 || at_c.len() < 200) && Instant::now() < deadline {
        for e in s.poll() {
            if let ServerEvent::Incoming(_, Incoming::Event(Event::Chat { player, .. })) = e {
                at_s.push(player);
            }
        }
        for i in c.poll() {
            if let Incoming::Event(Event::Score { player, .. }) = i {
                at_c.push(player);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let want: Vec<u8> = (0..200).collect();
    assert_eq!(at_s, want);
    assert_eq!(at_c, want);
    // A kick closes the client's link.
    s.kick(id, "match over");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut closed = false;
    while !closed && Instant::now() < deadline {
        closed = c.poll().iter().any(|i| matches!(i, Incoming::Closed(_)));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(closed);
    s.shutdown();
}

#[test]
fn without_webtransport_the_client_falls_back_to_websocket() {
    let mut s = server();
    let mut opts = wt_options(&s);
    // Nothing answers QUIC on this port: a UDP socket that never replies.
    let dead = std::net::UdpSocket::bind(local()).unwrap();
    opts.wt_url = Some(format!(
        "https://127.0.0.1:{}{PLAY_PATH}",
        dead.local_addr().unwrap().port()
    ));
    let mut c = NativeClient::connect(opts).expect("falls back");
    assert_eq!(c.kind(), TransportKind::WebSocket);
    // 07b: WebTransport gets 3 s, the whole switch 3.5 s or less.
    assert!(
        c.connect_time() <= Duration::from_millis(3500),
        "{:?}",
        c.connect_time()
    );
    let id = accept(&mut s);
    let n = 10_000;
    assert_eq!(echo(&mut s, id, &mut c, n, 200, 64), n);
    c.send_reliable(&Event::Wreck { vehicle: NetId(5) });
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got = false;
    while !got && Instant::now() < deadline {
        got = s.poll().iter().any(|e| {
            matches!(
                e,
                ServerEvent::Incoming(_, Incoming::Event(Event::Wreck { .. }))
            )
        });
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(got);
    let cs = c.stats();
    assert_eq!(cs.kind, TransportKind::WebSocket);
    assert_eq!(cs.datagrams_in, u64::from(n));
    c.close();
    s.shutdown();
}

#[test]
fn a_wrong_path_or_certificate_is_refused() {
    let s = server();
    let mut opts = wt_options(&s);
    opts.ws_url = None;
    opts.wt_timeout = Duration::from_secs(2);
    opts.cert_hashes = vec![[7; 32]];
    assert!(
        NativeClient::connect(opts.clone()).is_err(),
        "pinned hash must match"
    );
    opts.cert_hashes = vec![s.cert_hash()];
    opts.wt_url = Some(format!(
        "https://127.0.0.1:{}/elsewhere",
        s.wt_addr().port()
    ));
    assert!(NativeClient::connect(opts).is_err(), "only /play is served");
    s.shutdown();
}
