//! Online play in the client (FATE-60, FATE-61): the lobby link, and the
//! [`MatchFlow`] turned into what the menus and the vehicle picker show.
//!
//! [`Online`] holds the player's flow and their lobby. The client calls
//! [`Online::poll`] every frame; it says when to connect, and
//! [`Online::menu`] fills [`OnlineData`] for the activity list, the queue,
//! the connecting screen and the results. The vehicle picker is the garage
//! roster (FATE-98) in Pick mode, with cards from the store's garage
//! ([`Online::roster_view`]).
//!
//! [`WireLobby`] is the lobby over TCP (`fate-tools dev-match --lobby`):
//! frames of a little-endian `u32` length and a `fate_meta::wire` call,
//! answered with the encoded `Result<Reply, MetaError>`. Native only.

use fate_game::activity::ActivityDef;
use fate_meta::{ActivityId, Inventory, ItemView, VehicleId, VehicleView};
#[cfg(not(target_arch = "wasm32"))]
use fate_meta::{MatchResultRow, MetaError, RequestId, TicketStatus};
use fate_net::lobby::{Action, LobbyBackend, MatchFlow, Results, Stage};
use fate_ui::menu::{ActivityRow, DropRow, OnlineData, QueueView, ResultsView, clock};
use fate_ui::roster::{CardId, CardState, RosterMode, RosterView, VehicleCard};

/// The lobby over TCP. See the module docs.
#[cfg(not(target_arch = "wasm32"))]
pub struct WireLobby {
    stream: std::net::TcpStream,
}

#[cfg(not(target_arch = "wasm32"))]
impl WireLobby {
    /// Connects to `addr` and signs in as `name`.
    pub fn connect(addr: &str, name: &str) -> Result<Self, MetaError> {
        let stream = std::net::TcpStream::connect(addr)
            .map_err(|e| MetaError::Backend(format!("lobby {addr}: {e}")))?;
        let _ = stream.set_nodelay(true);
        let mut l = Self { stream };
        match l.call(fate_meta::wire::Call::SignIn {
            display_name: name.into(),
        })? {
            fate_meta::wire::Reply::Account(_) => Ok(l),
            other => Err(MetaError::Backend(format!("sign in: {other:?}"))),
        }
    }

    fn call(&mut self, call: fate_meta::wire::Call) -> Result<fate_meta::wire::Reply, MetaError> {
        use std::io::{Read, Write};
        let io = |e: std::io::Error| MetaError::Backend(format!("lobby: {e}"));
        let b = fate_meta::wire::encode(&call);
        self.stream
            .write_all(&(b.len() as u32).to_le_bytes())
            .map_err(io)?;
        self.stream.write_all(&b).map_err(io)?;
        let mut len = [0; 4];
        self.stream.read_exact(&mut len).map_err(io)?;
        let mut r = vec![0; u32::from_le_bytes(len) as usize];
        self.stream.read_exact(&mut r).map_err(io)?;
        fate_meta::wire::decode::<Result<fate_meta::wire::Reply, MetaError>>(&r)?
    }
}

/// Unwraps the reply variant `$v`, or says what came instead.
#[cfg(not(target_arch = "wasm32"))]
macro_rules! reply {
    ($r:expr, $v:ident) => {
        match $r? {
            fate_meta::wire::Reply::$v(x) => Ok(x),
            other => Err(MetaError::Backend(format!("unexpected reply {other:?}"))),
        }
    };
}

#[cfg(not(target_arch = "wasm32"))]
impl LobbyBackend for WireLobby {
    fn garage(&mut self) -> Result<Vec<VehicleView>, MetaError> {
        reply!(self.call(fate_meta::wire::Call::Garage), Garage)
    }
    fn enqueue(
        &mut self,
        req: RequestId,
        activity: ActivityId,
        vehicle: VehicleId,
    ) -> Result<(), MetaError> {
        reply!(
            self.call(fate_meta::wire::Call::Enqueue {
                req,
                activity,
                vehicle
            }),
            Ticket
        )
        .map(|_| ())
    }
    fn dequeue(&mut self, req: RequestId) -> Result<(), MetaError> {
        match self.call(fate_meta::wire::Call::Dequeue { req })? {
            fate_meta::wire::Reply::Unit => Ok(()),
            other => Err(MetaError::Backend(format!("unexpected reply {other:?}"))),
        }
    }
    fn ticket(&mut self) -> Result<TicketStatus, MetaError> {
        reply!(self.call(fate_meta::wire::Call::Ticket), TicketStatus)
    }
    fn match_result(&mut self, match_id: u64) -> Result<MatchResultRow, MetaError> {
        reply!(
            self.call(fate_meta::wire::Call::MatchResult { match_id }),
            MatchResult
        )
        .map(|b| *b)
    }
    fn inventory(&mut self) -> Result<Inventory, MetaError> {
        reply!(self.call(fate_meta::wire::Call::Inventory), Inventory)
    }
}

