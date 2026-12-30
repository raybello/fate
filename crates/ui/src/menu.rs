//! Menus (FATE-38): title, pause, settings (graphics, audio, controls with
//! rebinding and invert-Y), inventory, workbench, garage and credits; and
//! online play (FATE-60, FATE-61): the activity list, the queue, the
//! connecting screen and the match results.
//!
//! Every screen is a list of rows with one focused row. Mouse hover moves
//! the focus and a click activates; keyboard arrows and Enter, or the
//! gamepad d-pad or left stick and A, do the same, and Escape or B goes back.
//! The menu emits [`UiEvent`]s; the client applies them.

use egui::{Align2, Pos2, Rect, Sense, Stroke, pos2, vec2};
use fate_core::visual::PresetId;

use crate::input::ActionState;
use crate::settings::{Action, Settings};
use crate::theme::Theme;

/// What the player asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum UiEvent {
    /// Start or continue the game from the title.
    Play,
    /// Start mission row `n` from the title ([`MenuData::missions`], FATE-53).
    PlayMission(usize),
    /// Join the activity server at [`MenuData::join_server`] (FATE-57).
    JoinServer,
    /// Queue for activity row `n` of [`OnlineData::activities`] (FATE-60):
    /// the client opens the vehicle picker.
    PickActivity(usize),
    /// Leave the queue.
    CancelQueue,
    /// Done with the results: back to the title.
    ResultsDone,
    /// Close the pause menu.
    Resume,
    /// Back to the title screen.
    QuitToTitle,
    /// Leave the game.
    Quit,
    /// Settings changed (apply and save).
    Settings(Settings),
    /// Start capturing the next input to rebind `Action`.
    BeginRebind(Action),
    /// Craft recipe `n` at the workbench.
    Craft(usize),
    /// Fit option `option` into garage slot `slot`.
    Fit {
        /// Slot index.
        slot: usize,
        /// Option index within the slot.
        option: usize,
    },
}

/// The screens.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Screen {
    /// The title screen.
    Title,
    /// The pause menu.
    Pause,
    /// Settings: graphics.
    Graphics,
    /// Settings: audio.
    Audio,
    /// Settings: controls and rebinding.
    Controls,
    /// The inventory.
    Inventory,
    /// The workbench.
    Workbench,
    /// The garage.
    Garage,
    /// Credits.
    Credits,
    /// Online play: the activities to queue for (FATE-60).
    Online,
    /// Waiting for a match, with the time and Cancel.
    Queue,
    /// A match is found: the server starts and the client connects.
    Connecting,
    /// The last match's result and drops (FATE-61).
    Results,
}

/// An activity to queue for.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ActivityRow {
    /// Its name.
    pub name: String,
    /// Players and length, as shown.
    pub detail: String,
}

/// Where the player is between the title and a match.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct QueueView {
    /// The activity's name.
    pub activity: String,
    /// The vehicle brought.
    pub vehicle: String,
    /// Time waited so far, s.
    pub waited_s: f32,
    /// How many players the match needs.
    pub players: String,
    /// The line under the title (`Starting the server`, an address).
    pub status: String,
    /// Cancel is still possible (only before a match is found).
    pub can_cancel: bool,
}

/// One drop on the results screen.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DropRow {
    /// The item's name.
    pub name: String,
    /// Its tier.
    pub rarity: String,
    /// It is in the inventory (`my_items`) already.
    pub arrived: bool,
}

/// The last match's result.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ResultsView {
    /// The activity's name.
    pub activity: String,
    /// Still waiting for the server's report (the rows below are empty).
    pub waiting: bool,
    /// `1st of 2`, `Tied 1st`.
    pub placement: String,
    /// The score line: contribution and how long the match ran.
    pub score: String,
    /// (role, what it earned), one row each.
    pub roles: Vec<(String, String)>,
    /// Rating before and after.
    pub mmr: (i32, i32),
    /// The drops, in the receipt's order.
    pub drops: Vec<DropRow>,
    /// Materials, as shown (`Scrap steel 400 g`).
    pub materials: Vec<String>,
}

/// Online play, when the client has a lobby (FATE-60).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct OnlineData {
    /// The activities to queue for.
    pub activities: Vec<ActivityRow>,
    /// The queue and the connection, while there is one.
    pub queue: Option<QueueView>,
    /// The last match's result.
    pub results: Option<ResultsView>,
    /// A one-line message (the last refusal).
    pub message: Option<String>,
}

/// `m:ss`.
pub fn clock(s: f32) -> String {
    let s = s.max(0.0) as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

/// One owned item.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemRow {
    /// Name.
    pub name: String,
    /// Count or mass, as shown.
    pub amount: String,
    /// Rarity tier.
    pub rarity: String,
}

/// One workbench recipe.
#[derive(Clone, Debug, PartialEq)]
pub struct RecipeRow {
    /// Output name.
    pub name: String,
    /// Output rarity.
    pub rarity: String,
    /// (material, owned, needed).
    pub inputs: Vec<(String, u32, u32)>,
}

/// One part that could go in a garage slot, with its stat changes.
#[derive(Clone, Debug, PartialEq)]
pub struct FitOption {
    /// Part name.
    pub name: String,
    /// Rarity tier.
    pub rarity: String,
    /// (stat, change on the 0–100 scale) against what is fitted.
    pub deltas: Vec<(String, f32)>,
}

/// One garage slot.
#[derive(Clone, Debug, PartialEq)]
pub struct GarageSlot {
    /// Slot name (Tyres, Engine, ...).
    pub slot: String,
    /// What is fitted.
    pub fitted: String,
    /// What could be fitted instead.
    pub options: Vec<FitOption>,
}

