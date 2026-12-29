//! The garage roster (FATE-98, spec 07a §9): every vehicle the player owns,
//! at the settlement's garage pad, and the pick of exactly one vehicle
//! before an activity.
//!
//! The list sits on the left, the focused vehicle's numbers and actions on
//! the right, and the vehicle itself turns in the middle: the client puts
//! the focused garage vehicle on the pad ([`RosterEvent::Focus`]) and moves
//! the camera onto a turntable, as the parts screen does ([`crate::garage`]).
//!
//! Input: Up and Down (or the D-pad) move the focus. In the garage, Enter or
//! Ⓐ opens the vehicle's parts, E or Ⓧ renames it, and F or Ⓨ assembles a
//! new one. When picking, Enter or Ⓐ takes the vehicle for the run. Esc or
//! Ⓑ closes. On a wreck, Enter or Ⓐ breaks it down (FATE-46): the first
//! press shows what comes back and asks again, the second does it. Repair
//! waits for FATE-45.

use egui::{Align2, Color32, Painter, Pos2, Rect, Stroke, pos2, vec2};

use crate::input::ActionState;
use crate::settings::Action;
use crate::theme::Theme;

/// Longest name typed into the rename box, characters. The game checks its
/// own limit (`data/garage.ron`); this only stops runaway typing.
const NAME_TYPING_MAX: usize = 40;

/// Which vehicle a card is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CardId {
    /// A garage vehicle, by id.
    Owned(u64),
    /// The loaner.
    Loaner,
}

/// A vehicle's state, as the card shows it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CardState {
    /// Drivable.
    Ready,
    /// Out on a run (locked).
    Locked,
    /// Wrecked: it can only be broken down.
    Wrecked,
    /// Broken down into parts.
    BrokenDown,
    /// The scrap loaner.
    Loaner,
}

impl CardState {
    /// Short label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "READY",
            Self::Locked => "ON A RUN",
            Self::Wrecked => "WRECKED",
            Self::BrokenDown => "BROKEN DOWN",
            Self::Loaner => "LOANER",
        }
    }

    /// Its badge in `data/icons.ron`, if it has one.
    pub fn badge(self) -> Option<&'static str> {
        match self {
            Self::Wrecked => Some("status.wrecked"),
            Self::BrokenDown => Some("status.broken_down"),
            Self::Loaner => Some("status.loaner"),
            Self::Ready | Self::Locked => None,
        }
    }
}

/// One vehicle in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleCard {
    /// Which vehicle.
    pub id: CardId,
    /// Its name.
    pub name: String,
    /// Its class, for example `4×4 pickup`.
    pub class: String,
    /// Its state.
    pub state: CardState,
    /// Mean part condition, 0 to 1.
    pub condition: f32,
    /// Its 0–100 stats, (label, value).
    pub stats: Vec<(String, f32)>,
    /// Weapon mounts, by label (`HOOD L`), with what is on each.
    pub mounts: Vec<(String, Option<String>)>,
    /// For a wreck: what breaking it down gives back (FATE-46).
    pub breakdown: Option<BreakdownPreview>,
    /// For a vehicle that can be worked on: what repairing it takes
    /// (FATE-98).
    pub repair: Option<RepairPreview>,
}

/// What repairing a vehicle's parts takes, as the card shows it (FATE-98).
/// The client builds it from the store's own rule, so a part shows as not
/// repairable exactly when the store would refuse it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepairPreview {
    /// The damaged parts a repair restores: name and condition now (0 to 1).
    pub parts: Vec<(String, f32)>,
    /// Damaged parts that cannot be repaired: name, and why (`no repair
    /// bill`), shown in place of a bare "not repairable" (FATE-53 QA).
    pub locked: Vec<(String, String)>,
    /// The bill for all of them: material name and grams.
    pub bill: Vec<(String, u32)>,
    /// What the inventory is short of: material name and grams.
    pub short: Vec<(String, u32)>,
}

impl RepairPreview {
    /// Why Repair is off (`nothing to repair`, `not repairable: no repair
    /// bill`, `needs 1.2 kg Rubber`), or `None` when it can go ahead.
    pub fn blocked(&self) -> Option<String> {
        if self.parts.is_empty() {
            return Some(match self.locked.first() {
                None => "nothing to repair".into(),
                Some((_, why)) => format!("not repairable: {why}"),
            });
        }
        self.short
            .first()
            .map(|(m, g)| format!("needs {} {m}", grams(*g)))
    }