/// An item's name from its archetype: the parts' display names where the
/// UI has one, else the data key's tail.
pub fn item_name(i: &ItemView) -> String {
    let (_, catalog, _) = fate_game::meta_bridge::solo_parts();
    catalog.archetypes.get(&i.archetype).map_or_else(
        || "Unknown item".into(),
        |a| fate_ui::garage::part_name(&a.key),
    )
}

/// A material's display name from the catalogue's key and the game's
/// material data.
pub fn material_name(m: fate_meta::MaterialId) -> String {
    let (_, catalog, _) = fate_game::meta_bridge::solo_parts();
    let Some(key) = catalog.materials.get(&m).map(|d| d.key.clone()) else {
        return "Unknown material".into();
    };
    fate_game::items::MaterialDefs::builtin()
        .get(&key)
        .map_or_else(|| fate_ui::garage::part_name(&key), |d| d.name.clone())
}

/// A tier's name as the UI's rarity colours know it.
pub fn rarity_name(r: fate_meta::Rarity) -> String {
    format!("{r:?}")
}

/// A vehicle class's name: its content vehicle's, else the data key.
fn class_name(c: fate_meta::VehicleClass) -> String {
    let (_, catalog, _) = fate_game::meta_bridge::solo_parts();
    let Some(key) = catalog.vehicles.get(&c).map(|d| d.key.clone()) else {
        return "Vehicle".into();
    };
    fate_game::content::vehicle(&key).map_or_else(
        |_| fate_ui::garage::part_name(&key),
        |v| {
            format!("{:?}", v.class)
                .replace("Pickup4x4", "4×4 pickup")
                .replace("SemiTractor", "Semi tractor")
        },
    )
}

/// `1st`, `2nd`, `3rd`, `4th` …
fn ordinal(n: u16) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// The player's online state. See the module docs.
pub struct Online {
    /// The flow.
    pub flow: MatchFlow,
    lobby: Box<dyn LobbyBackend>,
    /// The activities offered: every one that reports a result.
    pub activities: Vec<ActivityDef>,
    /// The store's garage, read when the picker opens.
    pub garage: Vec<VehicleView>,
    /// The store's items then, for the vehicles' fitted parts.
    pub inventory: Option<Inventory>,
    /// The activity being queued for, by row.
    pub chosen: Option<usize>,
    /// The vehicle brought.
    pub vehicle: Option<VehicleId>,
    /// The last refusal, for the menus.
    pub message: Option<String>,
    /// When the queue started, ms (for the timer between polls).
    queued_at: Option<f64>,
    /// When a match was found, ms.
    found_at: Option<f64>,
}

impl Online {
    /// Online play through `lobby`.
    pub fn new(lobby: Box<dyn LobbyBackend>, nonce: u128) -> Self {
        Self {
            flow: MatchFlow::new(nonce),
            lobby,
            activities: fate_game::activity::library()
                .iter()
                .filter(|d| d.results.is_some())
                .cloned()
                .collect(),
            garage: Vec::new(),
            inventory: None,
            chosen: None,
            vehicle: None,
            message: None,
            queued_at: None,
            found_at: None,
        }
    }

    /// The activity row `i` was chosen: read the garage for the picker, and
    /// the roster view to open.
    pub fn pick_activity(&mut self, i: usize) -> Option<RosterView> {
        let def = self.activities.get(i)?;
        match self.lobby.garage() {
            Ok(g) => self.garage = g,
            Err(e) => {
                self.message = Some(format!("Can't read your garage: {e}"));
                return None;
            }
        }
        // The items, for each vehicle's fitted parts.
        self.inventory = self.lobby.inventory().ok();
        self.chosen = Some(i);
        Some(self.roster_view(&def.name.clone()))
    }

