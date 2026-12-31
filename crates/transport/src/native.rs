//! The native transport (spec 07b §2): a WebTransport server on wtransport
//! (QUIC on quinn, TLS 1.3) with a WebSocket fallback on
//! tokio-tungstenite, and the desktop client for both.
//!
//! The network runs on a small tokio runtime of its own. The game loop
//! talks to it through channels and never blocks: [`Server::poll`] and
//! [`Transport::poll`] drain what has arrived, and sends are queued.
//!
//! | Endpoint | Carries |
//! | --- | --- |
//! | `https://host:port/play` (WebTransport) | datagrams; one bidirectional control stream that the client opens with `Join` |
//! | `ws://host:port/play-ws` (WebSocket) | binary messages with a channel byte (`frame::ws_*`) |
//!
//! The WebSocket listener speaks plain `ws://`: in production TLS ends at
//! the proxy in front of it (FATE-65). Browsers allow `ws://localhost`
//! from a secure page, so dev needs no certificate for it.
//!
//! The desktop client also connects to a `wss://` fallback, as a tester off
//! the host's network does through the playtest tunnel (ADR 0018). It checks
//! the proxy's certificate against the platform's roots, with no pinning and
//! no way to skip the check; `SSL_CERT_FILE` or `SSL_CERT_DIR` replace those
//! roots, which is how a dev certificate is trusted (`rustls-native-certs`).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fate_net::events::Event;
use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
pub use wtransport::Identity;
use wtransport::endpoint::IncomingSession;
use wtransport::tls::Sha256Digest;
use wtransport::{ClientConfig, Connection, Endpoint, ServerConfig};

pub use crate::cert::{hash_hex, parse_hash};
use crate::frame::{ControlDecoder, WsPayload, write_control, ws_datagram, ws_event, ws_parse};
use crate::stats::{LinkStats, StatsTracker, TransportKind};
use crate::{Incoming, Transport};

/// The WebTransport path.
pub const PLAY_PATH: &str = "/play";
/// The WebSocket fallback path.
pub const PLAY_WS_PATH: &str = "/play-ws";
/// How long a client gives WebTransport before it tries the fallback.
pub const WT_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a close waits for the peer to have the last events.
const CLOSE_WAIT: Duration = Duration::from_millis(500);

/// A connection's id on the server.
pub type ConnId = u64;

enum Out {
    Datagram(Vec<u8>),
    Reliable(Event),
    Close(String),
}

/// Something that happened on the server.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerEvent {
    /// A client connected.
    Connected {
        /// Its id.
        id: ConnId,
        /// Over which transport.
        kind: TransportKind,
        /// From where.
        addr: SocketAddr,
    },
    /// Something arrived from a client (`Incoming::Closed` when it left).
    Incoming(ConnId, Incoming),
}

struct Handle {
    tx: mpsc::UnboundedSender<Out>,
    stats: Arc<Mutex<StatsTracker>>,
}

type Conns = Arc<Mutex<HashMap<ConnId, Handle>>>;

fn now_us(start: Instant) -> u64 {
    start.elapsed().as_micros() as u64
}

/// The QUIC settings both ends use. A fate-net datagram is up to 1,200
/// bytes, and QUIC and WebTransport add about 35 more, so the first packets
/// may carry 1,280 bytes of UDP payload rather than quinn's 1,200. Path MTU
/// discovery then raises it.
fn quic_transport() -> Arc<wtransport::quinn::TransportConfig> {
    let mut t = wtransport::quinn::TransportConfig::default();
    t.initial_mtu(1280);
    t.keep_alive_interval(Some(Duration::from_secs(2)));
    t.max_idle_timeout(Some(
        Duration::from_secs(15)
            .try_into()
            .expect("15 s is a valid idle timeout"),
    ));
    Arc::new(t)
}

/// A dev certificate: self-signed ECDSA P-256 for localhost, valid 14 days,
/// the longest a browser accepts for `serverCertificateHashes`.
pub fn dev_identity() -> Identity {
    Identity::self_signed(["localhost", "127.0.0.1", "::1"]).expect("valid names")
}

/// Loads a TLS identity from PEM files (`tools/dev/certs.sh` writes a dev
/// pair).
pub fn load_identity(cert: &std::path::Path, key: &std::path::Path) -> std::io::Result<Identity> {
    let rt = tokio::runtime::Builder::new_current_thread().build()?;
    rt.block_on(Identity::load_pemfiles(cert, key))
        .map_err(|e| std::io::Error::other(e.to_string()))
}