/// Data the menus show; the client fills it from the game.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MenuData {
    /// Inventory rows.
    pub items: Vec<ItemRow>,
    /// Workbench recipes.
    pub recipes: Vec<RecipeRow>,
    /// Garage slots.
    pub garage: Vec<GarageSlot>,
    /// Vehicle stats (name, 0–100) for the garage.
    pub stats: Vec<(String, f32)>,
    /// Credits: (asset, author, licence).
    pub credits: Vec<(String, String, String)>,
    /// A save exists (the title shows Continue).
    pub can_continue: bool,
    /// The title's mission rows, under Continue (playtest builds, FATE-53).
    pub missions: Vec<String>,
    /// An activity server to join from the title (FATE-57), as shown.
    pub join_server: Option<String>,
    /// Online play (FATE-60): the title shows Play online.
    pub online: Option<OnlineData>,
    /// The title's wordmark (`assets/ui/logo_fate.png`), once registered.
    pub logo: Option<egui::TextureId>,
    /// The title's backdrop (`assets/ui/title_bg.png`), once registered.
    pub backdrop: Option<egui::TextureId>,
}

/// Menu state between frames.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuState {
    /// Screens, the current one last. Empty when no menu is open.
    pub stack: Vec<Screen>,
    /// Focused row on the current screen.
    pub focus: usize,
    /// The action waiting for a new input, during a rebind.
    pub rebinding: Option<Action>,
    /// Garage: the slot whose options are expanded.
    pub open_slot: Option<usize>,
    /// Scroll offset in rows on long lists.
    pub scroll: usize,
}

impl Default for MenuState {
    fn default() -> Self {
        Self::title()
    }
}

/// One row.
struct Row {
    label: String,
    value: Option<String>,
    kind: RowKind,
    /// Rarity tier: the label takes its colour.
    rarity: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum RowKind {
    Go(Screen),
    Back,
    Event(UiEvent),
    Preset(PresetId),
    Slider(u8),
    Toggle,
    Rebind(Action),
    Info,
    Slot(usize),
    FitOption(usize, usize),
}

fn row(label: impl Into<String>, kind: RowKind) -> Row {
    Row {
        label: label.into(),
        value: None,
        kind,
        rarity: None,
    }
}

impl MenuState {
    /// The title screen.
    pub fn title() -> Self {
        Self {
            stack: vec![Screen::Title],
            focus: 0,
            rebinding: None,
            open_slot: None,
            scroll: 0,
        }
    }

    /// No menu open (playing).
    pub fn closed() -> Self {
        Self {
            stack: Vec::new(),
            ..Self::title()
        }
    }

    /// Whether a menu is open (input goes to the menu, not the vehicle).
    pub fn is_open(&self) -> bool {
        !self.stack.is_empty()
    }

    /// The current screen.
    pub fn screen(&self) -> Option<Screen> {
        self.stack.last().copied()
    }

    /// Opens `s` on top of whatever is open.
    pub fn open(&mut self, s: Screen) {
        self.stack.push(s);
        self.focus = 0;
        self.scroll = 0;
    }

    fn back(&mut self) -> Option<UiEvent> {
        let top = self.stack.pop();
        self.focus = 0;
        self.scroll = 0;
        self.open_slot = None;
        match (top, self.stack.is_empty()) {
            (Some(Screen::Pause), true) => Some(UiEvent::Resume),
            (Some(Screen::Title), _) => {
                self.stack.push(Screen::Title);
                None
            }
            (Some(Screen::Inventory | Screen::Workbench | Screen::Garage), true) => {
                Some(UiEvent::Resume)
            }
            // The queue and the connection are the client's to end: Back is
            // Cancel while it can be, and the screens stay.
            (Some(s @ (Screen::Queue | Screen::Connecting)), _) => {
                self.stack.push(s);
                (s == Screen::Queue).then_some(UiEvent::CancelQueue)
            }
            (Some(Screen::Results), _) => {
                self.stack.push(Screen::Results);
                Some(UiEvent::ResultsDone)
            }
            _ => None,
        }
    }