    /// The vehicle picker's view: one card per store vehicle that can go,
    /// with its loadout's stats, mounts and condition (the loaner's are the
    /// garage rules' loaner loadout).
    pub fn roster_view(&self, activity: &str) -> RosterView {
        let keys = fate_game::garage::store::Keys::solo();
        let empty = Inventory {
            items: Vec::new(),
            materials: Vec::new(),
            patterns: Vec::new(),
        };
        let inv = self.inventory.as_ref().unwrap_or(&empty);
        let by_id: std::collections::BTreeMap<u64, &ItemView> =
            inv.items.iter().map(|i| (i.id, i)).collect();
        let rules = fate_game::garage::GarageRules::builtin();
        let mut cards: Vec<VehicleCard> = self
            .garage
            .iter()
            .filter(|v| v.state != fate_meta::VehicleState::BrokenDown)
            .map(|v| {
                let state = match (v.state, v.loaner) {
                    (_, true) => CardState::Loaner,
                    (fate_meta::VehicleState::Ok, _) => CardState::Ready,
                    (fate_meta::VehicleState::Wrecked, _) => CardState::Wrecked,
                    (fate_meta::VehicleState::BrokenDown, _) => CardState::BrokenDown,
                };
                let loadout = if v.loaner {
                    rules.loaner.loadout(fate_game::garage::library()).ok()
                } else {
                    fate_game::garage::store::vehicle_loadout(keys, &by_id, v).ok()
                };
                match loadout {
                    Some(l) => super::garage_roster::card(CardId::Owned(v.id), &v.name, state, &l),
                    None => VehicleCard {
                        id: CardId::Owned(v.id),
                        name: v.name.clone(),
                        class: class_name(v.class),
                        state,
                        condition: 1.0,
                        stats: Vec::new(),
                        mounts: Vec::new(),
                        breakdown: None,
                        repair: None,
                    },
                }
            })
            .collect();
        // Vehicles that can go first, the loaner last.
        cards.sort_by_key(|c| match c.state {
            CardState::Ready | CardState::Locked => 0,
            CardState::Loaner => 1,
            _ => 2,
        });
        RosterView {
            mode: RosterMode::Pick {
                activity: activity.into(),
            },
            cards,
            held: (self.garage.len(), self.garage.len() as u32),
            can_assemble: false,
            message: self.message.clone(),
            repair_key: String::new(),
        }
    }

    /// A vehicle was picked: queue with it.
    pub fn queue(&mut self, vehicle: VehicleId, now_ms: f64) -> Result<(), String> {
        let def = self
            .chosen
            .and_then(|i| self.activities.get(i))
            .ok_or("no activity chosen")?;
        let activity = ActivityId::of(&def.id);
        self.flow
            .queue(&mut *self.lobby, activity, vehicle)
            .map_err(|e| format!("Can't queue: {e}"))?;
        self.vehicle = Some(vehicle);
        self.queued_at = Some(now_ms);
        self.found_at = None;
        self.message = None;
        Ok(())
    }

    /// Back from playing match `match_id` of `activity` (a page reload, on
    /// the web): wait for its result.
    #[cfg(target_arch = "wasm32")]
    pub fn resume(&mut self, activity: &str, match_id: u64, now_ms: f64) {
        self.chosen = self.activities.iter().position(|d| d.id == activity);
        self.flow.resume_reporting(match_id, now_ms as u64);
    }

    /// The chosen activity's id and scene, for a page that reloads into
    /// the match.
    #[cfg(target_arch = "wasm32")]
    pub fn chosen_activity(&self) -> Option<(String, String)> {
        let d = self.chosen.and_then(|i| self.activities.get(i))?;
        Some((d.id.clone(), d.scenario.clone()))
    }

    /// Cancel was pressed.
    pub fn cancel(&mut self) {
        if let Err(e) = self.flow.cancel(&mut *self.lobby) {
            self.message = Some(format!("Can't leave the queue now: {e}"));
        }
    }

