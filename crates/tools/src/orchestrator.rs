//! `fate-tools orchestrator` (07b §7, FATE-60): turns the queue into running
//! activity servers.
//!
//! Each [`Orchestrator::poll`] looks after the servers it started, then
//! starts one for every activity with enough players waiting. It holds no
//! state the meta store needs: one that starts again closes what it left
//! open ([`Orchestrator::recover`]).

use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use fate_game::activity::ActivityDef;
use fate_meta::{
    AccountId, ActivityId, JoinToken, MatchClaim, MatchState, MetaError, MetaStore, QueueDepth,
    SignedToken, signing, wire,
};
use fate_meta_spacetime::ServerKey;
use serde::Deserialize;

/// `data/matchmaking.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tuning {
    /// Format version (1).
    pub version: u32,
    /// Time between polls, s.
    pub poll_s: f32,
    /// Longest wait before a match starts with fewer players, s.
    pub longest_wait_s: f32,
    /// How long a join token works for a first join, s.
    pub token_life_s: f32,
    /// How long a server has to come up, s.
    pub server_start_s: f32,
    /// Pause after a server fails to start, s.
    pub retry_s: f32,
}

impl Tuning {
    /// The compiled-in file.
    pub fn load() -> Result<Self, String> {
        let t: Self = ron::from_str(include_str!("../../../data/matchmaking.ron"))
            .map_err(|e| format!("data/matchmaking.ron: {e}"))?;
        let all = [
            t.poll_s,
            t.longest_wait_s,
            t.token_life_s,
            t.server_start_s,
            t.retry_s,
        ];
        if all.iter().any(|s| !s.is_finite() || *s <= 0.0) {
            return Err("data/matchmaking.ron: times must be above 0".into());
        }
        Ok(t)
    }
}

fn ms(s: f32) -> u64 {
    (s * 1000.0) as u64
}

/// What a server is started for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// The activity's id.
    pub activity: String,
    /// The match.
    pub match_id: u64,
    /// Players on their way.
    pub players: usize,
    /// The key its join tokens are signed with.
    pub key: [u8; 32],
}

/// A machine that runs activity servers.
pub trait Machine {
    /// A server running on it.
    type Server: Server;
    /// Servers it may run at once.
    fn capacity(&self) -> usize;
    /// The `server_key` id its activity servers sign match results with
    /// (FATE-61): the store takes a result for a match only from it.
    fn server_id(&self) -> u32;
    /// Starts one.
    fn start(&mut self, launch: &Launch) -> std::io::Result<Self::Server>;
}

/// A server the orchestrator started.
pub trait Server {
    /// Where clients connect.
    fn addr(&self) -> String;
    /// Whether it answers yet.
    fn is_up(&mut self) -> bool;
    /// Whether it has exited.
    fn has_exited(&mut self) -> bool;
    /// Stops it.
    fn stop(&mut self);
}

/// Whether an activity with `min_players` starts now.
pub fn should_start(d: &QueueDepth, min_players: usize, longest_wait_ms: u64) -> bool {
    d.waiting as usize >= min_players || (d.waiting > 0 && d.oldest_ms >= longest_wait_ms)
}

/// The machine with the most room left for its size, among `(running,
/// capacity)`; the first of equals. `None` when all are full.
pub fn least_loaded(machines: &[(usize, usize)]) -> Option<usize> {
    machines
        .iter()
        .enumerate()
        .filter(|(_, (running, capacity))| running < capacity)
        // running / capacity, compared without dividing.
        .min_by(|(_, a), (_, b)| (a.0 * b.1).cmp(&(b.0 * a.1)))
        .map(|(i, _)| i)
}

/// The address of a server that is up, and its players' join tokens.
type Ready = (String, Vec<(AccountId, Vec<u8>)>);

struct Instance<S> {
    claim: MatchClaim,
    machine: usize,
    server: S,
    started_ms: u64,
    /// Made once, so that a repeated registration is the same one.
    ready: Option<Ready>,
    registered: bool,
}

/// The orchestrator of one pool of machines.
pub struct Orchestrator<'a, M: Machine> {
    store: &'a dyn MetaStore,
    key: ServerKey,
    tuning: Tuning,
    activities: Vec<ActivityDef>,
    machines: Vec<M>,
    instances: Vec<Instance<M::Server>>,
    hold_until_ms: u64,
}

impl<'a, M: Machine> Orchestrator<'a, M> {
    /// An orchestrator that signs with `key` and starts `activities`.
    pub fn new(
        store: &'a dyn MetaStore,
        key: ServerKey,
        tuning: Tuning,
        activities: Vec<ActivityDef>,
        machines: Vec<M>,
    ) -> Self {
        Self {
            store,
            key,
            tuning,
            activities,
            machines,
            instances: Vec::new(),
            hold_until_ms: 0,
        }
    }

    /// Matches starting or running.
    pub fn running(&self) -> usize {
        self.instances.len()
    }