    fn rows(&self, s: &Settings, data: &MenuData) -> (String, Vec<Row>) {
        match self.screen().unwrap_or(Screen::Title) {
            Screen::Title => {
                // Continue stays first, the focused default.
                let mut rows = vec![row(
                    if data.can_continue {
                        "Continue"
                    } else {
                        "New game"
                    },
                    RowKind::Event(UiEvent::Play),
                )];
                rows.extend(
                    data.missions
                        .iter()
                        .enumerate()
                        .map(|(i, m)| row(m, RowKind::Event(UiEvent::PlayMission(i)))),
                );
                if data.online.is_some() {
                    rows.push(row("Play online", RowKind::Go(Screen::Online)));
                }
                if let Some(addr) = &data.join_server {
                    rows.push(row(
                        format!("Join server · {addr}"),
                        RowKind::Event(UiEvent::JoinServer),
                    ));
                }
                rows.push(row("Settings", RowKind::Go(Screen::Graphics)));
                rows.push(row("Credits", RowKind::Go(Screen::Credits)));
                rows.push(row("Quit", RowKind::Event(UiEvent::Quit)));
                (String::new(), rows)
            }
            Screen::Pause => (
                "Paused".into(),
                vec![
                    row("Resume", RowKind::Back),
                    row("Inventory", RowKind::Go(Screen::Inventory)),
                    row("Garage", RowKind::Go(Screen::Garage)),
                    row("Settings", RowKind::Go(Screen::Graphics)),
                    row("Quit to title", RowKind::Event(UiEvent::QuitToTitle)),
                ],
            ),
            Screen::Graphics => {
                let mut rows = settings_tabs();
                for id in PresetId::ALL {
                    let mut r = row(format!("Preset: {}", id.name()), RowKind::Preset(id));
                    r.value = Some(if s.graphics == id {
                        "●".into()
                    } else {
                        "○".into()
                    });
                    rows.push(r);
                }
                rows.push(row("Back", RowKind::Back));
                ("Settings · Graphics".into(), rows)
            }
            Screen::Audio => {
                let mut rows = settings_tabs();
                for (i, (name, v)) in [
                    ("Master volume", s.master_volume),
                    ("Music", s.music_volume),
                    ("Effects", s.effects_volume),
                ]
                .into_iter()
                .enumerate()
                {
                    let mut r = row(name, RowKind::Slider(i as u8));
                    r.value = Some(format!("{:.0}%", v * 100.0));
                    rows.push(r);
                }
                rows.push(row("Back", RowKind::Back));
                ("Settings · Audio".into(), rows)
            }
            Screen::Controls => {
                let mut rows = settings_tabs();
                let mut inv = row("Invert camera Y", RowKind::Toggle);
                inv.value = Some(if s.invert_y {
                    "On".into()
                } else {
                    "Off".into()
                });
                rows.push(inv);
                let mut sens = row("Mouse sensitivity", RowKind::Slider(3));
                sens.value = Some(format!("{:.1}", s.mouse_sensitivity * 1000.0));
                rows.push(sens);
                let mut curve = row("Steering curve", RowKind::Slider(4));
                curve.value = Some(format!("{:.1}", s.steer_curve));
                rows.push(curve);
                for a in Action::PLAYER {
                    let mut r = row(a.label(), RowKind::Rebind(a));
                    r.value = Some(if self.rebinding == Some(a) {
                        "press a key or button…".into()
                    } else {
                        s.inputs(a)
                            .iter()
                            .map(|i| i.label())
                            .collect::<Vec<_>>()
                            .join("  /  ")
                    });
                    rows.push(r);
                }
                rows.push(row("Back", RowKind::Back));
                ("Settings · Controls".into(), rows)
            }
            Screen::Inventory => {
                let mut rows: Vec<Row> = data
                    .items
                    .iter()
                    .map(|it| {
                        let mut r = row(&it.name, RowKind::Info);
                        r.value = Some(it.amount.clone());
                        r.rarity = Some(it.rarity.clone());
                        r
                    })
                    .collect();
                if rows.is_empty() {
                    rows.push(row(
                        "Nothing yet. Scavenge wrecks to fill it.",
                        RowKind::Info,
                    ));
                }
                rows.push(row("Back", RowKind::Back));
                ("Inventory".into(), rows)
            }
            Screen::Workbench => {
                let mut rows: Vec<Row> = data
                    .recipes
                    .iter()
                    .enumerate()
                    .map(|(i, rc)| {
                        let ok = rc.inputs.iter().all(|(_, have, need)| have >= need);
                        let mut r = row(&rc.name, RowKind::Event(UiEvent::Craft(i)));
                        r.rarity = Some(rc.rarity.clone());
                        r.value = Some(
                            rc.inputs
                                .iter()
                                .map(|(m, have, need)| format!("{m} {have}/{need}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                                + if ok { "" } else { "  (missing)" },
                        );
                        r
                    })
                    .collect();
                rows.push(row("Back", RowKind::Back));
                ("Workbench".into(), rows)
            }
            Screen::Garage => {
                let mut rows = Vec::new();
                for (i, g) in data.garage.iter().enumerate() {
                    let mut r = row(&g.slot, RowKind::Slot(i));
                    r.value = Some(g.fitted.clone());
                    rows.push(r);
                    if self.open_slot == Some(i) {
                        for (k, o) in g.options.iter().enumerate() {
                            let mut r = row(format!("    {}", o.name), RowKind::FitOption(i, k));
                            r.rarity = Some(o.rarity.clone());
                            r.value = Some(
                                o.deltas
                                    .iter()
                                    .map(|(n, d)| format!("{n} {d:+.0}"))
                                    .collect::<Vec<_>>()
                                    .join("  "),
                            );
                            rows.push(r);
                        }
                    }
                }
                rows.push(row("Back", RowKind::Back));
                ("Garage".into(), rows)
            }
            Screen::Online => {
                let online = data.online.clone().unwrap_or_default();
                let mut rows: Vec<Row> = online
                    .activities
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        let mut r = row(&a.name, RowKind::Event(UiEvent::PickActivity(i)));
                        r.value = Some(a.detail.clone());
                        r
                    })
                    .collect();
                if rows.is_empty() {
                    rows.push(row("No activities are open", RowKind::Info));
                }
                if let Some(m) = &online.message {
                    rows.push(row(m, RowKind::Info));
                }
                rows.push(row("Back", RowKind::Back));
                ("Play online".into(), rows)
            }
            Screen::Queue | Screen::Connecting => {
                let q = data
                    .online
                    .as_ref()
                    .and_then(|o| o.queue.clone())
                    .unwrap_or_default();
                let connecting = self.screen() == Some(Screen::Connecting);
                let mut head = row(
                    if connecting {
                        "Match found"
                    } else {
                        "Searching for players"
                    },
                    RowKind::Info,
                );
                head.value = Some(clock(q.waited_s));
                let mut rows = vec![head];
                let mut status = row(&q.status, RowKind::Info);
                status.value = Some(q.players.clone());
                rows.push(status);
                let mut v = row("Vehicle", RowKind::Info);
                v.value = Some(q.vehicle.clone());
                rows.push(v);
                if q.can_cancel && !connecting {
                    rows.push(row("Cancel", RowKind::Event(UiEvent::CancelQueue)));
                }
                let title = if connecting {
                    format!("{} · Connecting", q.activity)
                } else {
                    format!("{} · Queue", q.activity)
                };
                (title, rows)
            }
            Screen::Results => {
                let r = data
                    .online
                    .as_ref()
                    .and_then(|o| o.results.clone())
                    .unwrap_or_default();
                let mut rows = Vec::new();
                let info = |l: &str, v: String| {
                    let mut x = row(l, RowKind::Info);
                    x.value = Some(v);
                    x
                };
                if r.waiting {
                    rows.push(info("Waiting for the server's report", "…".into()));
                } else {
                    rows.push(info("Placement", r.placement.clone()));
                    rows.push(info("Score", r.score.clone()));
                    for (role, earned) in &r.roles {
                        rows.push(info(&format!("Role · {role}"), earned.clone()));
                    }
                    let (a, b) = r.mmr;
                    rows.push(info("Rating", format!("{a} → {b} ({:+})", b - a)));
                    let drops = if r.drops.is_empty() {
                        format!("{} materials", r.materials.len())
                    } else {
                        format!(
                            "{} of {} items in your inventory",
                            r.drops.iter().filter(|d| d.arrived).count(),
                            r.drops.len()
                        )
                    };
                    rows.push(info("Drops", drops));
                    for d in &r.drops {
                        let mut x = row(format!("    {}", d.name), RowKind::Info);
                        x.rarity = Some(d.rarity.clone());
                        x.value = Some(if d.arrived {
                            d.rarity.clone()
                        } else {
                            "on its way…".into()
                        });
                        rows.push(x);
                    }
                    for m in &r.materials {
                        rows.push(row(format!("    {m}"), RowKind::Info));
                    }
                }
                rows.push(row("Continue", RowKind::Event(UiEvent::ResultsDone)));
                (format!("{} · Results", r.activity), rows)
            }
            Screen::Credits => {
                let mut rows: Vec<Row> = data
                    .credits
                    .iter()
                    .map(|(a, by, lic)| {
                        let mut r = row(a, RowKind::Info);
                        r.value = Some(format!("{by} · {lic}"));
                        r
                    })
                    .collect();
                rows.push(row("Back", RowKind::Back));
                ("Credits".into(), rows)
            }
        }
    }

