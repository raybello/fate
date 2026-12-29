//! The inventory and garage screen (FATE-111): the player's vehicle on a
//! turntable in the centre, its part slots in two columns around it, a fan of
//! owned parts for the focused slot with a tooltip and stat deltas, a part
//! detail view, and an inventory grid.
//!
//! The screen draws a [`GarageView`] the client builds from the game, and
//! returns [`GarageEvent`]s (equip, turn, zoom, close). The 3D vehicle is
//! the real one, drawn by the renderer behind this layer: the client moves
//! the camera onto a turntable while the screen is open.
//!
//! Input: arrows, D-pad or left stick move the focus; Enter or Ⓐ enters a
//! slot's fan and equips; E or Ⓧ opens the detail view; Esc or Ⓑ backs out;
//! Shift and Ctrl or RB and LB switch tabs; mouse drag or the right stick
//! turns the vehicle, and the wheel or the triggers zoom. In the inventory
//! tab, F or Ⓨ cycles the slot filter and C or L3 the rarity filter.

use egui::{Align2, Color32, Painter, Pos2, Rect, Sense, Stroke, pos2, vec2};

use crate::hud::{Icons, icon};
use crate::input::ActionState;
use crate::settings::Action;
use crate::theme::Theme;

/// Which side of the vehicle a slot sits on.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Column {
    /// Weapons and the core chip.
    Left,
    /// Drivetrain, running gear, armour and systems.
    Right,
}

/// One stat bar on a card or in the detail view.
#[derive(Clone, Debug, PartialEq)]
pub struct StatBar {
    /// Name.
    pub name: String,
    /// Fill, 0..1.
    pub frac: f32,
    /// The exact value as text (`"104 kW"`).
    pub value: String,
}

/// The part detail view's content.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PartDetail {
    /// The archetype's intrinsic line.
    pub intrinsic: String,
    /// Perk columns: each a list of `(perk name, rolled)`.
    pub perk_columns: Vec<Vec<(String, bool)>>,
    /// Tuning level and its maximum.
    pub tuning: (u8, u8),
    /// Mod sockets: the fitted mod's name, or empty.
    pub mods: Vec<String>,
    /// Exact numbers.
    pub numbers: Vec<StatBar>,
    /// One line of lore.
    pub lore: String,
}

/// A part: equipped in a slot or held in the inventory.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PartCard {
    /// Inventory instance (`None` for a part the vehicle was built with).
    pub instance: Option<u64>,
    /// How many identical items this card stands for (a set of tyres).
    pub count: u32,
    /// Display name.
    pub name: String,
    /// Archetype id (`tire.all_terrain`).
    pub archetype: String,
    /// Rarity tier name.
    pub rarity: String,
    /// Icon id (`part.tire`).
    pub icon: String,
    /// Condition, 0..1.
    pub health: f32,
    /// Key stats as bars.
    pub key_stats: Vec<StatBar>,
    /// The main perk, if any.
    pub perk: Option<String>,
    /// Vehicle stat changes if fitted: `(stat, score change)`.
    pub deltas: Vec<(String, f32)>,
    /// The detail view.
    pub detail: PartDetail,
}

/// One slot around the vehicle.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotView {
    /// Stable key the client understands (a kind or anchor group).
    pub key: String,
    /// Label (`Engine`).
    pub label: String,
    /// Left or right.
    pub column: Column,
    /// The fitted part, if the vehicle has one here.
    pub fitted: Option<PartCard>,
    /// Owned parts that fit here.
    pub options: Vec<PartCard>,
    /// How many mounts this slot covers (4 for tyres).
    pub mounts: u32,
}

/// One inventory grid cell.
#[derive(Clone, Debug, PartialEq)]
pub struct InventoryCell {
    /// Display name.
    pub name: String,
    /// Rarity tier name (materials are Common).
    pub rarity: String,
    /// Icon id.
    pub icon: String,
    /// The filter group: a slot label, or `Material`.
    pub group: String,
    /// Quantity as shown (`×4`, `38 kg`).
    pub amount: String,
    /// The card, for parts (tooltip and detail).
    pub card: Option<PartCard>,
}

/// One vehicle stat on the stat block.
#[derive(Clone, Debug, PartialEq)]
pub struct StatRow {
    /// Name.
    pub name: String,
    /// Score 0–100; NaN when not estimated.
    pub score: f32,
    /// The physical value as text.
    pub raw: String,
}

/// Everything the screen shows, built by the client each frame.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct GarageView {
    /// Vehicle name.
    pub name: String,
    /// Vehicle class.
    pub class: String,
    /// The possessing alien's lineage icon id.
    pub lineage_icon: String,
    /// The slots, left column then right, top to bottom.
    pub slots: Vec<SlotView>,
    /// The stat block.
    pub stats: Vec<StatRow>,
    /// Whether parts can be equipped here (garage or workbench).
    pub can_equip: bool,
    /// Why not, when `can_equip` is false.
    pub equip_hint: String,
    /// The prompt for opening the workbench, from the player's AbilitySurge
    /// bindings ("R / D-pad →"). The client fills it in.
    pub workbench_key: String,
    /// The inventory grid.
    pub cells: Vec<InventoryCell>,
    /// A one-line message (the last swap's result).
    pub message: Option<String>,
}

/// What the screen asks the client to do.
#[derive(Clone, Debug, PartialEq)]
pub enum GarageEvent {
    /// Fit the card's item(s) into the slot.
    Equip {
        /// [`SlotView::key`].
        slot: String,
        /// The chosen card.
        card: Box<PartCard>,
    },
    /// Turn the turntable by `(yaw, pitch)` radians.
    Turn(f32, f32),
    /// Zoom: positive is closer.
    Zoom(f32),
    /// Open the workbench (FATE-136): craft, tune and repair, from the
    /// inventory tab where parts can be worked on.
    Workbench,
    /// Leave the screen.
    Close,
}

/// The two tabs.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Tab {
    /// The vehicle with its slots.
    #[default]
    Vehicle,
    /// The grid of everything held.
    Inventory,
}

/// Rarity filter order.
pub const RARITIES: [&str; 5] = ["Common", "Uncommon", "Rare", "Legendary", "Exotic"];

/// The screen's focus and navigation state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GarageScreen {
    /// Current tab.
    pub tab: Tab,
    /// Focused column (vehicle tab).
    pub column: usize,
    /// Focused row within the column.
    pub row: usize,
    /// In the focused slot's fan, with this option focused.
    pub option: Option<usize>,
    /// The detail view is open.
    pub detail: bool,
    /// Focused grid cell (inventory tab).
    pub cell: usize,
    /// Group filter (inventory tab), `None` for all.
    pub group: Option<String>,
    /// Rarity filter (inventory tab).
    pub rarity: Option<usize>,
}