/// Where the server listens.
pub struct ServerOptions {
    /// WebTransport (UDP).
    pub wt_addr: SocketAddr,
    /// WebSocket fallback (TCP), if any.
    pub ws_addr: Option<SocketAddr>,
    /// The TLS identity; a fresh [`dev_identity`] if `None`.
    pub identity: Option<Identity>,
}

/// Sends to one client from any thread. Nothing happens once the client has
/// left.
#[derive(Clone)]
pub struct Outbox(mpsc::UnboundedSender<Out>);

impl Outbox {
    /// Sends a datagram.
    pub fn send_datagram(&self, bytes: Vec<u8>) {
        let _ = self.0.send(Out::Datagram(bytes));
    }
}

/// A running server: WebTransport and the WebSocket fallback.
pub struct Server {
    rt: tokio::runtime::Runtime,
    rx: mpsc::UnboundedReceiver<ServerEvent>,
    conns: Conns,
    wt_addr: SocketAddr,
    ws_addr: Option<SocketAddr>,
    cert_hash: [u8; 32],
}

impl Server {
    /// Binds and starts listening.
    pub fn start(opts: ServerOptions) -> std::io::Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("fate-net")
            .enable_all()
            .build()?;
        let identity = opts.identity.unwrap_or_else(dev_identity);
        let cert_hash = *identity.certificate_chain().as_slice()[0].hash().as_ref();
        let mut cfg = ServerConfig::builder()
            .with_bind_address(opts.wt_addr)
            .with_identity(identity)
            .build();
        cfg.quic_config_mut().transport_config(quic_transport());
        let (tx, rx) = mpsc::unbounded_channel();
        let conns: Conns = Arc::new(Mutex::new(HashMap::new()));
        let ids = Arc::new(AtomicU64::new(1));
        let start = Instant::now();

        let endpoint = {
            let _g = rt.enter();
            Endpoint::server(cfg)?
        };
        let wt_addr = endpoint.local_addr()?;
        {
            let (tx, conns, ids) = (tx.clone(), conns.clone(), ids.clone());
            rt.spawn(async move {
                loop {
                    let incoming = endpoint.accept().await;
                    let (tx, conns, ids) = (tx.clone(), conns.clone(), ids.clone());
                    tokio::spawn(async move {
                        let _ = serve_wt(incoming, tx, conns, ids, start).await;
                    });
                }
            });
        }
        let ws_addr = match opts.ws_addr {
            Some(a) => {
                let listener = rt.block_on(TcpListener::bind(a))?;
                let addr = listener.local_addr()?;
                let (tx, conns, ids) = (tx.clone(), conns.clone(), ids.clone());
                rt.spawn(async move {
                    while let Ok((stream, peer)) = listener.accept().await {
                        let (tx, conns, ids) = (tx.clone(), conns.clone(), ids.clone());
                        tokio::spawn(async move {
                            let _ = serve_ws(stream, peer, tx, conns, ids, start).await;
                        });
                    }
                });
                Some(addr)
            }
            None => None,
        };
        Ok(Self {
            rt,
            rx,
            conns,
            wt_addr,
            ws_addr,
            cert_hash,
        })
    }

    /// Where WebTransport listens.
    pub fn wt_addr(&self) -> SocketAddr {
        self.wt_addr
    }

    /// Where the WebSocket fallback listens.
    pub fn ws_addr(&self) -> Option<SocketAddr> {
        self.ws_addr
    }

    /// The SHA-256 of the server certificate, for `serverCertificateHashes`.
    pub fn cert_hash(&self) -> [u8; 32] {
        self.cert_hash
    }

    /// Everything that happened since the last call.
    pub fn poll(&mut self) -> Vec<ServerEvent> {
        let mut out = Vec::new();
        while let Ok(e) = self.rx.try_recv() {
            out.push(e);
        }
        out
    }

    fn send(&self, id: ConnId, o: Out) {
        if let Some(h) = self.conns.lock().expect("conns").get(&id) {
            let _ = h.tx.send(o);
        }
    }

    /// A sender to one client for other threads, while it is connected.
    pub fn outbox(&self, id: ConnId) -> Option<Outbox> {
        let conns = self.conns.lock().expect("conns");
        conns.get(&id).map(|h| Outbox(h.tx.clone()))
    }

    /// Sends a datagram to one client.
    pub fn send_datagram(&self, id: ConnId, bytes: &[u8]) {
        self.send(id, Out::Datagram(bytes.to_vec()));
    }

    /// Sends a reliable event to one client.
    pub fn send_reliable(&self, id: ConnId, e: &Event) {
        self.send(id, Out::Reliable(e.clone()));
    }

    /// Closes one client's connection.
    pub fn kick(&self, id: ConnId, reason: &str) {
        self.send(id, Out::Close(reason.to_string()));
    }

    /// One client's link numbers.
    pub fn stats(&self, id: ConnId) -> Option<LinkStats> {
        self.conns
            .lock()
            .expect("conns")
            .get(&id)
            .map(|h| h.stats.lock().expect("stats").stats)
    }

    /// Clients connected now.
    pub fn connections(&self) -> usize {
        self.conns.lock().expect("conns").len()
    }

    /// Stops the runtime (and every connection) at once.
    pub fn shutdown(self) {
        self.rt.shutdown_background();
    }
}

