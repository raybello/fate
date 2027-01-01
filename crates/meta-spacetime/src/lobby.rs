//! The client's lobby on SpacetimeDB (FATE-60, FATE-99): one player's
//! connection, signed in with their saved token (or a new anonymous
//! identity), with the module's `my_ticket`, `my_items` and `my_garage`
//! views subscribed.
//!
//! [`SpacetimeLobby`] is a [`LobbyBackend`] that never blocks, so the same
//! code runs in the desktop client and in the browser (the SDK's `browser`
//! feature), where nothing may wait on the network:
//!
//! - reads (`ticket`, `inventory`, `garage`) come from the subscribed views,
//!   which the server pushes;
//! - calls (`enqueue`, `dequeue`, `match_result`) go to the `meta_call`
//!   procedure, and their answers arrive later: a refusal in
//!   [`Changes::refused`], a result for the next `match_result`;
//! - [`LobbyBackend::update`] handles the messages that came in
//!   (`frame_tick`) and says what changed.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use fate_meta::lobby::{Changes, LobbyBackend};
use fate_meta::wire::{self, Call, Reply};
use fate_meta::*;
use spacetimedb_sdk::{DbContext, Table};

use crate::module_bindings::{
    DbConnection, MyAccountTableAccess, MyGarageTableAccess, MyItemsTableAccess,
    MyMaterialsTableAccess, MyTicketTableAccess, meta_call,
};

/// What arrived since the last `update`, from the SDK's callbacks.
#[derive(Default)]
struct Inbox {
    changes: Changes,
    /// The token the server gave this connection.
    token: Option<String>,
    /// Why the connection failed or closed.
    lost: Option<String>,
    /// Answers to `match_result`, by match.
    results: BTreeMap<u64, Result<MatchResultRow, MetaError>>,
    /// The account, once `SignIn` has answered.
    account: Option<AccountView>,
    views_ready: bool,
    /// The lobby is trying to connect again.
    reconnecting: bool,
    /// [`SpacetimeLobby::disconnect`] closed it: no reconnecting.
    closed: bool,
}

impl Inbox {
    fn status(&self) -> Option<String> {
        if let Some(error) = &self.lost {
            return Some(if self.reconnecting {
                format!("Lobby unavailable ({error}); reconnecting…")
            } else {
                format!("Lobby unavailable: {error}")
            });
        }
        (self.account.is_none() || !self.views_ready).then(|| "Signing in…".into())
    }

    fn require_ready(&self) -> Result<(), MetaError> {
        self.status()
            .map_or(Ok(()), |message| Err(backend(message)))
    }
}

/// One player's lobby on SpacetimeDB. See the module docs.
pub struct SpacetimeLobby {
    conn: Arc<DbConnection>,
    inbox: Arc<Mutex<Inbox>>,
    /// `match_result` calls sent and not answered, and when (ms).
    asked: BTreeMap<u64, u64>,
    /// How to connect again when the store goes away (desktop).
    #[cfg(not(feature = "browser"))]
    retry: Retry,
}

/// The desktop lobby's way back: the same store, the saved token, and a
/// backoff between attempts. Attempts run on their own thread, so a store
/// that does not answer never stalls a frame.
#[cfg(not(feature = "browser"))]
struct Retry {
    uri: String,
    db: String,
    name: String,
    /// The token the lobby started with, until the server gives one.
    token: Option<String>,
    on_token: SharedOnToken,
    /// The wait before the next attempt.
    delay: std::time::Duration,
    next_at: Option<std::time::Instant>,
    /// An attempt's connection (or why it failed), once it has finished.
    attempt: Option<std::sync::mpsc::Receiver<Result<DbConnection, String>>>,
}

#[cfg(not(feature = "browser"))]
type SharedOnToken = Arc<Mutex<Box<dyn FnMut(&str) + Send>>>;

/// The first wait before connecting again, and the longest: the desktop's
/// lobby and the browser's (`fate-lobby-web`) back off the same way.
pub const RETRY_FIRST: std::time::Duration = std::time::Duration::from_millis(250);
/// See [`RETRY_FIRST`].
pub const RETRY_MOST: std::time::Duration = std::time::Duration::from_secs(10);

/// The wait after `delay`: doubled, up to [`RETRY_MOST`].
pub fn next_delay(delay: std::time::Duration) -> std::time::Duration {
    (delay * 2).min(RETRY_MOST)
}