    fn activate(&mut self, kind: RowKind, s: &mut Settings, out: &mut Vec<UiEvent>) {
        match kind {
            RowKind::Go(sc) => {
                // Settings tabs replace each other rather than stacking.
                let tab =
                    |x: Screen| matches!(x, Screen::Graphics | Screen::Audio | Screen::Controls);
                if tab(sc) && self.screen().is_some_and(tab) {
                    self.stack.pop();
                }
                self.open(sc);
            }
            RowKind::Back => out.extend(self.back()),
            RowKind::Event(e) => {
                if matches!(
                    e,
                    UiEvent::Play | UiEvent::PlayMission(_) | UiEvent::JoinServer
                ) {
                    self.stack.clear();
                }
                if matches!(e, UiEvent::QuitToTitle | UiEvent::ResultsDone) {
                    *self = Self::title();
                }
                out.push(e);
            }
            RowKind::Preset(id) => {
                s.graphics = id;
                out.push(UiEvent::Settings(s.clone()));
            }
            RowKind::Toggle => {
                s.invert_y = !s.invert_y;
                out.push(UiEvent::Settings(s.clone()));
            }
            RowKind::Rebind(a) => {
                self.rebinding = Some(a);
                out.push(UiEvent::BeginRebind(a));
            }
            RowKind::Slot(i) => {
                self.open_slot = if self.open_slot == Some(i) {
                    None
                } else {
                    Some(i)
                };
            }
            RowKind::FitOption(slot, option) => {
                out.push(UiEvent::Fit { slot, option });
                self.open_slot = None;
            }
            RowKind::Slider(_) | RowKind::Info => {}
        }
    }

    fn nudge(&self, kind: &RowKind, s: &mut Settings, dir: f32, out: &mut Vec<UiEvent>) {
        if let RowKind::Slider(i) = kind {
            match i {
                0 => s.master_volume = (s.master_volume + dir * 0.05).clamp(0.0, 1.0),
                1 => s.music_volume = (s.music_volume + dir * 0.05).clamp(0.0, 1.0),
                2 => s.effects_volume = (s.effects_volume + dir * 0.05).clamp(0.0, 1.0),
                3 => s.mouse_sensitivity = (s.mouse_sensitivity + dir * 0.0005).clamp(0.0005, 0.02),
                _ => s.steer_curve = (s.steer_curve + dir * 0.1).clamp(1.0, 3.0),
            }
            out.push(UiEvent::Settings(s.clone()));
        }
    }

    /// Cancels a rebind (Esc while capturing).
    pub fn cancel_rebind(&mut self) {
        self.rebinding = None;
    }

    /// Finishes a rebind with the captured input.
    pub fn finish_rebind(
        &mut self,
        s: &mut Settings,
        input: crate::settings::Input,
    ) -> Option<UiEvent> {
        let a = self.rebinding.take()?;
        s.rebind(a, input);
        Some(UiEvent::Settings(s.clone()))
    }

