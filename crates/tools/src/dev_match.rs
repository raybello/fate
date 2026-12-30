//! `fate-tools dev-match` (FATE-60, FATE-61): the whole match loop on one
//! machine, for development, the end-to-end test and the evidence capture.
//!
//! - [`DevMatch`]: a memory store with the game's real rules and loot, the
//!   orchestrator's and the activity servers' keys, a dev TLS certificate,
//!   and the spool the servers leave their signed match reports in.
//!   [`DevMatch::deliver`] hands those reports to the store, as
//!   `report::deliver` does to SpacetimeDB.
//! - [`serve_lobby`]: the store's player calls over TCP, so a client in
//!   another process can sign in, queue and read its result.
//! - [`Rival`]: a headless player that queues whenever somebody else waits,
//!   so one person can play a duel.
//!
//! Never for production: every key here is a fixed dev key.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use fate_core::InputFrame;
use fate_game::sim_host::SimHost;
use fate_meta::wire::{self, Call, Reply};
use fate_meta::{
    ActivityId, Credential, MetaError, MetaStore, ServerRole, ServerVerifier, Session,
    SignedReport, signing,
};
use fate_meta_memory::{MemoryConfig, MemoryStore, SystemClock};
use fate_meta_spacetime::ServerKey;
use fate_net::lobby::{Action, LobbyBackend as _, MatchFlow, Stage, StoreBackend};
use fate_net::netplay::NetPlay;
use fate_transport::native::{ClientOptions, NativeClient, PLAY_PATH, WT_TIMEOUT};
use fate_transport::{Incoming, Transport};

use crate::orchestrator::{Launch, Machine, Process, Server, ThisMachine};

/// The orchestrator's `server_key` id here.
pub const ORCHESTRATOR_ID: u32 = 3;
/// The activity servers' `server_key` id here.
pub const ACTIVITY_ID: u32 = 4;

/// Fixed dev secrets: anyone can read them, so nothing real trusts them.
fn dev_key(id: u32, role: ServerRole, fill: u8) -> ServerKey {
    ServerKey::from_secret(id, role, [fill; 32])
}

/// The dev orchestrator key.
pub fn orchestrator_key() -> ServerKey {
    dev_key(ORCHESTRATOR_ID, ServerRole::Orchestrator, 0x0d)
}

/// The dev activity server key.
pub fn activity_key() -> ServerKey {
    dev_key(ACTIVITY_ID, ServerRole::Activity, 0x0a)
}

/// Trusts exactly these keys (ed25519 signs deterministically, so signing
/// again checks a signature).
struct KeyRing(Vec<ServerKey>);

impl ServerVerifier for KeyRing {
    fn verify(&self, id: u32, role: ServerRole, msg: &[u8], sig: &[u8]) -> bool {
        self.0
            .iter()
            .any(|k| k.server_id == id && k.role == role && k.sign(msg).signature == sig)
    }
}

/// Wall time, ms since 1970.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// A dev certificate, an activity server's report key file and a spool,
/// under one folder: what a machine's servers need.
pub struct DevFiles {
    /// The folder.
    pub dir: PathBuf,
    /// The certificate's SHA-256, which clients pin.
    pub cert_hash: [u8; 32],
}

impl DevFiles {
    /// Writes them under `dir`, with the report key's `secret`.
    pub fn new(dir: &Path, secret: [u8; 32]) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir.join("spool"))?;
        let identity = fate_transport::native::dev_identity();
        let leaf = &identity.certificate_chain().as_slice()[0];
        std::fs::write(dir.join("cert.pem"), leaf.to_pem())?;
        std::fs::write(
            dir.join("cert-key.pem"),
            identity.private_key().to_secret_pem(),
        )?;
        let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        std::fs::write(dir.join("activity.key"), hex)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            cert_hash: *leaf.hash().as_ref(),
        })
    }

    /// This machine, starting `binary` as activity server `server_id`, its
    /// reports spooled and, with `meta`, delivered there.
    pub fn machine(
        &self,
        binary: PathBuf,
        host: &str,
        server_id: u32,
        meta: Option<(String, String)>,
    ) -> ThisMachine {
        ThisMachine {
            binary,
            host: host.into(),
            tls: Some((self.dir.join("cert.pem"), self.dir.join("cert-key.pem"))),
            server_id,
            report: Some((self.dir.join("activity.key"), self.dir.join("spool"))),
            store: meta,
        }
    }
}