    /// The bill on one line: `600 g Rubber, 1.2 kg Scrap steel`.
    pub fn bill_line(&self) -> String {
        if self.bill.is_empty() {
            return "free".into();
        }
        self.bill
            .iter()
            .map(|(m, g)| format!("{} {m}", grams(*g)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Grams as the cards show them: `600 g`, `1.2 kg`.
pub fn grams(g: u32) -> String {
    if g >= 1000 {
        format!("{:.1} kg", g as f32 / 1000.0)
    } else {
        format!("{g} g")
    }
}

/// What breaking a wreck down gives back, as the card shows it (FATE-46).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BreakdownPreview {
    /// Each part: name, condition now and after (0 to 1).
    pub parts: Vec<(String, f32, f32)>,
    /// The frame as scrap steel, kg.
    pub steel_kg: f32,
}

impl VehicleCard {
    /// Whether it can go on a run.
    pub fn can_go(&self) -> bool {
        matches!(self.state, CardState::Ready | CardState::Loaner)
    }
}

/// What the roster is for.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum RosterMode {
    /// The garage at the settlement: look after the vehicles.
    #[default]
    Manage,
    /// Before an activity: pick exactly one vehicle.
    Pick {
        /// The activity's name, for the title.
        activity: String,
    },
}

/// What the screen draws, built by the client from the game.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RosterView {
    /// What it is for.
    pub mode: RosterMode,
    /// The vehicles, then the loaner when it is offered.
    pub cards: Vec<VehicleCard>,
    /// Vehicles held, and how many the garage holds.
    pub held: (usize, u32),
    /// Whether the inventory holds a frame to assemble from.
    pub can_assemble: bool,
    /// A one-line message (the last action's result).
    pub message: Option<String>,
    /// The prompt for Repair, from the player's AbilitySurge bindings
    /// ("R / D-pad →"). The client fills it in.
    pub repair_key: String,
}

/// What the screen asks the client to do.
#[derive(Clone, Debug, PartialEq)]
pub enum RosterEvent {
    /// The focus moved to this vehicle: put it on the pad.
    Focus(CardId),
    /// Open this vehicle's parts (the parts screen).
    Parts(u64),
    /// Rename this vehicle.
    Rename(u64, String),
    /// Assemble a new vehicle from a frame in the inventory.
    Assemble,
    /// Take this vehicle on the run.
    Pick(CardId),
    /// Break this wreck down into its parts (FATE-46), confirmed.
    BreakDown(u64),
    /// Repair this vehicle's damaged parts (FATE-98), confirmed.
    Repair(u64),
    /// Turn the turntable by `(yaw, pitch)` radians.
    Turn(f32, f32),
    /// Zoom: positive is closer.
    Zoom(f32),
    /// Leave the screen.
    Close,
}

/// The screen's focus and editing state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RosterScreen {
    /// Focused card.
    pub focus: usize,
    /// The rename box, with what is typed so far.
    pub renaming: Option<String>,
    /// The card last reported with [`RosterEvent::Focus`].
    pub shown: Option<CardId>,
    /// A wreck whose Break down was pressed once: the next press confirms.
    pub confirm_breakdown: Option<u64>,
    /// A vehicle whose Repair was pressed once: the next press confirms.
    pub confirm_repair: Option<u64>,
}

impl RosterScreen {
    /// Text typed into the rename box (printable characters only).
    pub fn type_text(&mut self, s: &str) {
        if let Some(name) = self.renaming.as_mut() {
            for c in s.chars().filter(|c| !c.is_control()) {
                if name.chars().count() >= NAME_TYPING_MAX {
                    break;
                }
                name.push(c);
            }
        }
    }

    /// Backspace in the rename box.
    pub fn backspace(&mut self) {
        if let Some(name) = self.renaming.as_mut() {
            name.pop();
        }
    }