    /// Handles input and draws the open menu. Returns the events.
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        actions: &ActionState,
        s: &mut Settings,
        data: &MenuData,
        t: &Theme,
    ) -> Vec<UiEvent> {
        let mut out = Vec::new();
        if !self.is_open() {
            return out;
        }
        let (title, rows) = self.rows(s, data);
        let n = rows.len();
        self.focus = self.focus.min(n.saturating_sub(1));
        if self.rebinding.is_none() {
            let pressed = |a: Action| actions.pressed.contains(&a);
            if pressed(Action::MenuDown) {
                self.focus = (self.focus + 1) % n;
            }
            if pressed(Action::MenuUp) {
                self.focus = (self.focus + n - 1) % n;
            }
            if pressed(Action::MenuLeft) {
                self.nudge(&rows[self.focus].kind, s, -1.0, &mut out);
            }
            if pressed(Action::MenuRight) {
                self.nudge(&rows[self.focus].kind, s, 1.0, &mut out);
            }
            if pressed(Action::MenuAccept) {
                self.activate(rows[self.focus].kind.clone(), s, &mut out);
            } else if pressed(Action::MenuBack) {
                out.extend(self.back());
            }
        }
        let screen = ctx.content_rect();
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("fate-menu"));
        let p = ctx.layer_painter(layer);
        let is_title = self.screen() == Some(Screen::Title);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let backdrop = data.backdrop.filter(|_| is_title);
        if let Some(tex) = backdrop {
            // The backdrop covers the screen (cropped to keep its aspect);
            // its dark left third sits under the menu column.
            let aspect = 16.0 / 9.0;
            let (w, h) = (screen.width(), screen.height());
            let size = if w / h > aspect {
                vec2(w, w / aspect)
            } else {
                vec2(h * aspect, h)
            };
            p.image(
                tex,
                Rect::from_center_size(screen.center(), size),
                uv,
                egui::Color32::WHITE,
            );
        }
        p.rect_filled(
            screen,
            0.0,
            Theme::fade(
                egui::Color32::from_rgb(4, 7, 11),
                match (is_title, backdrop.is_some()) {
                    (true, true) => 0.25,
                    (true, false) => 0.92,
                    _ => 0.72,
                },
            ),
        );
        let m = t.px(t.file.margin * 2.5);
        let list_w = match self.screen() {
            Some(Screen::Title | Screen::Pause) => 520.0,
            Some(Screen::Garage | Screen::Inventory | Screen::Workbench) => 640.0,
            Some(Screen::Credits) => 1040.0,
            _ => 820.0,
        };
        let w = (screen.width() - 2.0 * m).min(t.px(list_w));
        // A darker column behind the list keeps it readable over any scene;
        // a thin rule closes it on the right.
        let column = Rect::from_min_max(
            screen.min,
            pos2(screen.left() + m + w + t.px(24.0), screen.bottom()),
        );
        p.rect_filled(
            column,
            0.0,
            Theme::fade(crate::theme::hex(&t.file.panel), 0.84),
        );
        p.line_segment(
            [column.right_top(), column.right_bottom()],
            Stroke::new(t.px(1.0).max(1.0), t.rule),
        );
        let mut y = screen.top() + m;
        if is_title {
            match data.logo {
                // The wordmark from the image worker (4:1).
                Some(tex) => {
                    let w = t.px(440.0).min(w);
                    p.image(
                        tex,
                        Rect::from_min_size(pos2(screen.left() + m, y), vec2(w, w / 4.0)),
                        uv,
                        egui::Color32::WHITE,
                    );
                    y += w / 4.0 + t.px(10.0);
                }
                // A text wordmark until it is delivered.
                None => {
                    p.text(
                        pos2(screen.left() + m, y),
                        Align2::LEFT_TOP,
                        "FATE",
                        egui::FontId::new(t.px(96.0), egui::FontFamily::Name("semibold".into())),
                        t.text,
                    );
                    y += t.px(120.0);
                }
            }
            p.line_segment(
                [
                    pos2(screen.left() + m, y),
                    pos2(screen.left() + m + t.px(220.0), y),
                ],
                Stroke::new(t.px(2.0), t.cyan),
            );
            y += t.px(28.0);
        } else {
            t.label(&p, pos2(screen.left() + m, y), &title, t.dim);
            y += t.px(40.0);
        }
        let row_h = t.px(38.0);
        let visible = ((screen.bottom() - m - y) / row_h).floor().max(1.0) as usize;
        let list_top = y;
        if self.focus < self.scroll {
            self.scroll = self.focus;
        }
        if self.focus >= self.scroll + visible {
            self.scroll = self.focus + 1 - visible;
        }
        let mut clicked = None;
        let mut nudged = None;
        for (i, r) in rows.iter().enumerate().skip(self.scroll).take(visible) {
            let rect = Rect::from_min_size(pos2(screen.left() + m, y), vec2(w, row_h - t.px(4.0)));
            let resp = egui::Area::new(egui::Id::unique(("fate-menu-row", i)))
                .order(egui::Order::Foreground)
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    ui.allocate_rect(
                        Rect::from_min_size(Pos2::ZERO + rect.min.to_vec2(), rect.size()),
                        Sense::click(),
                    )
                })
                .inner;
            if resp.hovered() && self.rebinding.is_none() {
                self.focus = i;
            }
            if resp.clicked() && self.rebinding.is_none() {
                clicked = Some(i);
            }
            if resp.secondary_clicked() {
                nudged = Some((i, -1.0));
            }
            let focused = self.focus == i;
            if focused {
                t.panel(&p, rect);
                p.line_segment(
                    [rect.left_top(), rect.left_bottom()],
                    Stroke::new(t.px(3.0), t.cyan),
                );
            }
            let colour = match (&r.kind, &r.rarity) {
                (_, Some(tier)) if focused => t.rarity(tier),
                (_, Some(tier)) => Theme::fade(t.rarity(tier), 0.85),
                (RowKind::Info, None) => t.dim,
                _ if focused => t.text,
                _ => Theme::fade(t.text, 0.78),
            };
            p.text(
                pos2(rect.left() + t.px(16.0), rect.center().y),
                Align2::LEFT_CENTER,
                &r.label,
                if is_title { t.title() } else { t.body() },
                colour,
            );
            if let Some(v) = &r.value {
                let vc = if self.rebinding.is_some() && focused {
                    t.cyan
                } else {
                    Theme::fade(t.text, 0.72)
                };
                p.text(
                    pos2(rect.right() - t.px(16.0), rect.center().y),
                    Align2::RIGHT_CENTER,
                    v,
                    t.small(),
                    vc,
                );
            }
            y += row_h;
        }
        // A scroll track when the list is longer than the screen.
        if n > visible {
            let track = Rect::from_min_size(
                pos2(screen.left() + m + w + t.px(8.0), list_top),
                vec2(t.px(3.0), visible as f32 * row_h),
            );
            p.rect_filled(track, 0.0, Theme::fade(t.text, 0.12));
            let h = track.height() * visible as f32 / n as f32;
            let top = track.top() + track.height() * self.scroll as f32 / n as f32;
            p.rect_filled(
                Rect::from_min_size(pos2(track.left(), top), vec2(track.width(), h)),
                0.0,
                t.cyan,
            );
        }
        if let Some(i) = clicked {
            self.focus = i;
            // Sliders step right on click; right-click steps left.
            if matches!(rows[i].kind, RowKind::Slider(_)) {
                self.nudge(&rows[i].kind, s, 1.0, &mut out);
            } else {
                self.activate(rows[i].kind.clone(), s, &mut out);
            }
        }
        if let Some((i, d)) = nudged {
            self.nudge(&rows[i].kind, s, d, &mut out);
        }
        // Garage: the vehicle's stats beside the list, with the focused
        // option's change shown in colour.
        if self.screen() == Some(Screen::Garage) && !data.stats.is_empty() {
            let focused_deltas: Vec<(String, f32)> = match rows.get(self.focus).map(|r| &r.kind) {
                Some(RowKind::FitOption(sl, op)) => data.garage[*sl].options[*op].deltas.clone(),
                _ => Vec::new(),
            };
            let x = screen.left() + m + w + t.px(32.0);
            let sw = (screen.right() - m - x).max(t.px(200.0));
            let r = Rect::from_min_size(
                pos2(x, screen.top() + m + t.px(40.0)),
                vec2(sw, t.px(30.0) + data.stats.len() as f32 * t.px(30.0)),
            );
            t.panel(&p, r);
            t.label(&p, r.min + vec2(t.px(12.0), t.px(8.0)), "Stats", t.dim);
            for (i, (name, v)) in data.stats.iter().enumerate() {
                let yy = r.top() + t.px(36.0) + i as f32 * t.px(30.0);
                p.text(
                    pos2(r.left() + t.px(12.0), yy),
                    Align2::LEFT_CENTER,
                    name,
                    t.small(),
                    t.text,
                );
                let bar = Rect::from_min_size(
                    pos2(r.left() + t.px(110.0), yy - t.px(3.0)),
                    vec2(sw - t.px(170.0), t.px(6.0)),
                );
                t.bar(&p, bar, v / 100.0, t.text);
                if let Some((_, d)) = focused_deltas.iter().find(|(n, _)| n == name) {
                    let c = if *d >= 0.0 { t.good } else { t.danger };
                    let from = bar.left() + bar.width() * (v / 100.0).clamp(0.0, 1.0);
                    let to = bar.left() + bar.width() * ((v + d) / 100.0).clamp(0.0, 1.0);
                    p.rect_filled(
                        Rect::from_x_y_ranges(from.min(to)..=from.max(to), bar.y_range()),
                        0.0,
                        c,
                    );
                    p.text(
                        pos2(r.right() - t.px(12.0), yy),
                        Align2::RIGHT_CENTER,
                        format!("{d:+.0}"),
                        t.small(),
                        c,
                    );
                }
            }
        }
        // Button hints along the bottom.
        let hint = if actions_using_pad(actions) {
            "Ⓐ select   Ⓑ back   ◀ ▶ adjust"
        } else {
            "Enter select   Esc back   ← → adjust"
        };
        p.text(
            pos2(screen.left() + m, screen.bottom() - t.px(t.file.margin)),
            Align2::LEFT_BOTTOM,
            hint,
            t.small(),
            t.dim,
        );
        out
    }
}