fn register(
    conns: &Conns,
    ids: &AtomicU64,
    kind: TransportKind,
) -> (
    ConnId,
    mpsc::UnboundedReceiver<Out>,
    Arc<Mutex<StatsTracker>>,
) {
    let id = ids.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::unbounded_channel();
    let stats = Arc::new(Mutex::new(StatsTracker::new(kind)));
    conns.lock().expect("conns").insert(
        id,
        Handle {
            tx,
            stats: stats.clone(),
        },
    );
    (id, rx, stats)
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

async fn serve_wt(
    incoming: IncomingSession,
    tx: mpsc::UnboundedSender<ServerEvent>,
    conns: Conns,
    ids: Arc<AtomicU64>,
    start: Instant,
) -> Result<(), BoxError> {
    let req = incoming.await?;
    if req.path() != PLAY_PATH {
        req.not_found().await;
        return Ok(());
    }
    let conn = req.accept().await?;
    // The client opens the control stream with its Join.
    let (send, recv) = tokio::time::timeout(Duration::from_secs(5), conn.accept_bi()).await??;
    let (id, rx, stats) = register(&conns, &ids, TransportKind::WebTransport);
    let _ = tx.send(ServerEvent::Connected {
        id,
        kind: TransportKind::WebTransport,
        addr: conn.remote_address(),
    });
    let tx2 = tx.clone();
    let reason = run_wt(conn, send, recv, rx, stats, start, |i| {
        let _ = tx2.send(ServerEvent::Incoming(id, i));
    })
    .await;
    conns.lock().expect("conns").remove(&id);
    let _ = tx.send(ServerEvent::Incoming(id, Incoming::Closed(reason)));
    Ok(())
}

/// One WebTransport connection's loop, on either end. Returns why it
/// closed.
async fn run_wt(
    conn: Connection,
    mut send: wtransport::SendStream,
    mut recv: wtransport::RecvStream,
    mut rx: mpsc::UnboundedReceiver<Out>,
    stats: Arc<Mutex<StatsTracker>>,
    start: Instant,
    emit: impl Fn(Incoming),
) -> String {
    let mut buf = vec![0u8; 16 * 1024];
    let mut dec = ControlDecoder::default();
    let mut frame = Vec::new();
    let mut rtt = tokio::time::interval(Duration::from_millis(250));
    let mut control_open = true;
    loop {
        tokio::select! {
            d = conn.receive_datagram() => match d {
                Ok(d) => {
                    stats.lock().expect("stats").on_datagram(&d, now_us(start));
                    emit(Incoming::Datagram(d.payload().to_vec()));
                }
                Err(e) => return e.to_string(),
            },
            n = recv.read(&mut buf), if control_open => match n {
                Ok(Some(n)) => {
                    dec.push(&buf[..n]);
                    while let Some(e) = dec.next_event() {
                        match e {
                            Ok(e) => {
                                stats.lock().expect("stats").stats.events_in += 1;
                                emit(Incoming::Event(e));
                            }
                            Err(e) => {
                                conn.close(1u32.into(), b"bad control frame");
                                return e.to_string();
                            }
                        }
                    }
                }
                Ok(None) => control_open = false,
                Err(e) => return e.to_string(),
            },
            o = rx.recv() => match o {
                Some(Out::Datagram(b)) => {
                    let mut s = stats.lock().expect("stats");
                    match conn.send_datagram(&b) {
                        Ok(()) => s.on_send(b.len()),
                        Err(_) => s.stats.datagrams_dropped += 1,
                    }
                }
                Some(Out::Reliable(e)) => {
                    frame.clear();
                    if write_control(&e, &mut frame).is_ok() {
                        if let Err(e) = send.write_all(&frame).await {
                            return e.to_string();
                        }
                        let mut s = stats.lock().expect("stats");
                        s.stats.events_out += 1;
                        s.stats.bytes_out += frame.len() as u64;
                    }
                }
                Some(Out::Close(r)) => {
                    // Closing drops what is still on its way, such as the
                    // event that says why.
                    let _ = tokio::time::timeout(CLOSE_WAIT, send.finish()).await;
                    conn.close(0u32.into(), r.as_bytes());
                    return r;
                }
                None => {
                    conn.close(0u32.into(), b"dropped");
                    return "dropped".into();
                }
            },
            _ = rtt.tick() => {
                let mut s = stats.lock().expect("stats");
                s.set_rtt_ms(conn.rtt().as_secs_f32() * 1000.0);
                s.stats.wire_bytes_out = conn.quic_connection().stats().udp_tx.bytes;
            }
        }
    }
}

async fn serve_ws(
    stream: TcpStream,
    peer: SocketAddr,
    tx: mpsc::UnboundedSender<ServerEvent>,
    conns: Conns,
    ids: Arc<AtomicU64>,
    start: Instant,
) -> Result<(), BoxError> {
    stream.set_nodelay(true)?;
    let check = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        if req.uri().path() == PLAY_WS_PATH {
            Ok(resp)
        } else {
            let mut r = ErrorResponse::new(Some("not found".into()));
            *r.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::NOT_FOUND;
            Err(r)
        }
    };
    let ws = tokio_tungstenite::accept_hdr_async(stream, check).await?;
    let (id, rx, stats) = register(&conns, &ids, TransportKind::WebSocket);
    let _ = tx.send(ServerEvent::Connected {
        id,
        kind: TransportKind::WebSocket,
        addr: peer,
    });
    let tx2 = tx.clone();
    let reason = run_ws(ws, rx, stats, start, false, |i| {
        let _ = tx2.send(ServerEvent::Incoming(id, i));
    })
    .await;
    conns.lock().expect("conns").remove(&id);
    let _ = tx.send(ServerEvent::Incoming(id, Incoming::Closed(reason)));
    Ok(())
}