/// The dev store, keys, certificate and spool. See the module docs.
pub struct DevMatch {
    /// The store: the game's rules, catalog and loot.
    pub store: Arc<MemoryStore>,
    /// Where the certificate, the key file and the spool live.
    pub dir: PathBuf,
    /// The certificate's SHA-256, which clients pin.
    pub cert_hash: [u8; 32],
    /// Reports delivered so far, by match.
    pub delivered: Vec<u64>,
    files: DevFiles,
}

impl DevMatch {
    /// A fresh store and files under `dir`.
    pub fn new(dir: &Path) -> std::io::Result<Self> {
        let (rules, catalog, roller) = fate_game::meta_bridge::solo_parts();
        let store = MemoryStore::new(MemoryConfig {
            rules,
            catalog,
            roller,
            verifier: Arc::new(KeyRing(vec![orchestrator_key(), activity_key()])),
            clock: Arc::new(SystemClock),
            seed: now_ms(),
            allow_sandbox: false,
        });
        let files = DevFiles::new(dir, [0x0a; 32])?;
        Ok(Self {
            store: Arc::new(store),
            dir: dir.to_path_buf(),
            cert_hash: files.cert_hash,
            delivered: Vec::new(),
            files,
        })
    }

    /// This machine, starting `binary` with the dev certificate and the
    /// report key; the reports are spooled for [`Self::deliver`].
    pub fn machine(&self, binary: PathBuf, host: &str) -> DevMachine {
        DevMachine(self.files.machine(binary, host, ACTIVITY_ID, None))
    }

    /// Hands every spooled report to the store and removes it once the store
    /// has it; a refused one is renamed `.refused`. Returns each match tried
    /// now and how it went.
    pub fn deliver(&mut self) -> Vec<(u64, Result<(), MetaError>)> {
        let mut now = Vec::new();
        let Ok(files) = std::fs::read_dir(self.dir.join("spool")) else {
            return now;
        };
        for f in files.flatten() {
            let path = f.path();
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            // A report still being written does not parse yet.
            let Ok(signed) = SignedReport::from_bytes(&bytes) else {
                continue;
            };
            let id = signed.report.match_id;
            match pollster::block_on(self.store.report_match_result(&signed.auth, signed.report)) {
                Ok(_) => {
                    let _ = std::fs::remove_file(&path);
                    self.delivered.push(id);
                    now.push((id, Ok(())));
                }
                Err(e) => {
                    tracing::warn!(match_id = id, "match report refused: {e}");
                    let _ = std::fs::rename(&path, path.with_extension("refused"));
                    now.push((id, Err(e)));
                }
            }
        }
        now
    }

    /// Players waiting for `activity`.
    pub fn waiting(&self, activity: ActivityId) -> u32 {
        let auth = orchestrator_key().sign(&signing::queue_depths());
        pollster::block_on(self.store.queue_depths(&auth))
            .unwrap_or_default()
            .iter()
            .find(|d| d.activity == activity)
            .map_or(0, |d| d.waiting)
    }
}

/// How long an exited server still counts as running, so [`DevMatch::deliver`]
/// can hand its spooled report over while the match is open. A real server
/// delivers its report itself before it exits.
pub const EXIT_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// [`ThisMachine`] whose servers count as running for [`EXIT_GRACE`] after
/// they exit.
pub struct DevMachine(pub ThisMachine);

/// A [`DevMachine`]'s server.
pub struct DevServer {
    inner: Process,
    exited: Option<Instant>,
}

impl Machine for DevMachine {
    type Server = DevServer;
    fn capacity(&self) -> usize {
        self.0.capacity()
    }
    fn server_id(&self) -> u32 {
        self.0.server_id()
    }
    fn start(&mut self, launch: &Launch) -> std::io::Result<DevServer> {
        Ok(DevServer {
            inner: self.0.start(launch)?,
            exited: None,
        })
    }
}

impl Server for DevServer {
    fn addr(&self) -> String {
        self.inner.addr()
    }
    fn is_up(&mut self) -> bool {
        self.inner.is_up()
    }
    fn has_exited(&mut self) -> bool {
        if self.exited.is_none() && self.inner.has_exited() {
            self.exited = Some(Instant::now());
        }
        self.exited.is_some_and(|t| t.elapsed() >= EXIT_GRACE)
    }
    fn stop(&mut self) {
        self.inner.stop();
    }
}