/// The SQL the lobby subscribes to.
const VIEWS: [&str; 7] = [
    "SELECT * FROM my_account",
    "SELECT * FROM my_ticket",
    "SELECT * FROM my_garage",
    "SELECT * FROM my_items",
    "SELECT * FROM my_perks",
    "SELECT * FROM my_tuning",
    "SELECT * FROM my_materials",
];

/// How long a `match_result` answer may take before it is asked again, ms.
const RESEND_MS: u64 = 2_000;

fn backend(e: impl std::fmt::Display) -> MetaError {
    MetaError::Backend(e.to_string())
}

/// A callback for one connection that calls the lobby's shared one.
#[cfg(not(feature = "browser"))]
fn shared(on_token: &SharedOnToken) -> impl FnMut(&str) + Send + 'static {
    let on_token = on_token.clone();
    move |t| (on_token.lock().expect("lock"))(t)
}

impl SpacetimeLobby {
    fn builder(
        uri: &str,
        db: &str,
        token: Option<String>,
        inbox: &Arc<Mutex<Inbox>>,
        mut on_token: impl FnMut(&str) + Send + 'static,
    ) -> spacetimedb_sdk::DbConnectionBuilder<crate::module_bindings::RemoteModule> {
        let (on_ok, on_err, on_lost) = (inbox.clone(), inbox.clone(), inbox.clone());
        DbConnection::builder()
            .with_uri(uri)
            .with_database_name(db)
            .with_token(token)
            .on_connect(move |_, _identity, token| {
                on_token(token);
                on_ok.lock().expect("lock").token = Some(token.to_string());
            })
            .on_connect_error(move |_, err, _| {
                on_err.lock().expect("lock").lost = Some(err.to_string());
            })
            .on_disconnect(move |_, err, _| {
                on_lost.lock().expect("lock").lost =
                    Some(err.map_or("disconnected".into(), |e| e.to_string()));
            })
    }

    /// Connects to `db` on `uri` as the identity of `token` (a new
    /// anonymous one without), and signs in as `name` (the display name a
    /// new account gets). `on_token` gets the token to keep for next time
    /// (FATE-99) once the server gives it. Returns at once; the sign-in and
    /// the views arrive through [`LobbyBackend::update`].
    #[cfg(not(feature = "browser"))]
    pub fn connect(
        uri: &str,
        db: &str,
        token: Option<String>,
        name: &str,
        on_token: impl FnMut(&str) + Send + 'static,
    ) -> Result<Self, MetaError> {
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let on_token: SharedOnToken = Arc::new(Mutex::new(Box::new(on_token)));
        let conn = Self::builder(uri, db, token.clone(), &inbox, shared(&on_token))
            .build()
            .map_err(backend)?;
        let conn = Self::run(conn, &inbox);
        Self::wire(&conn, &inbox, name);
        Ok(Self {
            conn,
            inbox,
            asked: BTreeMap::new(),
            retry: Retry {
                uri: uri.into(),
                db: db.into(),
                name: name.into(),
                token,
                on_token,
                delay: RETRY_FIRST,
                next_at: None,
                attempt: None,
            },
        })
    }

    /// Handles the connection's messages on a thread of its own; the
    /// callbacks only fill the inbox. The SDK's `run_threaded` panics when
    /// the store goes away; this records why and stops, and
    /// [`LobbyBackend::update`] connects again.
    #[cfg(not(feature = "browser"))]
    fn run(conn: DbConnection, inbox: &Arc<Mutex<Inbox>>) -> Arc<DbConnection> {
        let conn = Arc::new(conn);
        let (messages, inbox) = (conn.clone(), inbox.clone());
        std::thread::spawn(move || {
            loop {
                if let Err(e) = messages.advance_one_message_blocking() {
                    let mut inbox = inbox.lock().expect("lock");
                    inbox.lost.get_or_insert_with(|| e.to_string());
                    return;
                }
            }
        });
        conn
    }