/// One WebSocket connection's loop, on either end. The client end pings
/// once a second for the RTT.
async fn run_ws<S>(
    ws: tokio_tungstenite::WebSocketStream<S>,
    mut rx: mpsc::UnboundedReceiver<Out>,
    stats: Arc<Mutex<StatsTracker>>,
    start: Instant,
    pinger: bool,
    emit: impl Fn(Incoming),
) -> String
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (mut sink, mut source) = ws.split();
    let mut ping = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            m = source.next() => match m {
                Some(Ok(Message::Binary(b))) => match ws_parse(&b) {
                    Ok(WsPayload::Datagram(d)) => {
                        stats.lock().expect("stats").on_datagram(d, now_us(start));
                        emit(Incoming::Datagram(d.to_vec()));
                    }
                    Ok(WsPayload::Event(e)) => {
                        stats.lock().expect("stats").stats.events_in += 1;
                        emit(Incoming::Event(e));
                    }
                    Err(e) => {
                        let _ = sink.send(Message::Close(None)).await;
                        return e.to_string();
                    }
                },
                Some(Ok(Message::Pong(p))) if p.len() == 8 => {
                    let sent = u64::from_le_bytes(p[..8].try_into().expect("8 bytes"));
                    let rtt = now_us(start).saturating_sub(sent) as f32 / 1000.0;
                    stats.lock().expect("stats").set_rtt_ms(rtt);
                }
                Some(Ok(Message::Close(_))) | None => return "closed".into(),
                Some(Err(e)) => return e.to_string(),
                Some(Ok(_)) => {}
            },
            o = rx.recv() => {
                let msg = match o {
                    Some(Out::Datagram(b)) => {
                        stats.lock().expect("stats").on_send(b.len());
                        Message::Binary(ws_datagram(&b).into())
                    }
                    Some(Out::Reliable(e)) => {
                        let m = ws_event(&e);
                        let mut s = stats.lock().expect("stats");
                        s.stats.events_out += 1;
                        s.stats.bytes_out += m.len() as u64;
                        Message::Binary(m.into())
                    }
                    Some(Out::Close(r)) => {
                        let _ = sink.send(Message::Close(None)).await;
                        return r;
                    }
                    None => return "dropped".into(),
                };
                if let Err(e) = sink.send(msg).await {
                    return e.to_string();
                }
            },
            _ = ping.tick(), if pinger => {
                let t = now_us(start).to_le_bytes().to_vec();
                if let Err(e) = sink.send(Message::Ping(t.into())).await {
                    return e.to_string();
                }
            }
        }
    }
}