fn actions_using_pad(_a: &ActionState) -> bool {
    false
}

fn settings_tabs() -> Vec<Row> {
    vec![
        row("Graphics", RowKind::Go(Screen::Graphics)),
        row("Audio", RowKind::Go(Screen::Audio)),
        row("Controls", RowKind::Go(Screen::Controls)),
    ]
}

/// The credits rows `(title, author, licence)` from the asset table of
/// `assets/CREDITS.md` (FATE-96's format), with Markdown links reduced to
/// their text. In the author cell a parenthesised profile link, as in
/// `Randonavt ([sketchfab.com/Randonavt](…))`, is dropped, so every author's
/// name fits the row (FATE-116).
pub fn credits_from_markdown(md: &str) -> Vec<(String, String, String)> {
    // `name ([text](url))` → `name`.
    fn names(cell: &str) -> String {
        let mut out = String::new();
        let mut rest = cell;
        while let Some(open) = rest.find(" ([") {
            let Some(close) = rest[open..].find("))") else {
                break;
            };
            out.push_str(&rest[..open]);
            rest = &rest[open + close + 2..];
        }
        out.push_str(rest);
        out
    }
    fn plain(cell: &str) -> String {
        let mut out = String::new();
        let mut rest = cell.trim();
        while let Some(open) = rest.find('[') {
            let Some(mid) = rest[open..].find("](") else {
                break;
            };
            let Some(close) = rest[open + mid..].find(')') else {
                break;
            };
            out.push_str(&rest[..open]);
            out.push_str(&rest[open + 1..open + mid]);
            rest = &rest[open + mid + close + 1..];
        }
        out.push_str(rest);
        out.replace('`', "")
    }
    // The menu row's width: cut long cells at a word, with an ellipsis.
    fn short(s: &str, max: usize) -> String {
        if s.chars().count() <= max {
            return s.to_string();
        }
        let cut: String = s.chars().take(max).collect();
        let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(a, _)| a);
        format!("{}…", cut.trim_end_matches([',', ':', ';']))
    }
    let Some(start) = md.find("## Assets") else {
        return Vec::new();
    };
    md[start..]
        .lines()
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .skip(2)
        .filter_map(|l| {
            let cells: Vec<&str> = l.trim_matches('|').split(" | ").collect();
            (cells.len() >= 4).then(|| {
                (
                    short(&plain(cells[1]), 48),
                    short(&plain(&names(cells[2])), 48),
                    plain(cells[3]),
                )
            })
        })
        .collect()
}