    /// Starts, or takes in, an attempt to connect again once the store has
    /// gone away. Each attempt signs in with the saved token, so the
    /// player comes back as the same account.
    #[cfg(not(feature = "browser"))]
    fn reconnect(&mut self) {
        let lost = {
            let mut inbox = self.inbox.lock().expect("lock");
            inbox.reconnecting = inbox.lost.is_some() && !inbox.closed;
            inbox.reconnecting
        };
        if !lost {
            return;
        }
        let now = std::time::Instant::now();
        if let Some(rx) = &self.retry.attempt {
            let Ok(result) = rx.try_recv() else {
                return;
            };
            self.retry.attempt = None;
            match result {
                Ok(conn) => {
                    {
                        let mut inbox = self.inbox.lock().expect("lock");
                        inbox.lost = None;
                        inbox.reconnecting = false;
                        inbox.account = None;
                        inbox.views_ready = false;
                        inbox.changes.ticket = true;
                        inbox.changes.garage = true;
                        inbox.changes.items = true;
                    }
                    let _ = self.conn.disconnect();
                    self.conn = Self::run(conn, &self.inbox);
                    Self::wire(&self.conn, &self.inbox, &self.retry.name);
                    self.retry.delay = RETRY_FIRST;
                    self.retry.next_at = None;
                }
                Err(e) => {
                    self.inbox.lock().expect("lock").lost = Some(e);
                    self.retry.next_at = Some(now + self.retry.delay);
                    self.retry.delay = next_delay(self.retry.delay);
                }
            }
            return;
        }
        let next = *self.retry.next_at.get_or_insert(now + self.retry.delay);
        if now < next {
            return;
        }
        let token = self.token().or_else(|| self.retry.token.clone());
        let (uri, db) = (self.retry.uri.clone(), self.retry.db.clone());
        let (inbox, on_token) = (self.inbox.clone(), shared(&self.retry.on_token));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let conn = Self::builder(&uri, &db, token, &inbox, on_token)
                .build()
                .map_err(|e| e.to_string());
            let _ = tx.send(conn);
        });
        self.retry.attempt = Some(rx);
    }

    /// [`Self::connect`] in the browser, where opening the socket is
    /// asynchronous.
    #[cfg(feature = "browser")]
    pub async fn connect(
        uri: &str,
        db: &str,
        token: Option<String>,
        name: &str,
        on_token: impl FnMut(&str) + Send + 'static,
    ) -> Result<Self, MetaError> {
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let conn = Self::builder(uri, db, token, &inbox, on_token)
            .build()
            .await
            .map_err(backend)?;
        let conn = Arc::new(conn);
        Self::wire(&conn, &inbox, name);
        Ok(Self {
            conn,
            inbox,
            asked: BTreeMap::new(),
        })
    }

    /// The table callbacks, then `SignIn`, then (once it answers) the views.
    fn wire(conn: &DbConnection, inbox: &Arc<Mutex<Inbox>>, name: &str) {
        let db = &conn.db;
        let flag = |f: fn(&mut Changes)| {
            let inbox = inbox.clone();
            move || f(&mut inbox.lock().expect("lock").changes)
        };
        let (a, b) = (flag(|c| c.ticket = true), flag(|c| c.ticket = true));
        db.my_ticket().on_insert(move |_, _| a());
        db.my_ticket().on_delete(move |_, _| b());
        let (a, b) = (flag(|c| c.items = true), flag(|c| c.items = true));
        db.my_items().on_insert(move |_, _| a());
        db.my_items().on_delete(move |_, _| b());
        let (a, b) = (flag(|c| c.garage = true), flag(|c| c.garage = true));
        db.my_garage().on_insert(move |_, _| a());
        db.my_garage().on_delete(move |_, _| b());
        let signed = inbox.clone();
        let views = inbox.clone();
        let call = wire::encode(&Call::SignIn {
            display_name: name.into(),
        });
        conn.procedures.meta_call_then(call, move |ctx, res| {
            let mut inbox = signed.lock().expect("lock");
            match decode(res) {
                Ok(Reply::Account(a)) => {
                    inbox.account = Some(a);
                    drop(inbox);
                    let applied = views.clone();
                    let failed = views.clone();
                    ctx.subscription_builder()
                        .on_applied(move |_| applied.lock().expect("lock").views_ready = true)
                        .on_error(move |_, e| {
                            failed.lock().expect("lock").lost = Some(e.to_string())
                        })
                        .subscribe(VIEWS);
                }
                Ok(other) => inbox.lost = Some(format!("sign in: {other:?}")),
                Err(e) => inbox.lost = Some(format!("sign in: {e}")),
            }
        });
    }

    /// Closes the connection; the module's `client_disconnected` reducer
    /// then takes this connection's ticket out of the queue.
    pub fn disconnect(&self) {
        self.inbox.lock().expect("lock").closed = true;
        let _ = self.conn.disconnect();
    }

    /// Why the connection is gone, if the store went away or refused it.
    /// `None` while it is up, and after [`Self::disconnect`], which is not a
    /// loss to recover from.
    pub fn lost(&self) -> Option<String> {
        let inbox = self.inbox.lock().expect("lock");
        inbox.lost.clone().filter(|_| !inbox.closed)
    }

    /// The browser's lobby is trying to connect again (`fate-lobby-web`
    /// does it, since only the page can wait for a socket): the status
    /// says so, with `failed` as the latest reason if an attempt failed.
    #[cfg(feature = "browser")]
    pub fn mark_reconnecting(&self, failed: Option<String>) {
        let mut inbox = self.inbox.lock().expect("lock");
        inbox.reconnecting = true;
        if let Some(why) = failed {
            inbox.lost = Some(why);
        }
    }

    /// The token to keep for next time, once the server has given it.
    pub fn token(&self) -> Option<String> {
        self.inbox.lock().expect("lock").token.clone()
    }

    /// The signed-in account, once `SignIn` has answered.
    pub fn account(&self) -> Option<AccountView> {
        self.inbox.lock().expect("lock").account.clone()
    }

    /// The display name the views hold, once they are in.
    pub fn display_name(&self) -> Option<String> {
        self.conn
            .db
            .my_account()
            .iter()
            .next()
            .map(|a| a.display_name)
    }

    /// Sends a call and records a refusal for the next `update`.
    fn send(&self, call: Call) {
        let inbox = self.inbox.clone();
        self.conn
            .procedures
            .meta_call_then(wire::encode(&call), move |_, res| {
                if let Err(e) = decode(res) {
                    inbox.lock().expect("lock").changes.refused = Some(e);
                }
            });
    }

    fn items(&self) -> Vec<ItemView> {
        let db = &self.conn.db;
        let mut items: Vec<ItemView> = db
            .my_items()
            .iter()
            .map(|row| crate::item_view(db, &row))
            .collect();
        items.sort_by_key(|i| i.id);
        items
    }
}