/// How a client connects.
#[derive(Clone, Debug)]
pub struct ClientOptions {
    /// WebTransport URL, `https://host:port/play`.
    pub wt_url: Option<String>,
    /// Pinned certificate hashes (dev); empty to use the system roots.
    pub cert_hashes: Vec<[u8; 32]>,
    /// WebSocket fallback URL, `ws://host:port/play-ws`.
    pub ws_url: Option<String>,
    /// How long WebTransport gets before the fallback.
    pub wt_timeout: Duration,
    /// The first event on the control stream (spec 07b: `Join`).
    pub join: Event,
}

/// Why a client could not connect.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// Neither transport connected; the last error.
    #[error("could not connect: {0}")]
    Failed(String),
    /// The runtime would not start.
    #[error("runtime: {0}")]
    Io(#[from] std::io::Error),
}

/// The desktop client's end, on WebTransport or the WebSocket fallback.
pub struct NativeClient {
    rt: tokio::runtime::Runtime,
    tx: mpsc::UnboundedSender<Out>,
    rx: mpsc::UnboundedReceiver<Incoming>,
    stats: Arc<Mutex<StatsTracker>>,
    kind: TransportKind,
    connect_time: Duration,
}

impl NativeClient {
    /// Connects: WebTransport first, then the WebSocket fallback if it has
    /// not connected within `wt_timeout`. Blocks until one does.
    pub fn connect(opts: ClientOptions) -> Result<Self, ConnectError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("fate-net-client")
            .enable_all()
            .build()?;
        let start = Instant::now();
        let mut last = String::from("no transport configured");
        if let Some(url) = &opts.wt_url {
            let hashes = opts.cert_hashes.clone();
            let url = url.clone();
            let wt_timeout = opts.wt_timeout;
            match rt.block_on(async move {
                tokio::time::timeout(wt_timeout, connect_wt(url, hashes)).await
            }) {
                Ok(Ok((conn, mut send, recv))) => {
                    let mut first = Vec::new();
                    write_control(&opts.join, &mut first)
                        .map_err(|e| ConnectError::Failed(e.to_string()))?;
                    rt.block_on(send.write_all(&first))
                        .map_err(|e| ConnectError::Failed(e.to_string()))?;
                    let connect_time = start.elapsed();
                    let (tx, out_rx) = mpsc::unbounded_channel();
                    let (in_tx, rx) = mpsc::unbounded_channel();
                    let stats =
                        Arc::new(Mutex::new(StatsTracker::new(TransportKind::WebTransport)));
                    {
                        let mut s = stats.lock().expect("stats");
                        s.stats.events_out += 1;
                    }
                    let st = stats.clone();
                    rt.spawn(async move {
                        let tx2 = in_tx.clone();
                        let reason = run_wt(conn, send, recv, out_rx, st, start, move |i| {
                            let _ = tx2.send(i);
                        })
                        .await;
                        let _ = in_tx.send(Incoming::Closed(reason));
                    });
                    return Ok(Self {
                        rt,
                        tx,
                        rx,
                        stats,
                        kind: TransportKind::WebTransport,
                        connect_time,
                    });
                }
                Ok(Err(e)) => last = format!("WebTransport: {e}"),
                Err(_) => last = format!("WebTransport: no answer in {:?}", opts.wt_timeout),
            }
        }
        if let Some(url) = &opts.ws_url {
            let url = url.clone();
            match rt.block_on(async move {
                tokio::time::timeout(Duration::from_secs(3), connect_ws(url)).await
            }) {
                Ok(Ok(ws)) => {
                    let connect_time = start.elapsed();
                    let (tx, out_rx) = mpsc::unbounded_channel();
                    let (in_tx, rx) = mpsc::unbounded_channel();
                    let stats = Arc::new(Mutex::new(StatsTracker::new(TransportKind::WebSocket)));
                    let _ = tx.send(Out::Reliable(opts.join.clone()));
                    let st = stats.clone();
                    rt.spawn(async move {
                        let tx2 = in_tx.clone();
                        let reason = run_ws(ws, out_rx, st, start, true, move |i| {
                            let _ = tx2.send(i);
                        })
                        .await;
                        let _ = in_tx.send(Incoming::Closed(reason));
                    });
                    return Ok(Self {
                        rt,
                        tx,
                        rx,
                        stats,
                        kind: TransportKind::WebSocket,
                        connect_time,
                    });
                }
                Ok(Err(e)) => last = format!("WebSocket: {e}"),
                Err(_) => last = "WebSocket: no answer in 3 s".into(),
            }
        }
        Err(ConnectError::Failed(last))
    }

    /// Which transport connected.
    pub fn kind(&self) -> TransportKind {
        self.kind
    }

    /// From the call to connected, including any fallback.
    pub fn connect_time(&self) -> Duration {
        self.connect_time
    }

    /// Closes the connection.
    pub fn close(mut self) {
        let _ = self.tx.send(Out::Close("bye".into()));
        // Shutting the runtime down cancels the task that says goodbye, and
        // the server would then wait out its idle timeout: let it finish.
        self.rt.block_on(async {
            let gone = async {
                while let Some(i) = self.rx.recv().await {
                    if matches!(i, Incoming::Closed(_)) {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(CLOSE_WAIT + Duration::from_millis(200), gone).await;
            // The endpoint sends the close on its own task.
            tokio::time::sleep(Duration::from_millis(20)).await;
        });
        self.rt.shutdown_timeout(Duration::from_millis(200));
    }
}

/// Opens the WebSocket fallback: plain for `ws://`, TLS for `wss://` with
/// the certificate checked against [`tls_roots`].
async fn connect_ws(
    url: String,
) -> Result<tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>, String>
{
    let connector = if url.starts_with("wss://") {
        // ring, as wtransport builds rustls: aws-lc-rs would add a C build
        // for the post-quantum key exchange this link does not need.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(tls_roots()?)
            .with_no_client_auth();
        Some(tokio_tungstenite::Connector::Rustls(Arc::new(config)))
    } else {
        None
    };
    tokio_tungstenite::connect_async_tls_with_config(url, None, false, connector)
        .await
        .map(|(ws, _)| ws)
        .map_err(|e| e.to_string())
}

/// The roots a `wss://` certificate must chain to: the platform's, or the
/// PEM files `SSL_CERT_FILE` / `SSL_CERT_DIR` name instead.
fn tls_roots() -> Result<rustls::RootCertStore, String> {
    let found = rustls_native_certs::load_native_certs();
    let mut roots = rustls::RootCertStore::empty();
    let (added, _) = roots.add_parsable_certificates(found.certs);
    if added == 0 {
        let why = found
            .errors
            .first()
            .map(ToString::to_string)
            .unwrap_or_default();
        return Err(format!("no TLS root certificates found {why}"));
    }
    Ok(roots)
}

async fn connect_wt(
    url: String,
    hashes: Vec<[u8; 32]>,
) -> Result<(Connection, wtransport::SendStream, wtransport::RecvStream), BoxError> {
    let builder = ClientConfig::builder().with_bind_default();
    let mut cfg = if hashes.is_empty() {
        builder.with_native_certs().build()
    } else {
        builder
            .with_server_certificate_hashes(hashes.into_iter().map(Sha256Digest::new))
            .build()
    };
    cfg.quic_config_mut().transport_config(quic_transport());
    let conn = Endpoint::client(cfg)?.connect(url).await?;
    let (send, recv) = conn.open_bi().await?.await?;
    Ok((conn, send, recv))
}

impl Transport for NativeClient {
    fn send_datagram(&self, bytes: &[u8]) {
        let _ = self.tx.send(Out::Datagram(bytes.to_vec()));
    }

    fn send_reliable(&self, e: &Event) {
        let _ = self.tx.send(Out::Reliable(e.clone()));
    }

    fn poll(&mut self) -> Vec<Incoming> {
        let mut out = Vec::new();
        while let Ok(i) = self.rx.try_recv() {
            out.push(i);
        }
        out
    }

    fn stats(&self) -> LinkStats {
        self.stats.lock().expect("stats").stats
    }
}