impl GarageScreen {
    fn column_slots(view: &GarageView, c: usize) -> Vec<(usize, &SlotView)> {
        let want = if c == 0 { Column::Left } else { Column::Right };
        view.slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.column == want)
            .collect()
    }

    /// Focuses the slot with `key`, if there is one.
    pub fn focus_slot(&mut self, view: &GarageView, key: &str) {
        for c in 0..2 {
            if let Some(row) = Self::column_slots(view, c)
                .iter()
                .position(|(_, s)| s.key == key)
            {
                self.column = c;
                self.row = row;
                self.option = None;
            }
        }
    }

    /// The focused slot's index in `view.slots`.
    pub fn focused_slot(&self, view: &GarageView) -> Option<usize> {
        Self::column_slots(view, self.column)
            .get(self.row)
            .map(|(i, _)| *i)
    }

    /// The card the tooltip shows: the focused option, else the focused
    /// slot's fitted part (vehicle tab), else the focused cell's part.
    pub fn focused_card<'a>(&self, view: &'a GarageView) -> Option<&'a PartCard> {
        match self.tab {
            Tab::Vehicle => {
                let s = &view.slots[self.focused_slot(view)?];
                match self.option {
                    Some(o) => s.options.get(o),
                    None => s.fitted.as_ref(),
                }
            }
            Tab::Inventory => self.visible_cells(view).get(self.cell)?.card.as_ref(),
        }
    }

    /// Cells passing the filters.
    pub fn visible_cells<'a>(&self, view: &'a GarageView) -> Vec<&'a InventoryCell> {
        view.cells
            .iter()
            .filter(|c| self.group.as_ref().is_none_or(|g| &c.group == g))
            .filter(|c| self.rarity.is_none_or(|r| c.rarity == RARITIES[r]))
            .collect()
    }

    /// Handles input (`actions` this frame) and returns events, before
    /// drawing. Split from [`Self::draw`] so tests can drive it headless.
    pub fn handle(&mut self, a: &ActionState, view: &GarageView) -> Vec<GarageEvent> {
        let mut out = Vec::new();
        let p = |x: Action| a.pressed.contains(&x);
        // Turntable: right stick turns, triggers zoom (continuous).
        let v = |x: Action| a.value.get(&x).copied().unwrap_or(0.0);
        let (yaw, pitch) = a.look;
        if yaw != 0.0 || pitch != 0.0 {
            out.push(GarageEvent::Turn(yaw, pitch));
        }
        let z = v(Action::Throttle) - v(Action::Brake);
        if z.abs() > 0.05 && !a.pressed.contains(&Action::MenuUp) {
            out.push(GarageEvent::Zoom(z * 0.03));
        }
        if p(Action::ShiftUp) || p(Action::ShiftDown) {
            self.tab = match self.tab {
                Tab::Vehicle => Tab::Inventory,
                Tab::Inventory => Tab::Vehicle,
            };
            self.option = None;
            self.detail = false;
            return out;
        }
        if self.detail {
            if p(Action::MenuBack) || p(Action::Interact) {
                self.detail = false;
            }
            return out;
        }
        match self.tab {
            Tab::Vehicle => self.handle_vehicle(a, view, &mut out),
            Tab::Inventory => self.handle_inventory(a, view, &mut out),
        }
        out
    }

    fn handle_vehicle(&mut self, a: &ActionState, view: &GarageView, out: &mut Vec<GarageEvent>) {
        let p = |x: Action| a.pressed.contains(&x);
        let col = Self::column_slots(view, self.column);
        if col.is_empty() {
            self.column = 1 - self.column.min(1);
            self.row = 0;
            return;
        }
        self.row = self.row.min(col.len() - 1);
        let slot = &view.slots[col[self.row].0];
        // Towards the vehicle: right from the left column, left from the right.
        let (inward, outward) = if self.column == 0 {
            (Action::MenuRight, Action::MenuLeft)
        } else {
            (Action::MenuLeft, Action::MenuRight)
        };
        if let Some(o) = self.option {
            let n = slot.options.len();
            if n == 0 {
                self.option = None;
                return;
            }
            if p(inward) {
                self.option = Some((o + 1).min(n - 1));
            } else if p(outward) {
                if o == 0 {
                    self.option = None;
                } else {
                    self.option = Some(o - 1);
                }
            } else if p(Action::MenuAccept) {
                if view.can_equip {
                    out.push(GarageEvent::Equip {
                        slot: slot.key.clone(),
                        card: Box::new(slot.options[o].clone()),
                    });
                    self.option = None;
                }
            } else if p(Action::Interact) {
                self.detail = true;
            } else if p(Action::MenuBack) {
                self.option = None;
            } else if p(Action::MenuUp) || p(Action::MenuDown) {
                self.option = None;
                self.move_row(a, col.len());
            }
            return;
        }
        if p(Action::MenuUp) || p(Action::MenuDown) {
            self.move_row(a, col.len());
        } else if p(inward) || p(Action::MenuAccept) {
            if !slot.options.is_empty() {
                self.option = Some(0);
            } else if p(inward) {
                self.switch_column(view);
            }
        } else if p(outward) {
            self.switch_column(view);
        } else if p(Action::Interact) {
            if slot.fitted.is_some() {
                self.detail = true;
            }
        } else if p(Action::MenuBack) {
            out.push(GarageEvent::Close);
        }
    }

    fn move_row(&mut self, a: &ActionState, n: usize) {
        if a.pressed.contains(&Action::MenuDown) {
            self.row = (self.row + 1) % n;
        } else {
            self.row = (self.row + n - 1) % n;
        }
    }

    fn switch_column(&mut self, view: &GarageView) {
        let other = 1 - self.column.min(1);
        let n = Self::column_slots(view, other).len();
        if n > 0 {
            self.column = other;
            self.row = self.row.min(n - 1);
        }
    }

    fn handle_inventory(&mut self, a: &ActionState, view: &GarageView, out: &mut Vec<GarageEvent>) {
        let p = |x: Action| a.pressed.contains(&x);
        let n = self.visible_cells(view).len();
        if p(Action::Possess) {
            // Cycle the group filter through the groups present.
            let mut groups: Vec<String> = view.cells.iter().map(|c| c.group.clone()).collect();
            groups.dedup();
            groups.sort();
            groups.dedup();
            self.group = match &self.group {
                None => groups.first().cloned(),
                Some(g) => groups
                    .iter()
                    .position(|x| x == g)
                    .and_then(|i| groups.get(i + 1).cloned()),
            };
            self.cell = 0;
            return;
        }
        if p(Action::Interact) && self.focused_card(view).is_some() {
            self.detail = true;
            return;
        }
        if p(Action::AbilitySurge) && view.can_equip {
            out.push(GarageEvent::Workbench);
            return;
        }
        if p(Action::MenuAccept) && n == 0 {
            return;
        }
        if p(Action::Camera) {
            self.rarity = match self.rarity {
                None => Some(0),
                Some(r) if r + 1 < RARITIES.len() => Some(r + 1),
                Some(_) => None,
            };
            self.cell = 0;
            return;
        }
        let cols = GRID_COLUMNS;
        if n > 0 {
            if p(Action::MenuRight) {
                self.cell = (self.cell + 1).min(n - 1);
            } else if p(Action::MenuLeft) {
                self.cell = self.cell.saturating_sub(1);
            } else if p(Action::MenuDown) {
                self.cell = (self.cell + cols).min(n - 1);
            } else if p(Action::MenuUp) {
                self.cell = self.cell.saturating_sub(cols);
            }
        }
        if p(Action::MenuBack) {
            out.push(GarageEvent::Close);
        }
    }

    /// Handles input and draws the screen; returns the events.
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        actions: &ActionState,
        view: &GarageView,
        t: &Theme,
        icons: Icons<'_>,
    ) -> Vec<GarageEvent> {
        let mut out = self.handle(actions, view);
        let screen = ctx.content_rect();
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("fate-garage"));
        let p = ctx.layer_painter(layer);
        // Darken the edges, keep the vehicle in the middle clear.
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
        self.header(&p, t, view, icons, screen, m, ctx, &mut out);
        match self.tab {
            Tab::Vehicle => self.draw_vehicle(&p, t, view, icons, screen, m, ctx, &mut out),
            Tab::Inventory => self.draw_inventory(&p, t, view, icons, screen, m, ctx),
        }
        if self.detail
            && let Some(card) = self.focused_card(view)
        {
            detail(&p, t, card, icons, screen);
        }
        // Mouse: drag the centre to turn, wheel to zoom.
        let centre = Rect::from_min_max(
            pos2(screen.left() + side, screen.top() + t.px(80.0)),
            pos2(screen.right() - side, screen.bottom() - t.px(60.0)),
        );
        let resp = egui::Area::new(egui::Id::unique("fate-garage-turntable"))
            .order(egui::Order::Background)
            .fixed_pos(centre.min)
            .show(ctx, |ui| ui.allocate_rect(centre, Sense::drag()))
            .inner;
        if resp.dragged() {
            let d = resp.drag_delta();
            out.push(GarageEvent::Turn(-d.x * 0.01, d.y * 0.006));
        }
        if resp.hovered() {
            let s = ctx.input(|i| i.smooth_scroll_delta.y);
            if s != 0.0 {
                out.push(GarageEvent::Zoom(s * 0.002));
            }
        }
        // Hints.
        let hint = match (self.tab, self.detail, self.option.is_some()) {
            (_, true, _) => "Esc / Ⓑ close".to_string(),
            (Tab::Vehicle, _, true) => {
                if view.can_equip {
                    "Enter / Ⓐ equip   E / Ⓧ inspect   Esc / Ⓑ back".into()
                } else {
                    format!("{}   E / Ⓧ inspect   Esc / Ⓑ back", view.equip_hint)
                }
            }
            (Tab::Vehicle, _, false) => {
                "Enter / Ⓐ parts   E / Ⓧ inspect   drag or right stick turn   wheel or triggers zoom   Shift / RB inventory   Esc / Ⓑ close".into()
            }
            (Tab::Inventory, _, _) if view.can_equip => {
                format!(
                    "F / Ⓨ filter slot   C / L3 filter rarity   E / Ⓧ inspect   {} workbench   Shift / RB vehicle   Esc / Ⓑ close",
                    view.workbench_key
                )
            }
            (Tab::Inventory, _, _) => {
                "F / Ⓨ filter slot   C / L3 filter rarity   E / Ⓧ inspect   Shift / RB vehicle   Esc / Ⓑ close".into()
            }
        };
        t.text(
            &p,
            pos2(screen.left() + m, screen.bottom() - t.px(t.file.margin)),
            Align2::LEFT_BOTTOM,
            hint,
            t.small(),
            t.dim,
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

    #[allow(clippy::too_many_arguments)]
    fn header(
        &mut self,
        p: &Painter,
        t: &Theme,
        view: &GarageView,
        icons: Icons<'_>,
        screen: Rect,
        m: f32,
        ctx: &egui::Context,
        out: &mut Vec<GarageEvent>,
    ) {
        let _ = out;
        let ic = Rect::from_min_size(
            pos2(screen.left() + m, screen.top() + m),
            vec2(t.px(44.0), t.px(44.0)),
        );
        icon(p, t, icons, &view.lineage_icon, ic, t.violet);
        t.text(
            p,
            pos2(ic.right() + t.px(12.0), ic.top() - t.px(2.0)),
            Align2::LEFT_TOP,
            &view.name,
            t.title(),
            t.text,
        );
        t.label(
            p,
            pos2(ic.right() + t.px(12.0), ic.top() + t.px(28.0)),
            &view.class,
            t.dim,
        );
        // Tabs, top centre.
        let tabs = [("Vehicle", Tab::Vehicle), ("Inventory", Tab::Inventory)];
        let w = t.px(150.0);
        let x0 = screen.center().x - w;
        for (i, (name, tab)) in tabs.iter().enumerate() {
            let r = Rect::from_min_size(
                pos2(x0 + i as f32 * w, screen.top() + m),
                vec2(w - t.px(8.0), t.px(34.0)),
            );
            let on = self.tab == *tab;
            if on {
                t.panel(p, r);
                p.line_segment(
                    [r.left_bottom(), r.right_bottom()],
                    Stroke::new(t.px(2.0), t.cyan),
                );
            }
            let lr = t.label(p, pos2(0.0, 0.0), name, Color32::TRANSPARENT);
            t.label(
                p,
                r.center() - lr.size() * 0.5,
                name,
                if on { t.text } else { t.dim },
            );
            if clicked(ctx, ("fate-garage-tab", i), r) {
                self.tab = *tab;
                self.option = None;
                self.detail = false;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_vehicle(
        &mut self,
        p: &Painter,
        t: &Theme,
        view: &GarageView,
        icons: Icons<'_>,
        screen: Rect,
        m: f32,
        ctx: &egui::Context,
        out: &mut Vec<GarageEvent>,
    ) {
        let slot_h = t.px(64.0);
        let gap = t.px(8.0);
        let w = t.px(300.0);
        let top = screen.top() + m + t.px(90.0);
        for c in 0..2 {
            let col = Self::column_slots(view, c);
            let x = if c == 0 {
                screen.left() + m
            } else {
                screen.right() - m - w
            };
            let title = if c == 0 {
                "Weapons and core"
            } else {
                "Drivetrain and systems"
            };
            t.label(p, pos2(x, top - t.px(24.0)), title, t.dim);
            for (row, (i, s)) in col.iter().enumerate() {
                let r = Rect::from_min_size(
                    pos2(x, top + row as f32 * (slot_h + gap)),
                    vec2(w, slot_h),
                );
                let focused = self.column == c && self.row == row && !self.detail;
                let hovered = hover(ctx, ("fate-garage-slot", *i), r);
                if hovered && self.option.is_none() {
                    self.column = c;
                    self.row = row;
                }
                if clicked(ctx, ("fate-garage-slot", *i), r) {
                    self.column = c;
                    self.row = row;
                    self.option = (!s.options.is_empty()).then_some(0);
                }
                slot(p, t, s, r, focused, icons);
                if focused {
                    self.fan(p, t, view, s, r, c, icons, ctx, out);
                }
            }
        }
        // Stat block, bottom left under the weapons.
        let rows = view.stats.len() as f32;
        let sr = Rect::from_min_size(
            pos2(
                screen.left() + m,
                screen.bottom() - m - t.px(50.0) - rows * t.px(22.0) - t.px(30.0),
            ),
            vec2(w, t.px(30.0) + rows * t.px(22.0)),
        );
        t.panel(p, sr);
        t.label(
            p,
            sr.min + vec2(t.px(12.0), t.px(8.0)),
            "Vehicle stats",
            t.dim,
        );
        let deltas: Vec<(String, f32)> = self
            .focused_card(view)
            .filter(|_| self.option.is_some())
            .map(|c| c.deltas.clone())
            .unwrap_or_default();
        for (k, s) in view.stats.iter().enumerate() {
            let y = sr.top() + t.px(40.0) + k as f32 * t.px(22.0);
            t.text(
                p,
                pos2(sr.left() + t.px(12.0), y),
                Align2::LEFT_CENTER,
                &s.name,
                t.small(),
                t.text,
            );
            let bar = Rect::from_min_size(
                pos2(sr.left() + t.px(110.0), y - t.px(3.0)),
                vec2(w - t.px(170.0), t.px(6.0)),
            );
            if s.score.is_finite() {
                t.bar(p, bar, s.score / 100.0, t.text);
                if let Some((_, d)) = deltas.iter().find(|(n, _)| n == &s.name)
                    && d.abs() >= 0.5
                {
                    let c = if *d > 0.0 { t.good } else { t.danger };
                    let a = bar.left() + bar.width() * (s.score / 100.0).clamp(0.0, 1.0);
                    let b = bar.left() + bar.width() * ((s.score + d) / 100.0).clamp(0.0, 1.0);
                    p.rect_filled(
                        Rect::from_x_y_ranges(a.min(b)..=a.max(b), bar.y_range()),
                        0.0,
                        c,
                    );
                    t.text(
                        p,
                        pos2(sr.right() - t.px(12.0), y),
                        Align2::RIGHT_CENTER,
                        format!("{d:+.0}"),
                        t.small(),
                        c,
                    );
                } else {
                    t.text(
                        p,
                        pos2(sr.right() - t.px(12.0), y),
                        Align2::RIGHT_CENTER,
                        format!("{:.0}", s.score),
                        t.small(),
                        t.dim,
                    );
                }
            } else {
                p.rect_filled(bar, 0.0, Theme::fade(t.text, 0.08));
                t.text(
                    p,
                    pos2(sr.right() - t.px(12.0), y),
                    Align2::RIGHT_CENTER,
                    "–",
                    t.small(),
                    t.dim,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn fan(
        &mut self,
        p: &Painter,
        t: &Theme,
        view: &GarageView,
        s: &SlotView,
        r: Rect,
        c: usize,
        icons: Icons<'_>,
        ctx: &egui::Context,
        out: &mut Vec<GarageEvent>,
    ) {
        let size = t.px(64.0);
        let gap = t.px(6.0);
        let dir = if c == 0 { 1.0 } else { -1.0 };
        for (k, o) in s.options.iter().enumerate() {
            let x = if c == 0 {
                r.right() + gap + k as f32 * (size + gap)
            } else {
                r.left() - gap - size - k as f32 * (size + gap)
            };
            let cr = Rect::from_min_size(pos2(x, r.top()), vec2(size, size));
            let on = self.option == Some(k);
            let id = ("fate-garage-opt", s.key.as_str(), k);
            if hover(ctx, id, cr) {
                self.option = Some(k);
            }
            if clicked(ctx, id, cr) && view.can_equip {
                out.push(GarageEvent::Equip {
                    slot: s.key.clone(),
                    card: Box::new(o.clone()),
                });
            }
            card_tile(p, t, o, cr, on, icons);
        }
        let _ = dir;
        // Tooltip for the focused option, or the fitted part.
        let card = match self.option {
            Some(k) => s.options.get(k),
            None => s.fitted.as_ref(),
        };
        if let Some(card) = card {
            let n = if self.option.is_some() {
                s.options.len().max(1) as f32
            } else {
                0.0
            };
            let tw = t.px(320.0);
            let x = if c == 0 {
                r.right() + gap + n * (size + gap) + gap
            } else {
                r.left() - gap - n * (size + gap) - gap - tw
            };
            tooltip(
                p,
                t,
                card,
                pos2(x, r.top()),
                tw,
                s.fitted.as_ref().filter(|_| self.option.is_some()),
                view.can_equip || self.option.is_none(),
                &view.equip_hint,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_inventory(
        &mut self,
        p: &Painter,
        t: &Theme,
        view: &GarageView,
        icons: Icons<'_>,
        screen: Rect,
        m: f32,
        ctx: &egui::Context,
    ) {
        let top = screen.top() + m + t.px(90.0);
        // Filter chips.
        let mut x = screen.left() + m;
        let mut groups: Vec<String> = view.cells.iter().map(|c| c.group.clone()).collect();
        groups.sort();
        groups.dedup();
        let chip = |label: &str, on: bool, key: (&str, usize), x: &mut f32| -> bool {
            let w = t.px(16.0)
                + p.layout_no_wrap(label.to_string(), t.small(), t.text)
                    .size()
                    .x;
            let r = Rect::from_min_size(pos2(*x, top - t.px(34.0)), vec2(w, t.px(24.0)));
            if on {
                t.panel(p, r);
            } else {
                p.rect_stroke(
                    r,
                    0.0,
                    Stroke::new(t.px(1.0), Theme::fade(t.rule, 0.6)),
                    egui::StrokeKind::Inside,
                );
            }
            t.text(
                p,
                r.center(),
                Align2::CENTER_CENTER,
                label,
                t.small(),
                if on { t.text } else { t.dim },
            );
            *x += w + t.px(6.0);
            clicked(ctx, key, r)
        };
        if chip("All", self.group.is_none(), ("fate-chip-g", 999), &mut x) {
            self.group = None;
            self.cell = 0;
        }
        for (i, g) in groups.iter().enumerate() {
            if chip(
                g,
                self.group.as_ref() == Some(g),
                ("fate-chip-g", i),
                &mut x,
            ) {
                self.group = Some(g.clone());
                self.cell = 0;
            }
        }
        x += t.px(18.0);
        for (i, r) in RARITIES.iter().enumerate() {
            if chip(r, self.rarity == Some(i), ("fate-chip-r", i), &mut x) {
                self.rarity = if self.rarity == Some(i) {
                    None
                } else {
                    Some(i)
                };
                self.cell = 0;
            }
        }
        // Grid on the left half; the vehicle stays visible on the right.
        let cells = self.visible_cells(view);
        let size = t.px(96.0);
        let gap = t.px(8.0);
        for (k, c) in cells.iter().enumerate() {
            let (cx, cy) = ((k % GRID_COLUMNS) as f32, (k / GRID_COLUMNS) as f32);
            let r = Rect::from_min_size(
                pos2(
                    screen.left() + m + cx * (size + gap),
                    top + cy * (size + gap + t.px(16.0)),
                ),
                vec2(size, size),
            );
            let id = ("fate-garage-cell", k);
            if hover(ctx, id, r) {
                self.cell = k;
            }
            let on = self.cell == k && !self.detail;
            let col = t.rarity(&c.rarity);
            t.panel(p, r);
            p.line_segment(
                [r.left_bottom(), r.right_bottom()],
                Stroke::new(t.px(3.0), col),
            );
            if on {
                p.rect_stroke(
                    r.expand(t.px(2.0)),
                    0.0,
                    Stroke::new(t.px(2.0), t.cyan),
                    egui::StrokeKind::Outside,
                );
            }
            icon(p, t, icons, &c.icon, r.shrink(t.px(18.0)), col);
            t.text(
                p,
                r.right_top() + vec2(-t.px(6.0), t.px(4.0)),
                Align2::RIGHT_TOP,
                &c.amount,
                t.small(),
                t.text,
            );
            let name: String = c.name.chars().take(16).collect();
            t.text(
                p,
                pos2(r.left(), r.bottom() + t.px(3.0)),
                Align2::LEFT_TOP,
                name,
                t.small(),
                Theme::fade(col, 0.9),
            );
        }
        if cells.is_empty() {
            t.text(
                p,
                pos2(screen.left() + m, top + t.px(10.0)),
                Align2::LEFT_TOP,
                "Nothing here yet. Scavenge wrecks and craft at the workbench.",
                t.body(),
                t.dim,
            );
        }
        if let Some(card) = cells.get(self.cell).and_then(|c| c.card.as_ref()) {
            let r = Rect::from_min_size(
                pos2(
                    screen.left() + m + GRID_COLUMNS as f32 * (size + gap) + gap,
                    top,
                ),
                vec2(0.0, 0.0),
            );
            tooltip(p, t, card, r.min, t.px(320.0), None, true, "");
        }
    }
}

/// One part's display text (`data/part_text.ron`).
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartText {
    /// Part id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The archetype's intrinsic line.
    pub intrinsic: String,
    /// One line of lore (may be empty).
    pub lore: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PartTextFile {
    #[allow(dead_code)]
    version: u32,
    parts: Vec<PartText>,
}

/// `data/part_text.ron`, compiled in.
pub const PART_TEXT_RON: &str = include_str!("../../../data/part_text.ron");

/// The part texts, parsed once.
pub fn part_texts() -> &'static [PartText] {
    static T: std::sync::OnceLock<Vec<PartText>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        ron::from_str::<PartTextFile>(PART_TEXT_RON)
            .map(|f| f.parts)
            .expect("data/part_text.ron is valid")
    })
}

/// A part's display name: from `data/part_text.ron`, else made from its id
/// (`tire.sand_paddle` → `Sand paddle`).
pub fn part_name(id: &str) -> String {
    if let Some(t) = part_texts().iter().find(|t| t.id == id) {
        return t.name.clone();
    }
    let tail = id.rsplit('.').next().unwrap_or(id).replace('_', " ");
    let mut c = tail.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// Inventory grid width in cells.
pub const GRID_COLUMNS: usize = 5;

fn hover(ctx: &egui::Context, id: impl std::hash::Hash + std::fmt::Debug, r: Rect) -> bool {
    area(ctx, id, r).hovered()
}

fn clicked(ctx: &egui::Context, id: impl std::hash::Hash + std::fmt::Debug, r: Rect) -> bool {
    area(ctx, id, r).clicked()
}

fn area(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    r: Rect,
) -> egui::Response {
    let id = egui::Id::unique(id);
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(r.min)
        .show(ctx, |ui| ui.interact(r, id.with("r"), Sense::click()))
        .inner
}

/// A slot: label, fitted part's icon and name in its rarity colour, health.
fn slot(p: &Painter, t: &Theme, s: &SlotView, r: Rect, focused: bool, icons: Icons<'_>) {
    t.panel(p, r);
    let ic = Rect::from_min_size(
        r.min + vec2(t.px(8.0), t.px(8.0)),
        vec2(r.height() - t.px(16.0), r.height() - t.px(16.0)),
    );
    let tx = ic.right() + t.px(10.0);
    match &s.fitted {
        Some(c) => {
            let col = t.rarity(&c.rarity);
            p.line_segment([r.left_top(), r.left_bottom()], Stroke::new(t.px(3.0), col));
            icon(p, t, icons, &c.icon, ic, col);
            t.label(p, pos2(tx, r.top() + t.px(8.0)), &s.label, t.dim);
            // ×n for a slot of identical parts (`count` is 0 when mixed).
            let name = if c.count > 1 {
                format!("{}  ×{}", c.name, c.count)
            } else {
                c.name.clone()
            };
            let name = ellipsis(&name, 30);
            t.text(
                p,
                pos2(tx, r.top() + t.px(30.0)),
                Align2::LEFT_TOP,
                name,
                t.body(),
                col,
            );
            // Condition, a thin bar along the bottom.
            let hb = Rect::from_min_size(
                pos2(tx, r.bottom() - t.px(9.0)),
                vec2(r.right() - tx - t.px(10.0), t.px(3.0)),
            );
            t.bar(
                p,
                hb,
                c.health,
                if c.health < 0.35 {
                    t.danger
                } else {
                    Theme::fade(t.text, 0.6)
                },
            );
        }
        None => {
            p.add(egui::Shape::dashed_line(
                &t.chamfer_points(ic, t.px(6.0))
                    .into_iter()
                    .chain(std::iter::once(t.chamfer_points(ic, t.px(6.0))[0]))
                    .collect::<Vec<_>>(),
                Stroke::new(t.px(1.0), Theme::fade(t.dim, 0.7)),
                t.px(4.0),
                t.px(3.0),
            ));
            t.label(p, pos2(tx, r.top() + t.px(8.0)), &s.label, t.dim);
            t.text(
                p,
                pos2(tx, r.top() + t.px(30.0)),
                Align2::LEFT_TOP,
                "Empty mount",
                t.body(),
                Theme::fade(t.dim, 0.8),
            );
        }
    }
    if !s.options.is_empty() {
        t.text(
            p,
            r.right_top() + vec2(-t.px(8.0), t.px(6.0)),
            Align2::RIGHT_TOP,
            format!("{} owned", s.options.len()),
            t.small(),
            t.cyan,
        );
    }
    if focused {
        p.rect_stroke(
            r.expand(t.px(2.0)),
            0.0,
            Stroke::new(t.px(2.0), t.cyan),
            egui::StrokeKind::Outside,
        );
    }
}

/// `s` cut to `max` characters with an ellipsis.
fn ellipsis(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end_matches([',', ' ']))
}

/// The rarity's badge (FATE-112 batch 02) in `r`, tinted; nothing until its
/// texture loads (the tile's colour already tells the rarity).
fn rarity_badge(p: &Painter, icons: Icons<'_>, rarity: &str, r: Rect, tint: Color32) {
    if let Some(tex) = icons(&format!("rarity.{}", rarity.to_lowercase())) {
        p.image(
            tex,
            r,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            tint,
        );
    }
}

/// A part tile in a slot's fan.
fn card_tile(p: &Painter, t: &Theme, c: &PartCard, r: Rect, on: bool, icons: Icons<'_>) {
    let col = t.rarity(&c.rarity);
    p.rect_filled(r, 0.0, Theme::fade(crate::theme::hex(&t.file.panel), 0.9));
    p.rect_filled(
        Rect::from_min_size(
            pos2(r.left(), r.bottom() - t.px(4.0)),
            vec2(r.width(), t.px(4.0)),
        ),
        0.0,
        col,
    );
    icon(p, t, icons, &c.icon, r.shrink(t.px(12.0)), col);
    rarity_badge(
        p,
        icons,
        &c.rarity,
        Rect::from_min_size(
            r.min + vec2(t.px(3.0), t.px(3.0)),
            vec2(t.px(14.0), t.px(14.0)),
        ),
        col,
    );
    if c.count > 1 {
        t.text(
            p,
            r.right_top() + vec2(-t.px(4.0), t.px(2.0)),
            Align2::RIGHT_TOP,
            format!("×{}", c.count),
            t.small(),
            t.text,
        );
    }
    p.rect_stroke(
        r,
        0.0,
        Stroke::new(
            t.px(if on { 2.0 } else { 1.0 }),
            if on { t.cyan } else { Theme::fade(t.rule, 0.6) },
        ),
        egui::StrokeKind::Inside,
    );
}

/// The tooltip card: a rarity-coloured header, archetype, key stats, perk,
/// and the vehicle stat deltas when comparing against `against`.
#[allow(clippy::too_many_arguments)]
fn tooltip(
    p: &Painter,
    t: &Theme,
    c: &PartCard,
    at: Pos2,
    w: f32,
    against: Option<&PartCard>,
    can_equip: bool,
    hint: &str,
) {
    let col = t.rarity(&c.rarity);
    let lines = c.key_stats.len() as f32;
    let deltas: Vec<&(String, f32)> = c.deltas.iter().filter(|(_, d)| d.abs() >= 0.5).collect();
    let h = t.px(78.0)
        + lines * t.px(20.0)
        + if c.perk.is_some() { t.px(24.0) } else { 0.0 }
        + if against.is_some() {
            t.px(34.0) + deltas.len() as f32 * t.px(18.0)
        } else {
            0.0
        }
        + if !can_equip { t.px(20.0) } else { 0.0 };
    let r = Rect::from_min_size(at, vec2(w, h));
    t.panel(p, r);
    let head = Rect::from_min_size(r.min, vec2(w, t.px(50.0)));
    p.rect_filled(head, 0.0, Theme::fade(col, 0.85));
    t.text(
        p,
        head.min + vec2(t.px(12.0), t.px(6.0)),
        Align2::LEFT_TOP,
        &c.name,
        t.title(),
        Color32::from_rgb(10, 14, 20),
    );
    t.label(
        p,
        head.min + vec2(t.px(12.0), t.px(32.0)),
        &format!("{} · {}", c.rarity, c.archetype),
        Color32::from_rgba_unmultiplied(10, 14, 20, 200),
    );
    let mut y = head.bottom() + t.px(14.0);
    for s in &c.key_stats {
        t.text(
            p,
            pos2(r.left() + t.px(12.0), y),
            Align2::LEFT_CENTER,
            &s.name,
            t.small(),
            t.text,
        );
        t.bar(
            p,
            Rect::from_min_size(
                pos2(r.left() + t.px(120.0), y - t.px(3.0)),
                vec2(w - t.px(200.0), t.px(6.0)),
            ),
            s.frac,
            t.text,
        );
        t.text(
            p,
            pos2(r.right() - t.px(12.0), y),
            Align2::RIGHT_CENTER,
            &s.value,
            t.small(),
            t.dim,
        );
        y += t.px(20.0);
    }
    if let Some(perk) = &c.perk {
        t.text(
            p,
            pos2(r.left() + t.px(12.0), y + t.px(4.0)),
            Align2::LEFT_CENTER,
            format!("◆ {perk}"),
            t.small(),
            t.cyan,
        );
        y += t.px(24.0);
    }
    if let Some(eq) = against {
        t.label(
            p,
            pos2(r.left() + t.px(12.0), y + t.px(2.0)),
            &format!("vs fitted: {}", eq.name),
            t.dim,
        );
        y += t.px(32.0);
        if deltas.is_empty() {
            t.text(
                p,
                pos2(r.left() + t.px(12.0), y),
                Align2::LEFT_CENTER,
                "No change to vehicle stats",
                t.small(),
                t.dim,
            );
        }
        for (n, d) in deltas {
            let c = if *d > 0.0 { t.good } else { t.danger };
            t.text(
                p,
                pos2(r.left() + t.px(12.0), y),
                Align2::LEFT_CENTER,
                n,
                t.small(),
                t.text,
            );
            t.text(
                p,
                pos2(r.right() - t.px(12.0), y),
                Align2::RIGHT_CENTER,
                format!("{d:+.0}"),
                t.small(),
                c,
            );
            y += t.px(18.0);
        }
    }
    if !can_equip {
        t.text(
            p,
            pos2(r.left() + t.px(12.0), r.bottom() - t.px(12.0)),
            Align2::LEFT_CENTER,
            hint,
            t.small(),
            t.heat,
        );
    }
}

/// The part detail view: intrinsic, perk grid, tuning and mods, exact stat
/// bars, lore.
fn detail(p: &Painter, t: &Theme, c: &PartCard, icons: Icons<'_>, screen: Rect) {
    let w = t.px(720.0).min(screen.width() * 0.6);
    let r = Rect::from_center_size(
        screen.center(),
        vec2(w, t.px(640.0).min(screen.height() * 0.85)),
    );
    p.rect_filled(screen, 0.0, Theme::fade(Color32::from_rgb(4, 7, 11), 0.55));
    // Near-opaque, so the vehicle behind doesn't show through the text.
    p.rect_filled(r, 0.0, Theme::fade(crate::theme::hex(&t.file.panel), 0.94));
    t.panel(p, r);
    let col = t.rarity(&c.rarity);
    let pad = t.px(20.0);
    let ic = Rect::from_min_size(r.min + vec2(pad, pad), vec2(t.px(96.0), t.px(96.0)));
    p.rect_filled(ic, 0.0, Theme::fade(col, 0.18));
    icon(p, t, icons, &c.icon, ic.shrink(t.px(10.0)), col);
    let x = ic.right() + t.px(16.0);
    t.text(
        p,
        pos2(x, ic.top()),
        Align2::LEFT_TOP,
        &c.name,
        egui::FontId::new(t.px(30.0), egui::FontFamily::Name("semibold".into())),
        col,
    );
    rarity_badge(
        p,
        icons,
        &c.rarity,
        Rect::from_min_size(pos2(x, ic.top() + t.px(38.0)), vec2(t.px(16.0), t.px(16.0))),
        col,
    );
    let badge = if icons(&format!("rarity.{}", c.rarity.to_lowercase())).is_some() {
        t.px(22.0)
    } else {
        0.0
    };
    t.label(
        p,
        pos2(x + badge, ic.top() + t.px(40.0)),
        &format!("{} · {}", c.rarity, c.archetype),
        t.dim,
    );
    t.text(
        p,
        pos2(x, ic.top() + t.px(64.0)),
        Align2::LEFT_TOP,
        format!("Condition {:.0}%", c.health * 100.0),
        t.small(),
        t.text,
    );
    // Intrinsic.
    let mut y = ic.bottom() + t.px(20.0);
    t.label(p, pos2(r.left() + pad, y), "Intrinsic", t.dim);
    y += t.px(20.0);
    t.text(
        p,
        pos2(r.left() + pad, y),
        Align2::LEFT_TOP,
        &c.detail.intrinsic,
        t.body(),
        t.text,
    );
    y += t.px(34.0);
    // Perk columns: a grid, the rolled perk highlighted.
    t.label(p, pos2(r.left() + pad, y), "Perks", t.dim);
    y += t.px(22.0);
    let cell = t.px(46.0);
    if c.detail.perk_columns.is_empty() {
        t.text(
            p,
            pos2(r.left() + pad, y),
            Align2::LEFT_TOP,
            "No perk columns on this part yet: perks roll from Phase 2 (FATE-44)",
            t.small(),
            t.dim,
        );
        y += t.px(26.0);
    } else {
        let rows = c
            .detail
            .perk_columns
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0);
        for (ci, column) in c.detail.perk_columns.iter().enumerate() {
            for (ri, (name, rolled)) in column.iter().enumerate() {
                let pr = Rect::from_min_size(
                    pos2(
                        r.left() + pad + ci as f32 * (cell + t.px(10.0)),
                        y + ri as f32 * (cell + t.px(6.0)),
                    ),
                    vec2(cell, cell),
                );
                let pts = Theme::hex_points(pr.center(), cell * 0.5);
                if *rolled {
                    p.add(egui::Shape::convex_polygon(
                        pts.clone(),
                        Theme::fade(t.cyan, 0.35),
                        Stroke::new(t.px(2.0), t.cyan),
                    ));
                } else {
                    p.add(egui::Shape::closed_line(
                        pts,
                        Stroke::new(t.px(1.0), Theme::fade(t.dim, 0.7)),
                    ));
                }
                // The perk glyph (FATE-112 batch 01) with the perk's
                // initials under it; the initials alone until it loads.
                let ink = if *rolled { t.text } else { t.dim };
                let initial: String = name.chars().take(2).collect();
                // A perk's own glyph (batch 02's weapon perks), else the
                // generic one.
                let own = format!("perk.{}", name.to_lowercase().replace([' ', '-'], "_"));
                if let Some(tex) = icons(&own).or_else(|| icons("perk.generic")) {
                    p.image(
                        tex,
                        Rect::from_center_size(
                            pr.center() - vec2(0.0, cell * 0.1),
                            vec2(cell * 0.45, cell * 0.45),
                        ),
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        ink,
                    );
                    t.text(
                        p,
                        pr.center() + vec2(0.0, cell * 0.26),
                        Align2::CENTER_CENTER,
                        initial,
                        t.small(),
                        ink,
                    );
                } else {
                    t.text(
                        p,
                        pr.center(),
                        Align2::CENTER_CENTER,
                        initial,
                        t.small(),
                        ink,
                    );
                }
            }
        }
        let rolled: Vec<&str> = c
            .detail
            .perk_columns
            .iter()
            .flatten()
            .filter(|(_, r)| *r)
            .map(|(n, _)| n.as_str())
            .collect();
        let gx =
            r.left() + pad + c.detail.perk_columns.len() as f32 * (cell + t.px(10.0)) + t.px(10.0);
        for (k, n) in rolled.iter().enumerate() {
            t.text(
                p,
                pos2(gx, y + k as f32 * t.px(20.0)),
                Align2::LEFT_TOP,
                format!("◆ {n}"),
                t.small(),
                t.cyan,
            );
        }
        y += rows as f32 * (cell + t.px(6.0)) + t.px(8.0);
    }
    // Tuning and mods (Phase 2); the row is left out until a part has them.
    let (lv, max) = c.detail.tuning;
    if max > 0 || !c.detail.mods.is_empty() {
        t.label(p, pos2(r.left() + pad, y), "Tuning", t.dim);
        for k in 0..max {
            let b = Rect::from_min_size(
                pos2(
                    r.left() + pad + t.px(80.0) + k as f32 * t.px(22.0),
                    y + t.px(2.0),
                ),
                vec2(t.px(18.0), t.px(10.0)),
            );
            p.rect_filled(
                b,
                0.0,
                if k < lv {
                    t.cyan
                } else {
                    Theme::fade(t.text, 0.12)
                },
            );
        }
        let mx = r.left() + pad + t.px(80.0) + f32::from(max.max(1)) * t.px(22.0) + t.px(30.0);
        t.label(p, pos2(mx, y), "Mods", t.dim);
        for (k, md) in c.detail.mods.iter().enumerate() {
            let b = Rect::from_min_size(
                pos2(mx + t.px(56.0) + k as f32 * t.px(34.0), y - t.px(4.0)),
                vec2(t.px(28.0), t.px(22.0)),
            );
            p.rect_stroke(
                b,
                0.0,
                Stroke::new(
                    t.px(1.0),
                    if md.is_empty() {
                        Theme::fade(t.dim, 0.6)
                    } else {
                        t.cyan
                    },
                ),
                egui::StrokeKind::Inside,
            );
        }
        y += t.px(32.0);
    }
    // Exact numbers: two columns of bars.
    let colw = (w - 3.0 * pad) / 2.0;
    for (k, s) in c.detail.numbers.iter().enumerate() {
        let (cx, cy) = ((k % 2) as f32, (k / 2) as f32);
        let x0 = r.left() + pad + cx * (colw + pad);
        let yy = y + cy * t.px(26.0);
        t.text(
            p,
            pos2(x0, yy),
            Align2::LEFT_CENTER,
            &s.name,
            t.small(),
            t.text,
        );
        t.bar(
            p,
            Rect::from_min_size(
                pos2(x0 + t.px(100.0), yy - t.px(3.0)),
                vec2(colw - t.px(190.0), t.px(6.0)),
            ),
            s.frac,
            t.text,
        );
        t.text(
            p,
            pos2(x0 + colw, yy),
            Align2::RIGHT_CENTER,
            &s.value,
            t.small(),
            t.dim,
        );
    }
    // Lore, at the bottom.
    t.text(
        p,
        pos2(r.left() + pad, r.bottom() - pad),
        Align2::LEFT_BOTTOM,
        format!("“{}”", c.detail.lore),
        t.small(),
        Theme::fade(t.text, 0.7),
    );
}

/// A representative view for screenshots and tests.
pub fn demo_view() -> GarageView {
    let bar = |n: &str, f: f32, v: &str| StatBar {
        name: n.into(),
        frac: f,
        value: v.into(),
    };
    let tyre = |name: &str,
                rarity: &str,
                inst: u64,
                count: u32,
                grip: f32,
                trac: f32,
                deltas: Vec<(&str, f32)>| PartCard {
        instance: Some(inst),
        count,
        name: name.into(),
        archetype: "tire".into(),
        rarity: rarity.into(),
        icon: "part.tire".into(),
        health: 1.0,
        key_stats: vec![
            bar("Grip", grip / 100.0, &format!("{grip:.0}")),
            bar("Traction", trac / 100.0, &format!("{trac:.0}")),
        ],
        perk: (rarity != "Common").then(|| "Sure Footing".to_string()),
        deltas: deltas
            .into_iter()
            .map(|(n, d)| (n.to_string(), d))
            .collect(),
        detail: PartDetail {
            intrinsic: "Off-road carcass: tread bites loose ground".into(),
            perk_columns: vec![
                vec![
                    ("Sure Footing".into(), true),
                    ("Mud Shedder".into(), false),
                    ("Cold Rubber".into(), false),
                ],
                vec![("Rim Guard".into(), false), ("Bead Lock".into(), true)],
            ],
            tuning: (2, 5),
            mods: vec!["".into(), "".into()],
            numbers: vec![
                bar("Grip", grip / 100.0, &format!("{grip:.0}")),
                bar("Traction", trac / 100.0, &format!("{trac:.0}")),
                bar("Radius", 0.4, "0.37 m"),
                bar("Mass", 0.3, "22 kg"),
            ],
            lore: "Bought off a convoy that never made it to the coast.".into(),
        },
    };
    let fitted = |label: &str, name: &str, icon: &str, rarity: &str| PartCard {
        name: name.into(),
        archetype: label.to_lowercase(),
        rarity: rarity.into(),
        icon: icon.into(),
        health: 0.82,
        count: 1,
        ..Default::default()
    };
    let slot = |key: &str,
                label: &str,
                column: Column,
                f: Option<PartCard>,
                options: Vec<PartCard>,
                mounts: u32| SlotView {
        key: key.into(),
        label: label.into(),
        column,
        fitted: f,
        options,
        mounts,
    };
    GarageView {
        name: "Utility pickup".into(),
        class: "Light truck · Possessed".into(),
        lineage_icon: "super.resonance_overload".into(),
        slots: vec![
            slot(
                "mount:ANCHOR_mount_bed",
                "BED H",
                Column::Left,
                None,
                vec![],
                1,
            ),
            slot(
                "mount:ANCHOR_mount_hood",
                "HOOD L",
                Column::Left,
                None,
                vec![],
                1,
            ),
            slot(
                "chip",
                "Core chip",
                Column::Left,
                Some(fitted("Chip", "Core chip", "part.core_chip", "Exotic")),
                vec![],
                1,
            ),
            slot(
                "engine",
                "Engine",
                Column::Right,
                Some(fitted("Engine", "Rusted inline-4", "part.engine", "Common")),
                vec![],
                1,
            ),
            slot(
                "trans",
                "Transmission",
                Column::Right,
                Some(fitted(
                    "Transmission",
                    "Manual 5-speed",
                    "part.transmission",
                    "Common",
                )),
                vec![],
                1,
            ),
            slot(
                "diff",
                "Differential",
                Column::Right,
                Some(fitted(
                    "Differential",
                    "Open differential",
                    "part.differential",
                    "Common",
                )),
                vec![],
                1,
            ),
            slot(
                "susp",
                "Suspension",
                Column::Right,
                Some(fitted(
                    "Suspension",
                    "Trailing arms",
                    "part.suspension",
                    "Common",
                )),
                vec![],
                4,
            ),
            slot(
                "tire",
                "Tyres",
                Column::Right,
                Some(fitted("Tire", "Street tyres", "part.tire", "Common")),
                vec![
                    tyre(
                        "All-terrain tyres",
                        "Uncommon",
                        7,
                        4,
                        58.0,
                        72.0,
                        vec![("Traction", 14.0), ("Grip", -4.0), ("Handling", -3.0)],
                    ),
                    tyre(
                        "Mud tyres",
                        "Rare",
                        11,
                        4,
                        45.0,
                        88.0,
                        vec![("Traction", 28.0), ("Grip", -17.0), ("Top speed", -2.0)],
                    ),
                ],
                4,
            ),
            slot("brake", "Brakes", Column::Right, None, vec![], 1),
            slot(
                "armour",
                "Armour",
                Column::Right,
                Some(fitted("Panel", "Stock panels", "part.panel_hood", "Common")),
                vec![],
                6,
            ),
            slot(
                "battery",
                "Power cell",
                Column::Right,
                Some(fitted(
                    "Battery",
                    "Lead-acid cell",
                    "part.battery",
                    "Common",
                )),
                vec![],
                1,
            ),
            slot("cooling", "Cooling", Column::Right, None, vec![], 1),
            slot("utility", "Utility", Column::Right, None, vec![], 1),
        ],
        stats: [
            ("Top speed", 48.0, "121 km/h"),
            ("Acceleration", 35.0, "52 kW/t"),
            ("Handling", 52.0, "52"),
            ("Grip", 62.0, "62"),
            ("Traction", 58.0, "58"),
            ("Durability", 44.0, "4400 hp"),
            ("Payload", f32::NAN, "–"),
            ("Efficiency", f32::NAN, "–"),
            ("Resonance", f32::NAN, "–"),
        ]
        .iter()
        .map(|(n, s, r)| StatRow {
            name: (*n).into(),
            score: *s,
            raw: (*r).into(),
        })
        .collect(),
        can_equip: true,
        equip_hint: "Equip at a garage or workbench".into(),
        workbench_key: crate::workbench::surge_prompt(&crate::settings::Settings::default()),
        cells: vec![
            InventoryCell {
                name: "All-terrain tyres".into(),
                rarity: "Uncommon".into(),
                icon: "part.tire".into(),
                group: "Tyres".into(),
                amount: "×4".into(),
                card: None,
            },
            InventoryCell {
                name: "Mud tyres".into(),
                rarity: "Rare".into(),
                icon: "part.tire".into(),
                group: "Tyres".into(),
                amount: "×4".into(),
                card: None,
            },
            InventoryCell {
                name: "Armour sheet".into(),
                rarity: "Common".into(),
                icon: "part.panel_hood".into(),
                group: "Armour".into(),
                amount: "×1".into(),
                card: None,
            },
            InventoryCell {
                name: "Scrap steel".into(),
                rarity: "Common".into(),
                icon: "material.scrap_steel".into(),
                group: "Material".into(),
                amount: "38 kg".into(),
                card: None,
            },
            InventoryCell {
                name: "Rubber".into(),
                rarity: "Common".into(),
                icon: "material.rubber".into(),
                group: "Material".into(),
                amount: "9 kg".into(),
                card: None,
            },
            InventoryCell {
                name: "Copper wire".into(),
                rarity: "Common".into(),
                icon: "material.copper_wire".into(),
                group: "Material".into(),
                amount: "2 kg".into(),
                card: None,
            },
        ],
        message: None,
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

    fn tyre_slot(v: &GarageView) -> (usize, usize) {
        let right: Vec<_> = v
            .slots
            .iter()
            .filter(|s| s.column == Column::Right)
            .collect();
        (1, right.iter().position(|s| s.key == "tire").unwrap())
    }

    #[test]
    fn gamepad_reaches_a_part_and_equips_it() {
        let v = demo_view();
        let mut g = GarageScreen::default();
        // Start on the left column's first slot.
        // The light mount has no options: Right switches column.
        g.handle(&press(Action::MenuRight), &v);
        assert_eq!(g.column, 1);
        let (_, row) = tyre_slot(&v);
        for _ in 0..row {
            g.handle(&press(Action::MenuDown), &v);
        }
        assert_eq!(
            g.focused_slot(&v).map(|i| v.slots[i].key.as_str()),
            Some("tire")
        );
        // Accept enters the fan; Left (inward on the right column) moves on.
        g.handle(&press(Action::MenuAccept), &v);
        assert_eq!(g.option, Some(0));
        g.handle(&press(Action::MenuLeft), &v);
        assert_eq!(g.option, Some(1));
        assert_eq!(
            g.focused_card(&v).map(|c| c.name.as_str()),
            Some("Mud tyres")
        );
        // Inspect, close, equip.
        g.handle(&press(Action::Interact), &v);
        assert!(g.detail);
        g.handle(&press(Action::MenuBack), &v);
        assert!(!g.detail);
        let ev = g.handle(&press(Action::MenuAccept), &v);
        assert!(
            matches!(&ev[..], [GarageEvent::Equip { slot, card }] if slot == "tire" && card.instance == Some(11))
        );
        // Back from the slot list closes the screen.
        assert_eq!(
            g.handle(&press(Action::MenuBack), &v),
            vec![GarageEvent::Close]
        );
    }

    #[test]
    fn equipping_is_refused_away_from_the_garage() {
        let mut v = demo_view();
        v.can_equip = false;
        let mut g = GarageScreen {
            column: 1,
            row: tyre_slot(&v).1,
            ..Default::default()
        };
        g.handle(&press(Action::MenuAccept), &v);
        assert_eq!(g.option, Some(0));
        assert!(g.handle(&press(Action::MenuAccept), &v).is_empty());
    }

    #[test]
    fn the_inventory_opens_the_workbench_where_parts_can_be_worked_on() {
        let mut v = demo_view();
        let mut s = GarageScreen {
            tab: Tab::Inventory,
            ..Default::default()
        };
        v.can_equip = true;
        assert_eq!(
            s.handle(&press(Action::AbilitySurge), &v),
            vec![GarageEvent::Workbench]
        );
        v.can_equip = false;
        assert!(s.handle(&press(Action::AbilitySurge), &v).is_empty());
    }

    #[test]
    fn the_workbench_prompt_names_the_surge_bindings() {
        use crate::settings::{Input, Settings};
        let mut settings = Settings::default();
        assert_eq!(crate::workbench::surge_prompt(&settings), "R / D-pad →");
        settings.rebind(Action::AbilitySurge, Input::Key("G".into()));
        assert_eq!(crate::workbench::surge_prompt(&settings), "G / D-pad →");
    }

    #[test]
    fn inventory_filters_by_group_and_rarity() {
        let v = demo_view();
        let mut g = GarageScreen::default();
        g.handle(&press(Action::ShiftUp), &v);
        assert_eq!(g.tab, Tab::Inventory);
        assert_eq!(g.visible_cells(&v).len(), 6);
        g.handle(&press(Action::Possess), &v); // first group alphabetically: Armour
        assert_eq!(g.group.as_deref(), Some("Armour"));
        assert_eq!(g.visible_cells(&v).len(), 1);
        g.group = None;
        g.rarity = Some(2); // Rare
        assert_eq!(
            g.visible_cells(&v)
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["Mud tyres"]
        );
    }

    #[test]
    fn part_text_parses_and_names_fall_back() {
        assert!(part_texts().len() >= 29);
        assert_eq!(part_name("tire.mud"), "Mud tyres");
        assert_eq!(part_name("tire.unknown_thing"), "Unknown thing");
    }

    #[test]
    fn the_screen_draws_headless() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &Theme::default());
        let v = demo_view();
        let mut g = GarageScreen {
            column: 1,
            row: tyre_slot(&v).1,
            option: Some(1),
            ..Default::default()
        };
        for detail in [false, true] {
            g.detail = detail;
            let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
                g.draw(ctx, &ActionState::default(), &v, &Theme::default(), &|_| {
                    None
                });
            });
            out.textures_delta.clear();
            assert!(!out.shapes.is_empty());
        }
    }
}