    /// The focused card.
    pub fn focused<'a>(&self, view: &'a RosterView) -> Option<&'a VehicleCard> {
        view.cards
            .get(self.focus.min(view.cards.len().saturating_sub(1)))
    }

    /// Applies this frame's actions; returns what the client should do.
    pub fn handle(&mut self, a: &ActionState, view: &RosterView) -> Vec<RosterEvent> {
        let mut out = Vec::new();
        let p = |x: Action| a.pressed.contains(&x);
        if view.cards.is_empty() {
            if p(Action::MenuBack) {
                out.push(RosterEvent::Close);
            } else if p(Action::Possess) && view.mode == RosterMode::Manage && view.can_assemble {
                out.push(RosterEvent::Assemble);
            }
            return out;
        }
        self.focus = self.focus.min(view.cards.len() - 1);
        if let Some(name) = self.renaming.clone() {
            if p(Action::MenuAccept) {
                self.renaming = None;
                if let CardId::Owned(id) = view.cards[self.focus].id {
                    out.push(RosterEvent::Rename(id, name));
                }
            } else if p(Action::MenuBack) {
                self.renaming = None;
            }
            return out;
        }
        if p(Action::MenuUp) {
            self.focus = (self.focus + view.cards.len() - 1) % view.cards.len();
        }
        if p(Action::MenuDown) {
            self.focus = (self.focus + 1) % view.cards.len();
        }
        let card = &view.cards[self.focus];
        if self.shown != Some(card.id) {
            self.shown = Some(card.id);
            self.confirm_breakdown = None;
            self.confirm_repair = None;
            out.push(RosterEvent::Focus(card.id));
        }
        if p(Action::MenuBack) {
            let confirming =
                self.confirm_breakdown.take().is_some() | self.confirm_repair.take().is_some();
            if !confirming {
                out.push(RosterEvent::Close);
            }
            return out;
        }
        match &view.mode {
            RosterMode::Manage => {
                if let CardId::Owned(id) = card.id {
                    if p(Action::MenuAccept) && card.state == CardState::Ready {
                        out.push(RosterEvent::Parts(id));
                    } else if p(Action::MenuAccept) && card.state == CardState::Wrecked {
                        // Once to see what comes back, again to do it.
                        if self.confirm_breakdown == Some(id) {
                            self.confirm_breakdown = None;
                            out.push(RosterEvent::BreakDown(id));
                        } else {
                            self.confirm_breakdown = Some(id);
                        }
                    } else if p(Action::Interact) {
                        self.renaming = Some(card.name.clone());
                    } else if p(Action::AbilitySurge)
                        && card.state == CardState::Ready
                        && card.repair.as_ref().is_some_and(|r| r.blocked().is_none())
                    {
                        // Once to see the bill, again to pay it.
                        if self.confirm_repair == Some(id) {
                            self.confirm_repair = None;
                            out.push(RosterEvent::Repair(id));
                        } else {
                            self.confirm_repair = Some(id);
                        }
                    }
                }
                if p(Action::Possess) && view.can_assemble {
                    out.push(RosterEvent::Assemble);
                }
            }
            RosterMode::Pick { .. } => {
                if p(Action::MenuAccept) && card.can_go() {
                    out.push(RosterEvent::Pick(card.id));
                }
            }
        }
        out
    }

    /// Draws the roster and applies input; returns what the client should
    /// do.
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        actions: &ActionState,
        view: &RosterView,
        t: &Theme,
        icons: crate::hud::Icons<'_>,
    ) -> Vec<RosterEvent> {
        let mut out = self.handle(actions, view);
        // The turntable: right stick turns; drag the middle, wheel zooms.
        let (yaw, pitch) = actions.look;
        if yaw != 0.0 || pitch != 0.0 {
            out.push(RosterEvent::Turn(yaw, pitch));
        }
        let screen = ctx.content_rect();
        let mid = centre(screen, t);
        let resp = egui::Area::new(egui::Id::unique("fate-roster-turntable"))
            .order(egui::Order::Background)
            .fixed_pos(mid.min)
            .show(ctx, |ui| ui.allocate_rect(mid, egui::Sense::drag()))
            .inner;
        if resp.dragged() {
            let d = resp.drag_delta();
            out.push(RosterEvent::Turn(-d.x * 0.01, d.y * 0.006));
        }
        if resp.hovered() {
            let s = ctx.input(|i| i.smooth_scroll_delta.y);
            if s != 0.0 {
                out.push(RosterEvent::Zoom(s * 0.002));
            }
        }
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("fate-roster"));
        let p = ctx.layer_painter(layer);
        // Darken the sides, keep the vehicle in the middle clear.
        let edge = Theme::fade(crate::theme::hex(&t.file.panel), t.file.scene_panel_alpha);
        let side = screen.width() * 0.30;
        p.rect_filled(
            Rect::from_min_max(screen.min, pos2(screen.left() + side, screen.bottom())),
            0.0,
            edge,
        );
        p.rect_filled(
            Rect::from_min_max(pos2(screen.right() - side, screen.top()), screen.max),
            0.0,
            edge,
        );
        let m = t.px(t.file.margin * 1.5);
        let (title, sub) = match &view.mode {
            RosterMode::Manage => (
                "Garage".to_string(),
                format!("{} / {} VEHICLES", view.held.0, view.held.1),
            ),
            RosterMode::Pick { activity } => (
                "Choose a vehicle".to_string(),
                format!("ONE VEHICLE FOR {}", activity.to_uppercase()),
            ),
        };
        t.text(
            &p,
            pos2(screen.left() + m, screen.top() + m),
            Align2::LEFT_TOP,
            &title,
            t.title(),
            t.text,
        );
        t.label(
            &p,
            pos2(screen.left() + m, screen.top() + m + t.px(34.0)),
            &sub,
            t.cyan,
        );
        self.draw_list(&p, t, view, screen, side, m, icons);
        if let Some(card) = self.focused(view) {
            self.draw_detail(&p, t, view, card, screen, side, m);
        } else {
            t.text(
                &p,
                pos2(screen.left() + m, screen.top() + m + t.px(80.0)),
                Align2::LEFT_TOP,
                "No vehicles yet. Assemble one from a frame and its parts.",
                t.body(),
                t.dim,
            );
        }
        let hint = self.hint(view);
        t.text(
            &p,
            pos2(screen.left() + m, screen.bottom() - t.px(t.file.margin)),
            Align2::LEFT_BOTTOM,
            hint,
            t.small(),
            t.dim_scene,
        );
        if let Some(msg) = &view.message {
            t.text(
                &p,
                pos2(
                    screen.center().x,
                    screen.bottom() - t.px(t.file.margin + 22.0),
                ),
                Align2::CENTER_BOTTOM,
                msg,
                t.body(),
                t.text,
            );
        }
        out
    }

    fn hint(&self, view: &RosterView) -> String {
        if self.renaming.is_some() {
            return "Type a name   Enter / Ⓐ save   Esc / Ⓑ cancel".into();
        }
        match view.mode {
            RosterMode::Manage => {
                let assemble = if view.can_assemble {
                    "   F / Ⓨ assemble"
                } else {
                    ""
                };
                if self.confirm_breakdown.is_some() {
                    return "Enter / Ⓐ break it down   Esc / Ⓑ keep it".into();
                }
                if self.confirm_repair.is_some() {
                    return format!("{} repair it   Esc / Ⓑ cancel", view.repair_key);
                }
                format!(
                    "↑↓ / D-pad choose   Enter / Ⓐ parts (break down a wreck)   E / Ⓧ rename   {} repair{assemble}   drag turn   Esc / Ⓑ close",
                    view.repair_key
                )
            }
            RosterMode::Pick { .. } => {
                "↑↓ / D-pad choose   Enter / Ⓐ take it   drag turn   Esc / Ⓑ back".into()
            }
        }
    }

    fn state_colour(t: &Theme, s: CardState) -> Color32 {
        match s {
            CardState::Ready => t.good,
            CardState::Locked => t.cyan,
            CardState::Wrecked => t.danger,
            CardState::BrokenDown => t.dim,
            CardState::Loaner => t.heat,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_list(
        &self,
        p: &Painter,
        t: &Theme,
        view: &RosterView,
        screen: Rect,
        side: f32,
        m: f32,
        icons: crate::hud::Icons<'_>,
    ) {
        let w = side - m * 2.0;
        let h = t.px(74.0);
        let gap = t.px(8.0);
        let top = screen.top() + m + t.px(70.0);
        // Wrecks come last, under their own heading (FATE-46).
        let header = t.px(26.0);
        let first_wreck = view
            .cards
            .iter()
            .position(|c| c.state == CardState::Wrecked);
        for (i, c) in view.cards.iter().enumerate() {
            let below = if first_wreck.is_some_and(|f| i >= f) {
                header
            } else {
                0.0
            };
            if first_wreck == Some(i) {
                t.label(
                    p,
                    pos2(screen.left() + m, top + i as f32 * (h + gap) + t.px(4.0)),
                    "WRECKS",
                    t.danger,
                );
            }
            let r = Rect::from_min_size(
                pos2(screen.left() + m, top + i as f32 * (h + gap) + below),
                vec2(w, h),
            );
            let focused = i == self.focus;
            p.rect_filled(
                r,
                0.0,
                Theme::fade(
                    crate::theme::hex(&t.file.panel),
                    if focused { 0.95 } else { 0.7 },
                ),
            );
            if focused {
                t.panel(p, r);
                p.rect_stroke(
                    r,
                    0.0,
                    Stroke::new(t.px(2.0), t.cyan),
                    egui::StrokeKind::Inside,
                );
            }
            let col = Self::state_colour(t, c.state);
            // State stripe.
            p.rect_filled(
                Rect::from_min_size(r.min, vec2(t.px(4.0), r.height())),
                0.0,
                col,
            );
            let renaming = if focused {
                self.renaming.as_ref()
            } else {
                None
            };
            let name = renaming.cloned().unwrap_or_else(|| c.name.clone());
            let pad = t.px(14.0);
            let colour = if c.can_go() { t.text } else { t.dim };
            let at = t.text(
                p,
                r.min + vec2(pad, t.px(8.0)),
                Align2::LEFT_TOP,
                name,
                t.body(),
                colour,
            );
            // The rename caret, a thin bar after the name (FATE-159: it was
            // the character U+258F, which Inter does not have, so it drew as
            // a missing-glyph box).
            if renaming.is_some() {
                p.rect_filled(
                    Rect::from_min_size(pos2(at.right(), at.top()), vec2(t.px(1.5), at.height())),
                    0.0,
                    colour,
                );
            }
            t.text(
                p,
                r.min + vec2(pad, t.px(30.0)),
                Align2::LEFT_TOP,
                &c.class,
                t.small(),
                t.dim_scene,
            );
            let label = t.text(
                p,
                pos2(r.right() - pad, r.top() + t.px(10.0)),
                Align2::RIGHT_TOP,
                c.state.label(),
                t.small(),
                col,
            );
            // The state's badge (FATE-112 batch 02), left of its label.
            if let Some(tex) = c.state.badge().and_then(icons) {
                p.image(
                    tex,
                    Rect::from_min_size(
                        pos2(label.left() - t.px(18.0), label.center().y - t.px(7.0)),
                        vec2(t.px(14.0), t.px(14.0)),
                    ),
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    col,
                );
            }
            // Condition bar.
            let bar = Rect::from_min_size(
                pos2(r.left() + pad, r.bottom() - t.px(14.0)),
                vec2(r.width() - pad * 2.0, t.px(4.0)),
            );
            t.bar(p, bar, c.condition, condition_colour(t, c.condition));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_detail(
        &self,
        p: &Painter,
        t: &Theme,
        view: &RosterView,
        c: &VehicleCard,
        screen: Rect,
        side: f32,
        m: f32,
    ) {
        let left = screen.right() - side + m;
        let w = side - m * 2.0;
        let mut y = screen.top() + m;
        t.text(
            p,
            pos2(left, y),
            Align2::LEFT_TOP,
            &c.name,
            t.title(),
            t.text,
        );
        y += t.px(36.0);
        t.label(
            p,
            pos2(left, y),
            &format!("{} · {}", c.class.to_uppercase(), c.state.label()),
            Self::state_colour(t, c.state),
        );
        y += t.px(30.0);
        // Condition, then the stats.
        let row = |p: &Painter, y: f32, label: &str, frac: f32, value: String, col: Color32| {
            t.text(
                p,
                pos2(left, y),
                Align2::LEFT_TOP,
                label,
                t.small(),
                t.dim_scene,
            );
            t.text(
                p,
                pos2(left + w, y),
                Align2::RIGHT_TOP,
                value,
                t.small(),
                t.text,
            );
            let bar = Rect::from_min_size(pos2(left, y + t.px(18.0)), vec2(w, t.px(5.0)));
            t.bar(p, bar, frac, col);
        };
        row(
            p,
            y,
            "Condition",
            c.condition,
            format!("{:.0} %", c.condition * 100.0),
            condition_colour(t, c.condition),
        );
        y += t.px(34.0);
        for (label, v) in &c.stats {
            row(p, y, label, v / 100.0, format!("{v:.0}"), t.cyan);
            y += t.px(34.0);
        }
        if !c.mounts.is_empty() {
            y += t.px(6.0);
            t.label(p, pos2(left, y), "WEAPON MOUNTS", t.dim_scene);
            y += t.px(22.0);
            for (label, weapon) in &c.mounts {
                t.text(p, pos2(left, y), Align2::LEFT_TOP, label, t.small(), t.text);
                t.text(
                    p,
                    pos2(left + w, y),
                    Align2::RIGHT_TOP,
                    weapon.as_deref().unwrap_or("empty"),
                    t.small(),
                    if weapon.is_some() {
                        t.text
                    } else {
                        t.dim_scene
                    },
                );
                y += t.px(20.0);
            }
        }
        // A wreck: what breaking it down gives back (FATE-46).
        if let Some(b) = &c.breakdown {
            y += t.px(6.0);
            t.label(p, pos2(left, y), "BREAK DOWN GIVES", t.dim_scene);
            y += t.px(22.0);
            const SHOWN: usize = 6;
            for (name, now, after) in b.parts.iter().take(SHOWN) {
                t.text(p, pos2(left, y), Align2::LEFT_TOP, name, t.small(), t.text);
                t.text(
                    p,
                    pos2(left + w, y),
                    Align2::RIGHT_TOP,
                    format!("{:.0} % → {:.0} %", now * 100.0, after * 100.0),
                    t.small(),
                    condition_colour(t, *after),
                );
                y += t.px(20.0);
            }
            if b.parts.len() > SHOWN {
                t.text(
                    p,
                    pos2(left, y),
                    Align2::LEFT_TOP,
                    format!("and {} more parts", b.parts.len() - SHOWN),
                    t.small(),
                    t.dim_scene,
                );
                y += t.px(20.0);
            }
            t.text(
                p,
                pos2(left, y),
                Align2::LEFT_TOP,
                "Frame → scrap steel",
                t.small(),
                t.text,
            );
            t.text(
                p,
                pos2(left + w, y),
                Align2::RIGHT_TOP,
                format!("{:.1} kg", b.steel_kg),
                t.small(),
                t.cyan,
            );
            y += t.px(20.0);
        }
        // Repair, once pressed: what it restores and what it costs (FATE-98).
        if let (Some(r), CardId::Owned(id)) = (&c.repair, c.id)
            && self.confirm_repair == Some(id)
        {
            y += t.px(6.0);
            t.label(p, pos2(left, y), "REPAIR", t.dim_scene);
            y += t.px(22.0);
            for (name, now) in &r.parts {
                t.text(p, pos2(left, y), Align2::LEFT_TOP, name, t.small(), t.text);
                t.text(
                    p,
                    pos2(left + w, y),
                    Align2::RIGHT_TOP,
                    format!("{:.0} % → 100 %", now * 100.0),
                    t.small(),
                    t.good,
                );
                y += t.px(20.0);
            }
            for (name, why) in &r.locked {
                t.text(
                    p,
                    pos2(left, y),
                    Align2::LEFT_TOP,
                    name,
                    t.small(),
                    t.dim_scene,
                );
                t.text(
                    p,
                    pos2(left + w, y),
                    Align2::RIGHT_TOP,
                    format!("not repairable: {why}"),
                    t.small(),
                    t.dim_scene,
                );
                y += t.px(20.0);
            }
            t.text(
                p,
                pos2(left, y),
                Align2::LEFT_TOP,
                format!("Costs {}", r.bill_line()),
                t.small(),
                t.cyan,
            );
            y += t.px(20.0);
        }
        // Actions.
        y += t.px(14.0);
        t.label(p, pos2(left, y), "ACTIONS", t.dim_scene);
        y += t.px(24.0);
        let mut action = |label: &str, key: &str, on: bool, note: Option<&str>| {
            let col = if on { t.text } else { Theme::fade(t.dim, 0.7) };
            t.text(p, pos2(left, y), Align2::LEFT_TOP, label, t.body(), col);
            t.text(
                p,
                pos2(left + w, y + t.px(2.0)),
                Align2::RIGHT_TOP,
                note.unwrap_or(key),
                t.small(),
                if on { t.cyan } else { t.dim },
            );
            y += t.px(28.0);
        };
        match view.mode {
            RosterMode::Manage => {
                let owned = matches!(c.id, CardId::Owned(_));
                action("Parts", "Enter / Ⓐ", c.state == CardState::Ready, None);
                action("Rename", "E / Ⓧ", owned, None);
                action(
                    "Assemble new",
                    "F / Ⓨ",
                    view.can_assemble,
                    (!view.can_assemble).then_some("needs a frame"),
                );
                let wreck = c.state == CardState::Wrecked;
                let confirming =
                    matches!(c.id, CardId::Owned(id) if self.confirm_breakdown == Some(id));
                action(
                    "Break down",
                    "Enter / Ⓐ",
                    wreck,
                    if confirming {
                        Some("press again to confirm")
                    } else if wreck {
                        None
                    } else {
                        Some("wrecks only")
                    },
                );
                let confirming =
                    matches!(c.id, CardId::Owned(id) if self.confirm_repair == Some(id));
                let blocked = if c.state == CardState::Ready {
                    c.repair
                        .as_ref()
                        .map_or(Some("nothing to repair".into()), RepairPreview::blocked)
                } else {
                    Some("not in the garage".into())
                };
                let note = if confirming {
                    Some("press again to confirm".to_string())
                } else {
                    blocked.clone()
                };
                action(
                    "Repair",
                    &view.repair_key,
                    blocked.is_none(),
                    note.as_deref(),
                );
            }
            RosterMode::Pick { .. } => {
                let note = match c.state {
                    CardState::Wrecked => Some("wrecked: can't go"),
                    CardState::BrokenDown => Some("broken down"),
                    CardState::Locked => Some("already out"),
                    _ => None,
                };
                action("Take it", "Enter / Ⓐ", c.can_go(), note);
            }
        }
    }
}

fn condition_colour(t: &Theme, c: f32) -> Color32 {
    if c >= 0.66 {
        t.good
    } else if c >= 0.33 {
        t.heat
    } else {
        t.danger
    }
}

/// A representative roster for previews and tests: three garage vehicles
/// (one wrecked) and no loaner.
pub fn demo_view() -> RosterView {
    let stats = |a: f32, b: f32, c: f32, d: f32| {
        vec![
            ("Power".to_string(), a),
            ("Handling".to_string(), b),
            ("Armour".to_string(), c),
            ("Off-road".to_string(), d),
        ]
    };
    RosterView {
        repair_key: crate::workbench::surge_prompt(&crate::settings::Settings::default()),
        mode: RosterMode::Manage,
        cards: vec![
            VehicleCard {
                id: CardId::Owned(1),
                name: "Old Faithful".into(),
                class: "4×4 pickup".into(),
                state: CardState::Ready,
                condition: 0.82,
                stats: stats(48.0, 55.0, 30.0, 72.0),
                mounts: vec![("BED H".into(), None), ("HOOD L".into(), None)],
                breakdown: None,
                repair: Some(RepairPreview {
                    parts: vec![("Street tyres".into(), 0.45)],
                    locked: vec![("Engine".into(), "no repair bill".into())],
                    bill: vec![("Rubber".into(), 1210)],
                    short: vec![],
                }),
            },
            VehicleCard {
                id: CardId::Owned(2),
                name: "Saloon".into(),
                class: "Car".into(),
                state: CardState::Ready,
                condition: 0.95,
                stats: stats(52.0, 70.0, 18.0, 25.0),
                mounts: vec![("HOOD L".into(), None)],
                breakdown: None,
                repair: None,
            },
            VehicleCard {
                id: CardId::Owned(3),
                name: "Panel van".into(),
                class: "Van".into(),
                state: CardState::Wrecked,
                condition: 0.12,
                stats: stats(40.0, 35.0, 42.0, 20.0),
                mounts: vec![("ROOF M".into(), None)],
                breakdown: Some(BreakdownPreview {
                    parts: vec![
                        ("Engine".into(), 0.0, 0.0),
                        ("Gearbox".into(), 0.63, 0.33),
                        ("Roof".into(), 1.0, 0.7),
                    ],
                    steel_kg: 730.0,
                }),
                repair: None,
            },
        ],
        held: (3, 6),
        can_assemble: false,
        message: None,
    }
}

/// Where the roster leaves the screen clear for the vehicle, for the
/// client's turntable drag area: between the side panels.
pub fn centre(screen: Rect, t: &Theme) -> Rect {
    let side = screen.width() * 0.30;
    Rect::from_min_max(
        Pos2::new(screen.left() + side, screen.top() + t.px(80.0)),
        Pos2::new(screen.right() - side, screen.bottom() - t.px(60.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(a: Action) -> ActionState {
        let mut s = ActionState::default();
        s.pressed.insert(a);
        s
    }

    #[test]
    fn focus_moves_and_reports_each_new_vehicle_once() {
        let v = demo_view();
        let mut r = RosterScreen::default();
        assert_eq!(
            r.handle(&ActionState::default(), &v),
            vec![RosterEvent::Focus(CardId::Owned(1))]
        );
        assert!(r.handle(&ActionState::default(), &v).is_empty());
        assert_eq!(
            r.handle(&press(Action::MenuDown), &v),
            vec![RosterEvent::Focus(CardId::Owned(2))]
        );
        // Wraps from the top to the bottom.
        r.handle(&press(Action::MenuUp), &v);
        assert_eq!(
            r.handle(&press(Action::MenuUp), &v),
            vec![RosterEvent::Focus(CardId::Owned(3))]
        );
    }

    #[test]
    fn manage_opens_parts_renames_and_skips_a_wreck() {
        let v = demo_view();
        let mut r = RosterScreen::default();
        r.handle(&ActionState::default(), &v);
        assert_eq!(
            r.handle(&press(Action::MenuAccept), &v),
            vec![RosterEvent::Parts(1)]
        );
        // Rename: E opens the box, typing edits, Enter saves.
        r.handle(&press(Action::Interact), &v);
        r.backspace();
        r.type_text("ful II");
        assert_eq!(
            r.handle(&press(Action::MenuAccept), &v),
            vec![RosterEvent::Rename(1, "Old Faithfuful II".into())]
        );
        // The wreck has no parts screen.
        r.focus = 2;
        let out = r.handle(&press(Action::MenuAccept), &v);
        assert!(
            !out.iter().any(|e| matches!(e, RosterEvent::Parts(_))),
            "{out:?}"
        );
    }

    #[test]
    fn a_wreck_breaks_down_on_the_second_press() {
        let v = demo_view();
        let mut r = RosterScreen {
            focus: 2,
            ..Default::default()
        };
        r.handle(&ActionState::default(), &v);
        assert!(r.handle(&press(Action::MenuAccept), &v).is_empty());
        assert_eq!(r.confirm_breakdown, Some(3));
        // Esc backs out of the confirm, not the screen.
        assert!(r.handle(&press(Action::MenuBack), &v).is_empty());
        assert_eq!(r.confirm_breakdown, None);
        r.handle(&press(Action::MenuAccept), &v);
        assert_eq!(
            r.handle(&press(Action::MenuAccept), &v),
            vec![RosterEvent::BreakDown(3)]
        );
        // Moving off the wreck forgets a pending confirm.
        r.handle(&press(Action::MenuAccept), &v);
        r.handle(&press(Action::MenuUp), &v);
        assert_eq!(r.confirm_breakdown, None);
    }

    /// The Repair prompt comes from the player's AbilitySurge bindings, in
    /// the hint line and its confirm.
    #[test]
    fn the_repair_prompt_names_the_surge_bindings() {
        use crate::settings::{Input, Settings};
        let mut v = demo_view();
        let mut r = RosterScreen::default();
        assert!(r.hint(&v).contains("R / D-pad → repair"), "{}", r.hint(&v));
        let mut settings = Settings::default();
        settings.rebind(Action::AbilitySurge, Input::Key("G".into()));
        v.repair_key = crate::workbench::surge_prompt(&settings);
        assert!(r.hint(&v).contains("G / D-pad → repair"), "{}", r.hint(&v));
        r.confirm_repair = Some(1);
        assert!(
            r.hint(&v).starts_with("G / D-pad → repair it"),
            "{}",
            r.hint(&v)
        );
    }

    /// FATE-98: Repair (R / D-pad →) on a ready vehicle shows the bill on the
    /// first press and asks for the repair on the second; Esc cancels; a
    /// card it cannot repair says why and does nothing.
    #[test]
    fn repair_needs_two_presses_and_says_why_it_is_off() {
        let mut v = demo_view();
        let worn = RepairPreview {
            parts: vec![("Street tyres".into(), 0.45)],
            locked: vec![("Engine".into(), "no repair bill".into())],
            bill: vec![("Rubber".into(), 1200)],
            short: vec![],
        };
        v.cards[0].repair = Some(worn.clone());
        let id = match v.cards[0].id {
            CardId::Owned(id) => id,
            CardId::Loaner => unreachable!(),
        };
        let mut r = RosterScreen::default();
        r.handle(&ActionState::default(), &v);
        assert!(r.handle(&press(Action::AbilitySurge), &v).is_empty());
        assert_eq!(r.confirm_repair, Some(id));
        // Esc backs out of the confirm, not the screen.
        assert!(r.handle(&press(Action::MenuBack), &v).is_empty());
        assert_eq!(r.confirm_repair, None);
        r.handle(&press(Action::AbilitySurge), &v);
        assert_eq!(
            r.handle(&press(Action::AbilitySurge), &v),
            vec![RosterEvent::Repair(id)]
        );
        assert_eq!(worn.bill_line(), "1.2 kg Rubber");
        // Why it is off.
        let short = RepairPreview {
            short: vec![("Rubber".into(), 600)],
            ..worn.clone()
        };
        assert_eq!(short.blocked().as_deref(), Some("needs 600 g Rubber"));
        let locked_only = RepairPreview {
            parts: vec![],
            bill: vec![],
            ..worn.clone()
        };
        assert_eq!(
            locked_only.blocked().as_deref(),
            Some("not repairable: no repair bill")
        );
        assert_eq!(
            RepairPreview::default().blocked().as_deref(),
            Some("nothing to repair")
        );
        v.cards[0].repair = Some(short);
        let mut r = RosterScreen::default();
        r.handle(&ActionState::default(), &v);
        assert!(r.handle(&press(Action::AbilitySurge), &v).is_empty());
        assert_eq!(r.confirm_repair, None);
    }

    #[test]
    fn picking_takes_only_a_vehicle_that_can_go() {
        let mut v = demo_view();
        v.mode = RosterMode::Pick {
            activity: "Running Water".into(),
        };
        let mut r = RosterScreen {
            focus: 2,
            ..Default::default()
        };
        let out = r.handle(&press(Action::MenuAccept), &v);
        assert!(
            !out.iter().any(|e| matches!(e, RosterEvent::Pick(_))),
            "{out:?}"
        );
        r.focus = 0;
        let out = r.handle(&press(Action::MenuAccept), &v);
        assert!(out.contains(&RosterEvent::Pick(CardId::Owned(1))));
        // The loaner card can go.
        v.cards.push(VehicleCard {
            id: CardId::Loaner,
            name: "Scrap loaner".into(),
            class: "4×4 pickup".into(),
            state: CardState::Loaner,
            condition: 0.42,
            stats: Vec::new(),
            mounts: Vec::new(),
            breakdown: None,
            repair: None,
        });
        r.focus = 3;
        let out = r.handle(&press(Action::MenuAccept), &v);
        assert!(out.contains(&RosterEvent::Pick(CardId::Loaner)));
    }

    #[test]
    fn the_roster_draws_headless_in_both_modes() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &Theme::default());
        let mut v = demo_view();
        for mode in [
            RosterMode::Manage,
            RosterMode::Pick {
                activity: "Running Water".into(),
            },
        ] {
            v.mode = mode;
            let mut r = RosterScreen::default();
            let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
                r.draw(ctx, &ActionState::default(), &v, &Theme::default(), &|_| {
                    None
                });
            });
            out.textures_delta.clear();
            assert!(!out.shapes.is_empty());
        }
        // An empty garage too.
        let empty = RosterView::default();
        let mut r = RosterScreen::default();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            r.draw(
                ctx,
                &ActionState::default(),
                &empty,
                &Theme::default(),
                &|_| None,
            );
        });
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
    }
}