fn decode(res: Result<Vec<u8>, impl std::fmt::Display>) -> Result<Reply, MetaError> {
    let bytes = res.map_err(backend)?;
    wire::decode::<Result<Reply, MetaError>>(&bytes)?
}

/// A `my_ticket` row as the queue's status: a match id once picked, and
/// the address and token once its server is up.
fn ticket_of(t: Option<crate::module_bindings::MyTicket>, now_ms: u64) -> TicketStatus {
    match t {
        None => TicketStatus::None,
        Some(t) if t.match_id == 0 => TicketStatus::Queued {
            activity: ActivityId(t.activity),
            waited_ms: now_ms.saturating_sub(t.enqueued_ms),
        },
        Some(t) if t.token.is_empty() => TicketStatus::Starting {
            match_id: t.match_id,
        },
        Some(t) => TicketStatus::Ready {
            match_id: t.match_id,
            addr: t.addr,
            token: t.token,
        },
    }
}

fn now_ms() -> u64 {
    #[cfg(not(feature = "browser"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
    }
    #[cfg(feature = "browser")]
    {
        js_sys::Date::now() as u64
    }
}

impl LobbyBackend for SpacetimeLobby {
    fn connection_status(&self) -> Option<String> {
        self.inbox.lock().expect("lock").status()
    }

    fn garage(&mut self) -> Result<Vec<VehicleView>, MetaError> {
        self.inbox.lock().expect("lock").require_ready()?;
        let items = self.items();
        let mut vs: Vec<VehicleView> = self
            .conn
            .db
            .my_garage()
            .iter()
            .map(|v| {
                let mut fitted: Vec<(MountSlot, ItemId)> = items
                    .iter()
                    .filter_map(|i| match i.equipped_on {
                        Some((veh, slot)) if veh == v.id => Some((slot, i.id)),
                        _ => None,
                    })
                    .collect();
                fitted.sort();
                VehicleView {
                    id: v.id,
                    class: VehicleClass(v.class),
                    name: v.name,
                    frame_item: v.frame_item,
                    state: match v.state {
                        0 => VehicleState::Ok,
                        1 => VehicleState::Wrecked,
                        _ => VehicleState::BrokenDown,
                    },
                    loaner: v.loaner,
                    fitted,
                    wreck_damage: v.wreck_damage.iter().map(|d| (d.item, d.damage)).collect(),
                }
            })
            .collect();
        vs.sort_by_key(|v| (v.loaner, v.id));
        Ok(vs)
    }

    fn enqueue(
        &mut self,
        req: RequestId,
        activity: ActivityId,
        vehicle: VehicleId,
    ) -> Result<(), MetaError> {
        self.inbox.lock().expect("lock").require_ready()?;
        self.send(Call::Enqueue {
            req,
            activity,
            vehicle,
        });
        Ok(())
    }