    /// Done with the results or a failure.
    pub fn done(&mut self) {
        self.flow.done();
        self.chosen = None;
    }

    /// Asks the store what changed; returns where to connect, once.
    pub fn poll(&mut self, now_ms: f64) -> Option<Action> {
        let a = self.flow.poll(&mut *self.lobby, now_ms as u64);
        if matches!(
            self.flow.stage(),
            Stage::Starting { .. } | Stage::Ready { .. }
        ) && self.found_at.is_none()
        {
            self.found_at = Some(now_ms);
        }
        a
    }

    /// Which menu screen the flow is on: the queue, the connecting screen
    /// or the results; `None` when idle or playing.
    pub fn screen(&self) -> Option<fate_ui::menu::Screen> {
        use fate_ui::menu::Screen;
        match self.flow.stage() {
            Stage::Queued { .. } => Some(Screen::Queue),
            Stage::Starting { .. } | Stage::Ready { .. } => Some(Screen::Connecting),
            Stage::Reporting { .. } | Stage::Results(_) | Stage::Failed(_) => Some(Screen::Results),
            Stage::Idle | Stage::Playing { .. } => None,
        }
    }

    fn vehicle_name(&self) -> String {
        self.vehicle
            .and_then(|id| self.garage.iter().find(|v| v.id == id))
            .map_or_else(String::new, |v| v.name.clone())
    }

    /// What the menus show now.
    pub fn menu(&self, now_ms: f64) -> OnlineData {
        let def = self.chosen.and_then(|i| self.activities.get(i));
        let name = def.map_or_else(String::new, |d| d.name.clone());
        let connection = self.lobby.connection_status();
        let activities = self
            .activities
            .iter()
            .filter(|_| connection.is_none())
            .map(|d| {
                let players = fate_game::scenarios::make(&d.scenario).map_or(0, |s| s.players());
                let length = d.duration_s.map_or("no time limit".into(), clock);
                ActivityRow {
                    name: d.name.clone(),
                    detail: format!("{} to {players} players · {length}", d.min_players.max(1)),
                }
            })
            .collect();
        let players = def.map_or_else(String::new, |d| {
            format!("{} players to start", d.min_players.max(1))
        });
        let since = |t: Option<f64>| t.map_or(0.0, |t| ((now_ms - t) / 1000.0) as f32);
        let queue = match self.flow.stage() {
            Stage::Queued { waited_ms, .. } => Some(QueueView {
                activity: name.clone(),
                vehicle: self.vehicle_name(),
                // The store's count, carried on between polls.
                waited_s: (*waited_ms as f32 / 1000.0).max(since(self.queued_at)),
                players,
                status: "In the queue".into(),
                can_cancel: true,
            }),
            Stage::Starting { .. } => Some(QueueView {
                activity: name.clone(),
                vehicle: self.vehicle_name(),
                waited_s: since(self.found_at),
                players,
                status: "Starting the server".into(),
                can_cancel: false,
            }),
            Stage::Ready { addr, .. } => Some(QueueView {
                activity: name.clone(),
                vehicle: self.vehicle_name(),
                waited_s: since(self.found_at),
                players,
                status: format!("Joining {addr}"),
                can_cancel: false,
            }),
            _ => None,
        };
        let results = match self.flow.stage() {
            Stage::Reporting { .. } => Some(ResultsView {
                activity: name.clone(),
                waiting: true,
                ..Default::default()
            }),
            Stage::Results(r) => Some(results_view(&name, r)),
            Stage::Failed(why) => Some(ResultsView {
                activity: name.clone(),
                placement: "—".into(),
                score: why.clone(),
                ..Default::default()
            }),
            _ => None,
        };
        OnlineData {
            activities,
            queue,
            results,
            message: connection.or_else(|| self.message.clone()),
        }
    }
}

impl Drop for Online {
    fn drop(&mut self) {
        if matches!(self.flow.stage(), Stage::Queued { .. }) {
            let _ = self.flow.cancel(&mut *self.lobby);
        }
    }
}