/// Reads one length-prefixed frame.
fn read_frame(s: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut len = [0; 4];
    s.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    if n > 16 << 20 {
        return Err(std::io::Error::other("frame too big"));
    }
    let mut b = vec![0; n];
    s.read_exact(&mut b)?;
    Ok(b)
}

/// Writes one length-prefixed frame.
pub fn write_frame(s: &mut TcpStream, b: &[u8]) -> std::io::Result<()> {
    s.write_all(&(b.len() as u32).to_le_bytes())?;
    s.write_all(b)
}

/// One player call on the store, for the session `s`.
fn answer(store: &MemoryStore, s: &Session, call: Call) -> Result<Reply, MetaError> {
    pollster::block_on(async {
        Ok(match call {
            Call::Enqueue {
                req,
                activity,
                vehicle,
            } => Reply::Ticket(store.enqueue(req, s, activity, vehicle).await?),
            Call::Dequeue { req } => {
                store.dequeue(req, s).await?;
                Reply::Unit
            }
            Call::Ticket => Reply::TicketStatus(store.ticket(s).await?),
            other => wire::call_store(store, s, other).await?,
        })
    })
}

/// One client: `SignIn` first (its display name is the dev subject), then
/// player calls until it hangs up.
fn lobby_conn(store: Arc<MemoryStore>, mut c: TcpStream) -> std::io::Result<()> {
    let mut session: Option<Session> = None;
    loop {
        let call: Call = match wire::decode(&read_frame(&mut c)?) {
            Ok(call) => call,
            Err(e) => {
                write_frame(&mut c, &wire::encode(&Err::<Reply, _>(e)))?;
                continue;
            }
        };
        let reply = match (call, session) {
            (Call::SignIn { display_name }, _) => {
                let cred = Credential::Dev {
                    subject: display_name.clone(),
                    display_name,
                };
                pollster::block_on(async {
                    let s = store.sign_in(cred).await?;
                    session = Some(s);
                    Ok(Reply::Account(store.account(&s).await?))
                })
            }
            (_, None) => Err(MetaError::Unauthorized),
            (call, Some(s)) => answer(&store, &s, call),
        };
        write_frame(&mut c, &wire::encode(&reply))?;
    }
}

/// Serves the store's player calls on `addr`, a thread per client. Frames are
/// a little-endian `u32` length and then `wire::encode` of a [`Call`]; each
/// answer is the encoded `Result<Reply, MetaError>`. Returns the address.
pub fn serve_lobby(store: Arc<MemoryStore>, addr: SocketAddr) -> std::io::Result<SocketAddr> {
    let l = TcpListener::bind(addr)?;
    let at = l.local_addr()?;
    std::thread::Builder::new()
        .name("dev-lobby".into())
        .spawn(move || {
            for c in l.incoming().flatten() {
                let store = store.clone();
                let _ = std::thread::Builder::new()
                    .name("dev-lobby-conn".into())
                    .spawn(move || lobby_conn(store, c));
            }
        })?;
    Ok(at)
}

/// A headless player in a match: its link, its netcode and its world.
pub struct Seat {
    /// The link, until the server closes it.
    pub link: Option<NativeClient>,
    /// Its half of the match.
    pub net: NetPlay,
    /// Its world.
    pub host: SimHost,
    start: Instant,
    last: Instant,
}

impl Seat {
    /// Connects to `addr` with `token`, pinning `cert_hash`, for `scenario`.
    pub fn join(
        addr: &str,
        token: &[u8],
        cert_hash: [u8; 32],
        scenario: &str,
    ) -> Result<Self, String> {
        let port: u16 = addr
            .rsplit(':')
            .next()
            .and_then(|p| p.parse().ok())
            .ok_or_else(|| format!("no port in {addr}"))?;
        let host = addr.rsplit_once(':').map_or("127.0.0.1", |h| h.0);
        let link = NativeClient::connect(ClientOptions {
            wt_url: Some(format!("https://{host}:{port}{PLAY_PATH}")),
            cert_hashes: vec![cert_hash],
            ws_url: Some(format!(
                "ws://{host}:{}{}",
                port + 1,
                fate_transport::native::PLAY_WS_PATH
            )),
            wt_timeout: WT_TIMEOUT,
            join: NetPlay::join(token),
        })
        .map_err(|e| e.to_string())?;
        let sim = SimHost::new(scenario, 1).ok_or_else(|| format!("no scene {scenario}"))?;
        let now = Instant::now();
        Ok(Self {
            link: Some(link),
            net: NetPlay::new(
                usize::from(sim.players()),
                fate_core::InputFrame {
                    brake: 255,
                    buttons: fate_game::vehicle::BUTTON_HANDBRAKE,
                    ..Default::default()
                },
            ),
            host: sim,
            start: now,
            last: now,
        })
    }