    /// Closes the matches an earlier run left open: players whose server had
    /// not come up go back to the queue, and the others are freed.
    pub async fn recover(&self) -> Result<usize, MetaError> {
        let auth = self.key.sign(&signing::open_matches());
        let open = self.store.open_matches(&auth).await?;
        for (id, state) in &open {
            self.close(*id, *state == MatchState::Starting).await?;
        }
        Ok(open.len())
    }

    /// One round, at `now_ms` on the wall clock. After an error the next
    /// round carries on where this one stopped.
    pub async fn poll(&mut self, now_ms: u64) -> Result<(), MetaError> {
        let mut i = 0;
        while i < self.instances.len() {
            if self.look_after(i, now_ms).await? {
                i += 1;
            } else {
                self.instances.swap_remove(i);
            }
        }
        if now_ms < self.hold_until_ms {
            return Ok(());
        }
        let auth = self.key.sign(&signing::queue_depths());
        for d in self.store.queue_depths(&auth).await? {
            self.start_for(&d, now_ms).await?;
        }
        Ok(())
    }

    /// Moves instance `i` on. False when it is over.
    async fn look_after(&mut self, i: usize, now_ms: u64) -> Result<bool, MetaError> {
        let start_ms = ms(self.tuning.server_start_s);
        let x = &mut self.instances[i];
        let id = x.claim.match_id;
        if x.registered {
            if !x.server.has_exited() {
                return Ok(true);
            }
            tracing::info!(match_id = id, "match over");
            self.close(id, false).await?;
            return Ok(false);
        }
        if x.server.has_exited() || now_ms.saturating_sub(x.started_ms) > start_ms {
            tracing::warn!(match_id = id, "the server did not come up");
            x.server.stop();
            self.hold_until_ms = now_ms + ms(self.tuning.retry_s);
            self.close(id, true).await?;
            return Ok(false);
        }
        if x.ready.is_none() {
            if !x.server.is_up() {
                return Ok(true);
            }
            let exp_ms = now_ms + ms(self.tuning.token_life_s);
            let token = |p: &fate_meta::ClaimedPlayer| {
                let token = JoinToken {
                    match_id: id,
                    account: p.account,
                    vehicle: p.vehicle,
                    team: p.team,
                    exp_ms,
                    brought: p.brought.clone(),
                };
                let auth = self.key.sign(&signing::join_token(&token));
                (p.account, wire::encode(&SignedToken { token, auth }))
            };
            let tokens = x.claim.players.iter().map(token).collect();
            x.ready = Some((x.server.addr(), tokens));
        }
        if let Some((addr, tokens)) = &x.ready {
            let server_id = self.machines[x.machine].server_id();
            let auth = self
                .key
                .sign(&signing::register_instance(id, server_id, addr, tokens));
            self.store
                .register_instance(&auth, id, server_id, addr.clone(), tokens.clone())
                .await?;
            tracing::info!(match_id = id, %addr, players = tokens.len(), "match ready");
        }
        self.instances[i].registered = true;
        Ok(true)
    }

    async fn start_for(&mut self, d: &QueueDepth, now_ms: u64) -> Result<(), MetaError> {
        let Some(def) = self
            .activities
            .iter()
            .find(|a| ActivityId::of(&a.id) == d.activity)
        else {
            return Ok(());
        };
        if !should_start(d, def.min_players, ms(self.tuning.longest_wait_s)) {
            return Ok(());
        }
        let load: Vec<(usize, usize)> = self
            .machines
            .iter()
            .enumerate()
            .map(|(m, x)| {
                let running = self.instances.iter().filter(|i| i.machine == m).count();
                (running, x.capacity())
            })
            .collect();
        let Some(machine) = least_loaded(&load) else {
            tracing::warn!(activity = %def.id, waiting = d.waiting, "every machine is full");
            return Ok(());
        };
        let slots = fate_game::scenarios::make(&def.scenario).map_or(0, |s| u32::from(s.players()));
        let req = fresh_request();
        let auth = self
            .key
            .sign(&signing::claim_match(req, d.activity, slots, def.teams));
        let claim = match self
            .store
            .claim_match(req, &auth, d.activity, slots, def.teams)
            .await
        {
            Ok(c) => c,
            // They left the queue in the meantime.
            Err(MetaError::NotFound) => return Ok(()),
            Err(e) => return Err(e),
        };
        let launch = Launch {
            activity: def.id.clone(),
            match_id: claim.match_id,
            players: claim.players.len(),
            key: self.key.public(),
        };
        match self.machines[machine].start(&launch) {
            Ok(server) => {
                tracing::info!(match_id = claim.match_id, activity = %def.id, machine, "server starting");
                self.instances.push(Instance {
                    claim,
                    machine,
                    server,
                    started_ms: now_ms,
                    ready: None,
                    registered: false,
                });
            }
            Err(e) => {
                tracing::error!(match_id = claim.match_id, "starting a server: {e}");
                self.hold_until_ms = now_ms + ms(self.tuning.retry_s);
                self.close(claim.match_id, true).await?;
            }
        }
        Ok(())
    }