/// The results screen's rows from a stored result.
pub fn results_view(activity: &str, r: &Results) -> ResultsView {
    let line = &r.row.line;
    let arrived: std::collections::BTreeSet<_> = r.arrived.iter().map(|i| i.id).collect();
    let placement = if line.placement == 1 && !line.completed {
        "Left early".to_string()
    } else {
        ordinal(line.placement)
    };
    let mut roles = vec![(
        capitalise(if line.role.is_empty() {
            "player"
        } else {
            &line.role
        }),
        format!("{} contribution", line.contribution),
    )];
    if line.wrecked {
        roles.push(("Wrecked".into(), "your vehicle went down".into()));
    }
    ResultsView {
        activity: activity.into(),
        waiting: false,
        placement,
        score: format!(
            "{} contribution · {}",
            line.contribution,
            clock(r.row.duration_s as f32)
        ),
        roles,
        mmr: (r.row.mmr_before, r.row.mmr_after),
        drops: r
            .row
            .receipt
            .items
            .iter()
            .map(|i| DropRow {
                name: item_name(i),
                rarity: rarity_name(i.rarity),
                arrived: arrived.contains(&i.id),
            })
            .collect(),
        materials: r
            .row
            .receipt
            .materials
            .iter()
            .map(|(m, g)| format!("{} · {}", material_name(*m), fate_ui::roster::grams(*g)))
            .collect(),
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinals_read_right() {
        let got: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 101].map(ordinal).to_vec();
        assert_eq!(
            got,
            [
                "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "101st"
            ]
        );
    }

    #[test]
    fn the_duel_is_offered_with_its_players_and_length() {
        struct Nothing;
        impl LobbyBackend for Nothing {
            fn garage(&mut self) -> Result<Vec<VehicleView>, MetaError> {
                Ok(Vec::new())
            }
            fn enqueue(
                &mut self,
                _: RequestId,
                _: ActivityId,
                _: VehicleId,
            ) -> Result<(), MetaError> {
                Ok(())
            }
            fn dequeue(&mut self, _: RequestId) -> Result<(), MetaError> {
                Ok(())
            }
            fn ticket(&mut self) -> Result<TicketStatus, MetaError> {
                Ok(TicketStatus::None)
            }
            fn match_result(&mut self, _: u64) -> Result<MatchResultRow, MetaError> {
                Err(MetaError::NotFound)
            }
            fn inventory(&mut self) -> Result<Inventory, MetaError> {
                Err(MetaError::NotFound)
            }
        }
        let o = Online::new(Box::new(Nothing), 1);
        let m = o.menu(0.0);
        let duel = m
            .activities
            .iter()
            .find(|a| a.name == "Net duel")
            .expect("the duel");
        assert_eq!(duel.detail, "2 to 2 players · 0:45");
        assert!(m.queue.is_none() && m.results.is_none());
    }

    /// The picker's cards come from the store's vehicles with their
    /// loadouts: the starter vehicle shows its class, stats and mounts.
    #[test]
    fn the_picker_shows_each_vehicles_loadout_and_stats() {
        use fate_meta::MetaStore as _;
        let (rules, catalog, roller) = fate_game::meta_bridge::solo_parts();
        let store = std::sync::Arc::new(fate_meta_memory::MemoryStore::new(
            fate_meta_memory::MemoryConfig {
                rules,
                catalog,
                roller,
                verifier: std::sync::Arc::new(fate_meta_memory::TestVerifier::default()),
                clock: std::sync::Arc::new(fate_meta_memory::SystemClock),
                seed: 1,
                allow_sandbox: false,
            },
        ));
        let session = pollster::block_on(store.sign_in(fate_meta::Credential::Dev {
            subject: "ada".into(),
            display_name: "Ada".into(),
        }))
        .expect("signs in");
        let mut o = Online::new(
            Box::new(fate_net::lobby::StoreBackend { store, session }),
            1,
        );
        let duel = o
            .activities
            .iter()
            .position(|d| d.id == "activity.net_duel")
            .expect("the duel");
        let view = o.pick_activity(duel).expect("the picker");
        let first = &view.cards[0];
        eprintln!("{first:?}");
        assert_eq!(first.state, CardState::Ready);
        assert!(!first.stats.is_empty(), "stats from the loadout");
        assert!(
            first.stats.iter().any(|(n, _)| n == "Top speed"),
            "{:?}",
            first.stats
        );
        assert!(first.condition > 0.0);
    }
}