    /// One frame on `input`. False once the server has closed the link.
    pub fn frame(&mut self, input: InputFrame) -> bool {
        let Some(link) = &mut self.link else {
            return false;
        };
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().max(1e-4);
        self.last = now;
        let now_us = (now - self.start).as_micros() as u64;
        let mut open = true;
        for i in link.poll() {
            match i {
                Incoming::Datagram(d) => self.net.on_datagram(&mut self.host.app, &d, now_us),
                Incoming::Event(e) => self.net.on_event(&mut self.host.app, &e),
                Incoming::Closed(_) => open = false,
            }
        }
        if !open {
            self.link = None;
            return false;
        }
        for d in self.net.frame(&mut self.host.app, now_us, dt, input) {
            link.send_datagram(&d);
        }
        true
    }
}

/// Circles with the gun held down: something to play against.
pub fn rival_input() -> InputFrame {
    InputFrame {
        throttle: 90,
        steer: 60,
        buttons: fate_game::weapons::BUTTON_FIRE,
        ..Default::default()
    }
}

/// A headless player that queues `activity` whenever somebody else waits,
/// plays the match with [`rival_input`], reads its result and queues again.
pub struct Rival {
    flow: MatchFlow,
    backend: StoreBackend<Arc<MemoryStore>>,
    activity: ActivityId,
    scenario: String,
    seat: Option<Seat>,
    /// Matches it finished, with its drops.
    pub finished: Vec<(u64, usize)>,
}

impl Rival {
    /// Signs in as `name` on `dev`'s store.
    pub fn new(dev: &DevMatch, name: &str, activity: &str) -> Result<Self, String> {
        let def = fate_game::activity::find(activity).ok_or("no such activity")?;
        let session = pollster::block_on(dev.store.sign_in(Credential::Dev {
            subject: name.into(),
            display_name: name.into(),
        }))
        .map_err(|e| e.to_string())?;
        Ok(Self {
            flow: MatchFlow::new(u128::from(now_ms())),
            backend: StoreBackend {
                store: dev.store.clone(),
                session,
            },
            activity: ActivityId::of(activity),
            scenario: def.scenario,
            seat: None,
            finished: Vec::new(),
        })
    }

    /// Its stage.
    pub fn stage(&self) -> &Stage {
        self.flow.stage()
    }

    /// One step: queue, connect, drive a frame, or read the result.
    pub fn step(&mut self, dev: &DevMatch) {
        let now = now_ms();
        if let Some(seat) = &mut self.seat {
            if !seat.frame(rival_input()) {
                self.seat = None;
                self.flow.match_over(now);
            }
            return;
        }
        match self.flow.stage().clone() {
            Stage::Idle if dev.waiting(self.activity) > 0 => {
                if let Ok(car) = self.backend.garage().map(|g| g.first().map(|v| v.id))
                    && let Some(car) = car
                    && let Err(e) = self.flow.queue(&mut self.backend, self.activity, car)
                {
                    tracing::warn!("the rival could not queue: {e}");
                }
            }
            Stage::Results(r) if r.all_arrived() => {
                self.finished.push((r.row.match_id, r.arrived.len()));
                self.flow.done();
            }
            Stage::Failed(why) => {
                tracing::warn!("the rival's match failed: {why}");
                self.flow.done();
            }
            _ => {}
        }
        if let Some(Action::Connect { addr, token, .. }) = self.flow.poll(&mut self.backend, now) {
            match Seat::join(&addr, &token, dev.cert_hash, &self.scenario) {
                Ok(s) => {
                    self.seat = Some(s);
                    self.flow.playing();
                }
                Err(e) => tracing::warn!("the rival could not connect: {e}"),
            }
        }
    }
}