/// Menu data full of representative values, for screenshots and the docs.
pub fn demo_data() -> MenuData {
    MenuData {
        items: vec![
            ItemRow {
                name: "Scrap steel".into(),
                amount: "38 kg".into(),
                rarity: "Common".into(),
            },
            ItemRow {
                name: "Rubber".into(),
                amount: "9 kg".into(),
                rarity: "Common".into(),
            },
            ItemRow {
                name: "Copper wire".into(),
                amount: "2 kg".into(),
                rarity: "Common".into(),
            },
            ItemRow {
                name: "All-terrain tyres".into(),
                amount: "1 set".into(),
                rarity: "Uncommon".into(),
            },
            ItemRow {
                name: "Resonant core chip".into(),
                amount: "1".into(),
                rarity: "Exotic".into(),
            },
        ],
        recipes: vec![
            RecipeRow {
                name: "All-terrain tyres".into(),
                rarity: "Uncommon".into(),
                inputs: vec![("Rubber".into(), 9, 8), ("Scrap steel".into(), 38, 4)],
            },
            RecipeRow {
                name: "Mud tyres".into(),
                rarity: "Rare".into(),
                inputs: vec![("Rubber".into(), 9, 12), ("Scrap steel".into(), 38, 6)],
            },
        ],
        garage: vec![
            GarageSlot {
                slot: "Tyres".into(),
                fitted: "Street tyres".into(),
                options: vec![
                    FitOption {
                        name: "All-terrain tyres".into(),
                        rarity: "Uncommon".into(),
                        deltas: vec![("Traction".into(), 14.0), ("Grip".into(), -4.0)],
                    },
                    FitOption {
                        name: "Mud tyres".into(),
                        rarity: "Rare".into(),
                        deltas: vec![("Traction".into(), 22.0), ("Top speed".into(), -6.0)],
                    },
                ],
            },
            GarageSlot {
                slot: "Engine".into(),
                fitted: "Rusted inline-4".into(),
                options: vec![],
            },
            GarageSlot {
                slot: "Differential".into(),
                fitted: "Open".into(),
                options: vec![],
            },
        ],
        stats: vec![
            ("Top speed".into(), 48.0),
            ("Acceleration".into(), 35.0),
            ("Handling".into(), 52.0),
            ("Grip".into(), 61.0),
            ("Traction".into(), 40.0),
            ("Durability".into(), 44.0),
        ],
        credits: vec![
            (
                "Source Engine Vehicles (pickup)".into(),
                "Leafia dev".into(),
                "CC-BY-4.0".into(),
            ),
            (
                "00GameDevs VFX Library".into(),
                "00GameDevs".into(),
                "MIT".into(),
            ),
            (
                "Inter typeface".into(),
                "The Inter Project Authors".into(),
                "OFL-1.1".into(),
            ),
            (
                "UI icons".into(),
                "Generated for Fate (Antigravity)".into(),
                "Fate".into(),
            ),
        ],
        can_continue: true,
        missions: Vec::new(),
        join_server: None,
        online: None,
        logo: None,
        backdrop: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(a: Action) -> ActionState {
        let mut s = ActionState::default();
        s.pressed.insert(a);
        s
    }

    fn frame(m: &mut MenuState, a: &ActionState, s: &mut Settings) -> Vec<UiEvent> {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &Theme::default());
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0))),
            ..Default::default()
        };
        let mut ev = Vec::new();
        let mut out = ctx.run_pass(input, |ctx| {
            ev = m.draw(ctx, a, s, &demo_data(), &Theme::default())
        });
        out.textures_delta.clear();
        ev
    }

    #[test]
    fn credits_come_from_the_asset_table() {
        let rows = credits_from_markdown(include_str!(concat!(env!("OUT_DIR"), "/CREDITS.md")));
        assert!(rows.len() >= 5, "{rows:?}");
        assert!(
            rows.iter()
                .any(|(t, _, l)| t.starts_with("Inter") && l == "OFL-1.1")
        );
        assert!(
            rows.iter()
                .all(|(t, a, _)| !t.contains("](") && !a.contains("]("))
        );
        // Every author shows in full: the crane's row names both the crane's
        // and the magnet's author.
        assert!(rows.iter().all(|(_, a, _)| !a.ends_with('…')), "{rows:?}");
        assert!(
            rows.iter()
                .any(|(t, a, l)| t.starts_with("K-51 mobile crane")
                    && a == "Randonavt (crane); C.U.V (magnet)"
                    && l == "CC-BY-4.0"),
            "{rows:?}"
        );
        assert!(rows.iter().any(|(_, a, _)| a == "Leafia dev"));
    }

    #[test]
    fn gamepad_navigation_reaches_settings_and_back() {
        let mut m = MenuState::title();
        let mut s = Settings::default();
        frame(&mut m, &press(Action::MenuDown), &mut s);
        assert_eq!(m.focus, 1);
        frame(&mut m, &press(Action::MenuAccept), &mut s);
        assert_eq!(m.screen(), Some(Screen::Graphics));
        frame(&mut m, &press(Action::MenuBack), &mut s);
        assert_eq!(m.screen(), Some(Screen::Title));
        // From the title, Play closes the menu.
        m.focus = 0;
        let ev = frame(&mut m, &press(Action::MenuAccept), &mut s);
        assert_eq!(ev, vec![UiEvent::Play]);
        assert!(!m.is_open());
    }

    #[test]
    fn mission_rows_sit_under_continue_and_start_their_mission() {
        let data = MenuData {
            can_continue: true,
            missions: vec!["Mission 1".into(), "Mission 2".into()],
            ..MenuData::default()
        };
        let m = MenuState::title();
        let (_, rows) = m.rows(&Settings::default(), &data);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Continue",
                "Mission 1",
                "Mission 2",
                "Settings",
                "Credits",
                "Quit"
            ]
        );
        // Continue is the default focus; row 2 starts Mission 2 and closes
        // the title.
        assert_eq!(m.focus, 0);
        let mut m = m;
        let mut out = Vec::new();
        m.activate(rows[2].kind.clone(), &mut Settings::default(), &mut out);
        assert_eq!(out, vec![UiEvent::PlayMission(1)]);
        assert!(!m.is_open());
    }

    fn online() -> MenuData {
        MenuData {
            online: Some(OnlineData {
                activities: vec![ActivityRow {
                    name: "Net duel".into(),
                    detail: "2 players · 0:45".into(),
                }],
                queue: Some(QueueView {
                    activity: "Net duel".into(),
                    vehicle: "Starter pickup".into(),
                    waited_s: 72.0,
                    players: "2 players".into(),
                    status: "Looking for an opponent".into(),
                    can_cancel: true,
                }),
                results: Some(ResultsView {
                    activity: "Net duel".into(),
                    placement: "1st of 2".into(),
                    score: "300 contribution · 0:45".into(),
                    roles: vec![("Driver".into(), "3 wrecks".into())],
                    mmr: (1000, 1012),
                    drops: vec![DropRow {
                        name: "Mud tyres".into(),
                        rarity: "Rare".into(),
                        arrived: true,
                    }],
                    ..Default::default()
                }),
                message: None,
            }),
            ..MenuData::default()
        }
    }

    #[test]
    fn play_online_lists_the_activities_and_picks_one() {
        let data = online();
        let mut m = MenuState::title();
        let (_, rows) = m.rows(&Settings::default(), &data);
        let i = rows
            .iter()
            .position(|r| r.label == "Play online")
            .expect("a Play online row");
        let mut out = Vec::new();
        m.activate(rows[i].kind.clone(), &mut Settings::default(), &mut out);
        assert_eq!(m.screen(), Some(Screen::Online));
        let (title, rows) = m.rows(&Settings::default(), &data);
        assert_eq!(title, "Play online");
        assert_eq!(rows[0].value.as_deref(), Some("2 players · 0:45"));
        m.activate(rows[0].kind.clone(), &mut Settings::default(), &mut out);
        assert_eq!(out, vec![UiEvent::PickActivity(0)]);
    }

    #[test]
    fn the_queue_shows_its_time_and_back_cancels() {
        let data = online();
        let mut m = MenuState::title();
        m.open(Screen::Queue);
        let (title, rows) = m.rows(&Settings::default(), &data);
        assert_eq!(title, "Net duel · Queue");
        assert_eq!(rows[0].value.as_deref(), Some("1:12"));
        assert!(rows.iter().any(|r| r.label == "Cancel"));
        assert_eq!(m.back(), Some(UiEvent::CancelQueue));
        assert_eq!(m.screen(), Some(Screen::Queue), "the client closes it");
        // Once a match is found there is no cancelling.
        m.open(Screen::Connecting);
        let (_, rows) = m.rows(&Settings::default(), &data);
        assert!(!rows.iter().any(|r| r.label == "Cancel"));
        assert_eq!(m.back(), None);
    }

    #[test]
    fn the_results_show_the_line_the_rating_and_the_drops() {
        let data = online();
        let mut m = MenuState::title();
        m.open(Screen::Results);
        let (_, rows) = m.rows(&Settings::default(), &data);
        let shown: Vec<(String, Option<String>)> = rows
            .iter()
            .map(|r| (r.label.clone(), r.value.clone()))
            .collect();
        assert!(shown.contains(&("Rating".into(), Some("1000 → 1012 (+12)".into()))));
        assert!(shown.contains(&("Role · Driver".into(), Some("3 wrecks".into()))));
        let drop = rows.iter().find(|r| r.label.contains("Mud tyres")).unwrap();
        assert_eq!(drop.rarity.as_deref(), Some("Rare"));
        let done = rows.iter().find(|r| r.label == "Continue").unwrap();
        let mut out = Vec::new();
        m.activate(done.kind.clone(), &mut Settings::default(), &mut out);
        assert_eq!(out, vec![UiEvent::ResultsDone]);
        assert_eq!(m.screen(), Some(Screen::Title));
    }

    #[test]
    fn the_title_offers_a_server_to_join() {
        let data = MenuData {
            join_server: Some("127.0.0.1:4433".into()),
            ..MenuData::default()
        };
        let m = MenuState::title();
        let (_, rows) = m.rows(&Settings::default(), &data);
        let join = rows
            .iter()
            .find(|r| r.label.starts_with("Join server"))
            .expect("a join row");
        assert_eq!(join.label, "Join server · 127.0.0.1:4433");
        assert!(matches!(join.kind, RowKind::Event(UiEvent::JoinServer)));
        let (_, rows) = m.rows(&Settings::default(), &MenuData::default());
        assert!(rows.iter().all(|r| !r.label.starts_with("Join server")));
    }

    #[test]
    fn a_new_profile_reads_new_game_and_still_plays() {
        // QA finding 1 (FATE-53): with no save the first row is New game.
        let data = MenuData {
            can_continue: false,
            ..MenuData::default()
        };
        let mut m = MenuState::title();
        let (_, rows) = m.rows(&Settings::default(), &data);
        assert_eq!(rows[0].label, "New game");
        let mut out = Vec::new();
        m.activate(rows[0].kind.clone(), &mut Settings::default(), &mut out);
        assert_eq!(out, vec![UiEvent::Play]);
    }

    #[test]
    fn presets_sliders_and_rebinds_emit_settings() {
        let mut m = MenuState::closed();
        let mut s = Settings::default();
        m.open(Screen::Graphics);
        m.focus = 3; // Tabs are rows 0..3; Low is row 3.
        let ev = frame(&mut m, &press(Action::MenuAccept), &mut s);
        assert_eq!(s.graphics, PresetId::Low);
        assert!(matches!(ev[0], UiEvent::Settings(_)));
        m.stack = vec![Screen::Audio];
        m.focus = 3;
        let before = s.master_volume;
        frame(&mut m, &press(Action::MenuRight), &mut s);
        assert!(s.master_volume > before);
        m.stack = vec![Screen::Controls];
        m.focus = 6; // tabs (3) + invert, sensitivity, curve; then Throttle.
        let ev = frame(&mut m, &press(Action::MenuAccept), &mut s);
        assert_eq!(ev, vec![UiEvent::BeginRebind(Action::Throttle)]);
        let ev = m.finish_rebind(&mut s, crate::settings::Input::Key("I".into()));
        assert!(ev.is_some());
        assert_eq!(
            s.inputs(Action::Throttle)[0],
            crate::settings::Input::Key("I".into())
        );
    }

    #[test]
    fn garage_shows_options_and_fits_them() {
        let mut m = MenuState::closed();
        let mut s = Settings::default();
        m.open(Screen::Garage);
        frame(&mut m, &press(Action::MenuAccept), &mut s);
        assert_eq!(m.open_slot, Some(0));
        frame(&mut m, &press(Action::MenuDown), &mut s);
        let ev = frame(&mut m, &press(Action::MenuAccept), &mut s);
        assert_eq!(ev, vec![UiEvent::Fit { slot: 0, option: 0 }]);
        // Back from a game screen opened during play resumes.
        let ev = frame(&mut m, &press(Action::MenuBack), &mut s);
        assert_eq!(ev, vec![UiEvent::Resume]);
    }
}