    async fn close(&self, id: u64, requeue: bool) -> Result<(), MetaError> {
        let auth = self.key.sign(&signing::close_match(id, requeue));
        self.store.close_match(&auth, id, requeue).await
    }
}

/// A request id no other call has: the time and this process.
fn fresh_request() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let n = N.fetch_add(1, Ordering::Relaxed);
    // The top bit is the store's own.
    (u128::from(nanos) << 63) ^ (u128::from(std::process::id()) << 24) ^ u128::from(n)
}

/// The machine the orchestrator runs on.
pub struct ThisMachine {
    /// The `fate-server-activity` binary.
    pub binary: PathBuf,
    /// The host name or address clients reach this machine at.
    pub host: String,
    /// The servers' TLS certificate and its key, PEM. Each server makes its
    /// own self-signed one when not given, which no client trusts.
    pub tls: Option<(PathBuf, PathBuf)>,
    /// The `server_key` id of the activity servers it starts.
    pub server_id: u32,
    /// The secret key file the servers sign their match reports with, and
    /// the spool they leave undelivered ones in (`--key`, `--spool`). Without
    /// it a server builds its report but cannot sign it.
    pub report: Option<(PathBuf, PathBuf)>,
    /// The meta store's address and database, where the servers deliver
    /// their reports (`--meta-url`, `--meta-db`). They only spool them when
    /// not given.
    pub store: Option<(String, String)>,
}

/// A port that is free now for QUIC, with the next one free for the WebSocket
/// fallback. The server's own bind decides.
fn free_port() -> std::io::Result<u16> {
    let mut last = std::io::Error::other("no free pair of ports");
    for _ in 0..50 {
        let udp = UdpSocket::bind("0.0.0.0:0")?;
        let port = udp.local_addr()?.port();
        let Some(next) = port.checked_add(1) else {
            continue;
        };
        match TcpListener::bind(("0.0.0.0", next)) {
            Ok(_) => return Ok(port),
            Err(e) => last = e,
        }
    }
    Err(last)
}

impl Machine for ThisMachine {
    type Server = Process;

    /// One core each, and one left for everything else.
    fn capacity(&self) -> usize {
        std::thread::available_parallelism()
            .map_or(1, |n| n.get().saturating_sub(1))
            .max(1)
    }

    fn server_id(&self) -> u32 {
        self.server_id
    }

    fn start(&mut self, launch: &Launch) -> std::io::Result<Process> {
        let port = free_port()?;
        let key: String = launch.key.iter().map(|b| format!("{b:02x}")).collect();
        let metrics = SocketAddr::from(([127, 0, 0, 1], port));
        let mut cmd = Command::new(&self.binary);
        if let Some((cert, key)) = &self.tls {
            cmd.arg("--cert").arg(cert).arg("--cert-key").arg(key);
        }
        if let Some((key, spool)) = &self.report {
            cmd.args(["--server-id", &self.server_id.to_string()])
                .arg("--key")
                .arg(key)
                .arg("--spool")
                .arg(spool);
        }
        if let Some((url, db)) = &self.store {
            cmd.args(["--meta-url", url, "--meta-db", db]);
        }
        let child = cmd
            .args(["--activity", &launch.activity])
            .args(["--match-id", &launch.match_id.to_string()])
            .args(["--players", &launch.players.to_string()])
            .args(["--orchestrator-key", &key])
            .args(["--listen", &format!("0.0.0.0:{port}")])
            // The same number over TCP, which QUIC leaves free.
            .args(["--metrics", &metrics.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()?;
        Ok(Process {
            child,
            addr: format!("{}:{port}", self.host),
            fallback: SocketAddr::from(([127, 0, 0, 1], port + 1)),
        })
    }
}

/// A server process on this machine.
pub struct Process {
    child: Child,
    addr: String,
    /// The WebSocket listener, which starts last.
    fallback: SocketAddr,
}

impl Server for Process {
    fn addr(&self) -> String {
        self.addr.clone()
    }
    fn is_up(&mut self) -> bool {
        TcpStream::connect_timeout(&self.fallback, Duration::from_millis(200)).is_ok()
    }
    fn has_exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_starts_when_enough_wait_or_one_waits_long_enough() {
        let d = |waiting, oldest_ms| QueueDepth {
            activity: ActivityId(1),
            waiting,
            oldest_ms,
        };
        assert!(!should_start(&d(7, 59_999), 8, 60_000));
        assert!(should_start(&d(8, 0), 8, 60_000));
        assert!(should_start(&d(1, 60_000), 8, 60_000));
        assert!(!should_start(&d(0, 60_000), 8, 60_000));
    }

    #[test]
    fn servers_go_where_there_is_most_room() {
        assert_eq!(least_loaded(&[(2, 4), (3, 8), (0, 0)]), Some(1));
        assert_eq!(least_loaded(&[(1, 4), (2, 8)]), Some(0));
        assert_eq!(least_loaded(&[(3, 3), (7, 7)]), None);
    }

    #[test]
    fn the_tuning_file_loads() {
        assert_eq!(Tuning::load().expect("loads").version, 1);
    }
}