    fn dequeue(&mut self, req: RequestId) -> Result<(), MetaError> {
        self.send(Call::Dequeue { req });
        Ok(())
    }

    fn ticket(&mut self) -> Result<TicketStatus, MetaError> {
        Ok(ticket_of(self.conn.db.my_ticket().iter().next(), now_ms()))
    }

    fn match_result(&mut self, match_id: u64) -> Result<MatchResultRow, MetaError> {
        if let Some(r) = self.inbox.lock().expect("lock").results.remove(&match_id) {
            self.asked.remove(&match_id);
            return r;
        }
        // A read: ask again when an answer is overdue (a reply can be lost).
        let now = now_ms();
        if self
            .asked
            .get(&match_id)
            .is_none_or(|t| now.saturating_sub(*t) >= RESEND_MS)
        {
            self.asked.insert(match_id, now);
            let inbox = self.inbox.clone();
            self.conn.procedures.meta_call_then(
                wire::encode(&Call::MatchResult { match_id }),
                move |_, res| {
                    let r = match decode(res) {
                        Ok(Reply::MatchResult(row)) => Ok(*row),
                        Ok(other) => Err(backend(format!("unexpected reply {other:?}"))),
                        Err(e) => Err(e),
                    };
                    inbox.lock().expect("lock").results.insert(match_id, r);
                },
            );
        }
        Err(MetaError::NotFound)
    }

    fn inventory(&mut self) -> Result<Inventory, MetaError> {
        let mut materials: Vec<MaterialStack> = self
            .conn
            .db
            .my_materials()
            .iter()
            .filter(|m| m.amount > 0)
            .map(|m| MaterialStack {
                material: MaterialId(m.material),
                amount: m.amount,
            })
            .collect();
        materials.sort_by_key(|m| m.material);
        Ok(Inventory {
            items: self.items(),
            materials,
            patterns: Vec::new(),
        })
    }

    fn update(&mut self) -> Option<Changes> {
        // In the browser the page's frame handles the messages.
        #[cfg(feature = "browser")]
        if let Err(e) = self.conn.frame_tick() {
            self.inbox.lock().expect("lock").lost = Some(e.to_string());
        }
        #[cfg(not(feature = "browser"))]
        self.reconnect();
        let mut inbox = self.inbox.lock().expect("lock");
        let mut c = std::mem::take(&mut inbox.changes);
        // A result answering (match_result) counts as news too.
        if !inbox.results.is_empty() {
            c.ticket = true;
        }
        Some(c)
    }
}

impl std::ops::Drop for SpacetimeLobby {
    fn drop(&mut self) {
        let _ = self.conn.disconnect();
    }
}

/// `my_ticket` rows read as the flow expects.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::module_bindings::MyTicket;

    #[test]
    fn queue_requires_both_sign_in_and_applied_views() {
        let mut lobby = Inbox::default();
        assert!(lobby.require_ready().is_err());
        let account = AccountView {
            id: 1,
            display_name: "Pilot".into(),
            sandbox: false,
            utilities: 0,
            selected: None,
            lineage: None,
            chips: Vec::new(),
            last_claim_tick: None,
        };
        lobby.account = Some(account.clone());
        assert!(lobby.require_ready().is_err());
        lobby.views_ready = true;
        assert!(lobby.require_ready().is_ok());

        let mut views_first = Inbox {
            views_ready: true,
            ..Inbox::default()
        };
        assert!(views_first.require_ready().is_err());
        views_first.account = Some(account);
        assert!(views_first.require_ready().is_ok());
    }

    fn row(match_id: u64, token: &[u8]) -> MyTicket {
        MyTicket {
            activity: 7,
            vehicle: 3,
            enqueued_ms: 1_000,
            match_id,
            team: 0,
            addr: "127.0.0.1:4433".into(),
            token: token.to_vec(),
        }
    }

    #[test]
    fn ticket_rows_become_queue_states() {
        assert_eq!(ticket_of(None, 0), TicketStatus::None);
        assert_eq!(
            ticket_of(Some(row(0, b"")), 4_000),
            TicketStatus::Queued {
                activity: ActivityId(7),
                waited_ms: 3_000
            }
        );
        assert_eq!(
            ticket_of(Some(row(9, b"")), 0),
            TicketStatus::Starting { match_id: 9 }
        );
        assert_eq!(
            ticket_of(Some(row(9, b"t")), 0),
            TicketStatus::Ready {
                match_id: 9,
                addr: "127.0.0.1:4433".into(),
                token: b"t".to_vec()
            }
        );
    }
}
