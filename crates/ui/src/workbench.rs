//! The workbench (FATE-136): crafting, tuning and repairing spare parts at
//! the camp's stations.
//!
//! Two tabs. **Craft** lists what the stations can make: each recipe, and
//! each unlocked pattern at every rarity the stations allow. The focused
//! one shows its cost against what the player holds, one perk picker per
//! perk column, and the craft. **Parts** lists the spare parts (not fitted)
//! with their condition and tuning, and offers Tune and Repair with their
//! costs. Every action asks twice: the first press shows what it takes, the
//! second does it. The client sends the craft, tune or repair to the store
//! and shows the result in the message line.
//!
//! Input: ↑↓ or the D-pad choose; ←→ change the focused perk column's
//! perk, and Tab (or Enter on a perk column) moves between columns;
//! Shift and Ctrl or RB and LB switch tabs; Enter or Ⓐ crafts; E or Ⓧ tunes
//! and R or ▶ repairs a spare part; Esc or Ⓑ cancels a confirm, then closes.

use egui::{Align2, Color32, Painter, Rect, Stroke, pos2, vec2};

use crate::input::ActionState;
use crate::settings::Action;
use crate::theme::Theme;

/// One material of a cost, against what the player holds.
#[derive(Clone, Debug, PartialEq)]
pub struct CostLine {
    /// The material's name.
    pub material: String,
    /// Grams held.
    pub have: u32,
    /// Grams needed.
    pub need: u32,
}

impl CostLine {
    /// Whether enough is held.
    pub fn met(&self) -> bool {
        self.have >= self.need
    }
}

/// Whether every line of `cost` is met.
pub fn affordable(cost: &[CostLine]) -> bool {
    cost.iter().all(CostLine::met)
}

/// One thing the stations can make.
#[derive(Clone, Debug, PartialEq)]
pub struct CraftRow {
    /// The output's name (`"Armour sheet"`).
    pub name: String,
    /// Its rarity tier (`"Uncommon"`), for the colour and the label.
    pub rarity: String,
    /// The station it is made at (`"Workbench"`, `"Smelter"`).
    pub station: String,
    /// Items one craft makes.
    pub count: u32,
    /// Seconds a craft takes.
    pub seconds: f32,
    /// What it costs.
    pub cost: Vec<CostLine>,
    /// Perks to choose: one per column.
    pub columns: u8,
    /// The pattern's unlocked perks, by name, for every column.
    pub perks: Vec<String>,
    /// From a pattern (not a plain recipe).
    pub pattern: bool,
}

/// One spare part: tune it or repair it.
#[derive(Clone, Debug, PartialEq)]
pub struct SpareRow {
    /// Name.
    pub name: String,
    /// Rarity tier.
    pub rarity: String,
    /// Condition, 0 to 1.
    pub condition: f32,
    /// Its perks, by name.
    pub perks: Vec<String>,
    /// Tuning: (level, cap) of the stat a tune raises, and the stat's name.
    pub tuning: Option<(u8, u8, String)>,
    /// What the next tune level costs; `None` when it cannot be tuned (a
    /// Common, or at the cap).
    pub tune_cost: Option<Vec<CostLine>>,
    /// Why it cannot be tuned, when it cannot.
    pub tune_off: Option<String>,
    /// What repairing it to full costs; `None` when it cannot be repaired.
    pub repair_cost: Option<Vec<CostLine>>,
    /// Why it cannot be repaired, when it cannot (`"undamaged"`).
    pub repair_off: Option<String>,
}

/// A craft at the stations, still running.
#[derive(Clone, Debug, PartialEq)]
pub struct JobLine {
    /// What it makes (`"4 × Street tyres"`).
    pub what: String,
    /// Seconds left; 0 while it waits for the store's answer.
    pub seconds_left: f32,
}

/// What the screen draws, built by the client from the game.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkbenchView {
    /// What the stations can make.
    pub crafts: Vec<CraftRow>,
    /// Spare parts.
    pub spares: Vec<SpareRow>,
    /// Crafts running.
    pub jobs: Vec<JobLine>,
    /// The stations the camp has, by name, for the title.
    pub stations: Vec<String>,
    /// A one-line message (the last action's result).
    pub message: Option<String>,
}

/// What the screen asks the client to do.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkbenchEvent {
    /// Craft row `row` with perk `perks[c]` (an index into the row's perks)
    /// in column `c`, confirmed.
    Craft {
        /// The craft row.
        row: usize,
        /// The chosen perk for each column.
        perks: Vec<usize>,
    },
    /// Tune spare part `n` one level, confirmed.
    Tune(usize),
    /// Repair spare part `n`, confirmed.
    Repair(usize),
    /// Leave the screen.
    Close,
}

/// Which list is shown.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    /// What the stations can make.
    #[default]
    Craft,
    /// Spare parts.
    Parts,
}

/// What a first press is waiting to confirm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    /// The focused craft, with these perks.
    Craft(usize, Vec<usize>),
    /// Tune this spare part.
    Tune(usize),
    /// Repair this spare part.
    Repair(usize),
}

/// The screen's focus and choices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkbenchScreen {
    /// The tab shown.
    pub tab: Tab,
    /// Focused craft row.
    pub craft: usize,
    /// Focused spare part.
    pub spare: usize,
    /// The focused perk column of the focused craft.
    pub column: usize,
    /// The chosen perk for each column of the focused craft.
    pub perks: Vec<usize>,
    /// An action pressed once: the next press of the same key does it.
    pub confirm: Option<Confirm>,
}

impl WorkbenchScreen {
    /// The focused craft row.
    pub fn focused_craft<'a>(&self, view: &'a WorkbenchView) -> Option<&'a CraftRow> {
        view.crafts.get(self.craft)
    }

    /// The focused spare part.
    pub fn focused_spare<'a>(&self, view: &'a WorkbenchView) -> Option<&'a SpareRow> {
        view.spares.get(self.spare)
    }

    /// The chosen perks for the focused craft: one per column, distinct.
    fn chosen(&self, row: &CraftRow) -> Vec<usize> {
        let n = row.perks.len();
        (0..usize::from(row.columns))
            .map(|c| self.perks.get(c).copied().unwrap_or(c) % n.max(1))
            .collect()
    }

    /// Whether the chosen perks are one per column and distinct.
    fn perks_ok(&self, row: &CraftRow) -> bool {
        let c = self.chosen(row);
        let mut seen = std::collections::BTreeSet::new();
        row.perks.len() >= c.len() && c.iter().all(|i| seen.insert(*i))
    }

    fn reset_choice(&mut self, view: &WorkbenchView) {
        let cols = self
            .focused_craft(view)
            .map_or(0, |r| usize::from(r.columns));
        self.column = 0;
        self.perks = (0..cols).collect();
        self.confirm = None;
    }

    /// Applies this frame's actions; returns what the client should do.
    pub fn handle(&mut self, a: &ActionState, view: &WorkbenchView) -> Vec<WorkbenchEvent> {
        let mut out = Vec::new();
        let p = |x: Action| a.pressed.contains(&x);
        if p(Action::MenuBack) {
            if self.confirm.take().is_none() {
                out.push(WorkbenchEvent::Close);
            }
            return out;
        }
        if p(Action::ShiftUp) || p(Action::ShiftDown) {
            self.tab = match self.tab {
                Tab::Craft => Tab::Parts,
                Tab::Parts => Tab::Craft,
            };
            self.confirm = None;
            return out;
        }
        match self.tab {
            Tab::Craft => self.handle_craft(a, view, &mut out),
            Tab::Parts => self.handle_parts(a, view, &mut out),
        }
        out
    }

    fn handle_craft(
        &mut self,
        a: &ActionState,
        view: &WorkbenchView,
        out: &mut Vec<WorkbenchEvent>,
    ) {
        let p = |x: Action| a.pressed.contains(&x);
        let n = view.crafts.len();
        if n == 0 {
            return;
        }
        let was = self.craft.min(n - 1);
        self.craft = was;
        if p(Action::MenuUp) {
            self.craft = (self.craft + n - 1) % n;
        }
        if p(Action::MenuDown) {
            self.craft = (self.craft + 1) % n;
        }
        if self.craft != was || self.perks.len() != usize::from(view.crafts[self.craft].columns) {
            self.reset_choice(view);
        }
        let row = &view.crafts[self.craft];
        let cols = usize::from(row.columns);
        if cols > 0 && !row.perks.is_empty() {
            let k = row.perks.len();
            if p(Action::MenuRight) {
                self.perks[self.column] = (self.perks[self.column] + 1) % k;
                self.confirm = None;
            }
            if p(Action::MenuLeft) {
                self.perks[self.column] = (self.perks[self.column] + k - 1) % k;
                self.confirm = None;
            }
            if p(Action::Interact) {
                self.column = (self.column + 1) % cols;
            }
        }
        if p(Action::MenuAccept) {
            let perks = self.chosen(row);
            if !affordable(&row.cost) || !self.perks_ok(row) {
                return;
            }
            let c = Confirm::Craft(self.craft, perks.clone());
            if self.confirm.as_ref() == Some(&c) {
                self.confirm = None;
                out.push(WorkbenchEvent::Craft {
                    row: self.craft,
                    perks,
                });
            } else {
                self.confirm = Some(c);
            }
        }
    }

    fn handle_parts(
        &mut self,
        a: &ActionState,
        view: &WorkbenchView,
        out: &mut Vec<WorkbenchEvent>,
    ) {
        let p = |x: Action| a.pressed.contains(&x);
        let n = view.spares.len();
        if n == 0 {
            return;
        }
        let was = self.spare.min(n - 1);
        self.spare = was;
        if p(Action::MenuUp) {
            self.spare = (self.spare + n - 1) % n;
        }
        if p(Action::MenuDown) {
            self.spare = (self.spare + 1) % n;
        }
        if self.spare != was {
            self.confirm = None;
        }
        let s = &view.spares[self.spare];
        let mut two_press = |c: Confirm, ev: WorkbenchEvent, ok: bool| {
            if !ok {
                return;
            }
            if self.confirm.as_ref() == Some(&c) {
                self.confirm = None;
                out.push(ev);
            } else {
                self.confirm = Some(c);
            }
        };
        if p(Action::Interact) {
            let ok = s.tune_cost.as_ref().is_some_and(|c| affordable(c));
            two_press(
                Confirm::Tune(self.spare),
                WorkbenchEvent::Tune(self.spare),
                ok,
            );
        } else if p(Action::AbilitySurge) {
            let ok = s.repair_cost.as_ref().is_some_and(|c| affordable(c));
            two_press(
                Confirm::Repair(self.spare),
                WorkbenchEvent::Repair(self.spare),
                ok,
            );
        }
    }

    /// Draws the workbench and applies input; returns what the client should
    /// do.
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        actions: &ActionState,
        view: &WorkbenchView,
        t: &Theme,
    ) -> Vec<WorkbenchEvent> {
        let out = self.handle(actions, view);
        let screen = ctx.content_rect();
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("fate-workbench"));
        let p = ctx.layer_painter(layer);
        p.rect_filled(
            screen,
            0.0,
            Theme::fade(crate::theme::hex(&t.file.panel), 0.82),
        );
        let m = t.px(t.file.margin * 1.5);
        t.text(
            &p,
            pos2(screen.left() + m, screen.top() + m),
            Align2::LEFT_TOP,
            "Workbench",
            t.title(),
            t.text,
        );
        let stations = if view.stations.is_empty() {
            "NO STATIONS".to_string()
        } else {
            view.stations.join(" · ").to_uppercase()
        };
        t.label(
            &p,
            pos2(screen.left() + m, screen.top() + m + t.px(34.0)),
            &stations,
            t.cyan,
        );
        // Tabs.
        let tabs_y = screen.top() + m + t.px(62.0);
        let mut x = screen.left() + m;
        for (tab, name) in [(Tab::Craft, "CRAFT"), (Tab::Parts, "PARTS")] {
            let on = self.tab == tab;
            let r = t.label(&p, pos2(x, tabs_y), name, if on { t.text } else { t.dim });
            if on {
                p.line_segment(
                    [
                        pos2(r.left(), r.bottom() + t.px(4.0)),
                        pos2(r.right(), r.bottom() + t.px(4.0)),
                    ],
                    Stroke::new(t.px(2.0), t.cyan),
                );
            }
            x = r.right() + t.px(28.0);
        }
        let list_w = screen.width() * 0.36;
        let list = Rect::from_min_max(
            pos2(screen.left() + m, tabs_y + t.px(30.0)),
            pos2(screen.left() + m + list_w, screen.bottom() - t.px(80.0)),
        );
        let detail = Rect::from_min_max(
            pos2(list.right() + m, list.top()),
            pos2(screen.right() - m, list.bottom()),
        );
        match self.tab {
            Tab::Craft => {
                self.draw_crafts(&p, t, view, list);
                if let Some(row) = self.focused_craft(view) {
                    self.draw_craft_detail(&p, t, row, detail);
                } else {
                    t.text(
                        &p,
                        list.min,
                        Align2::LEFT_TOP,
                        "Nothing to craft here yet.",
                        t.body(),
                        t.dim,
                    );
                }
            }
            Tab::Parts => {
                self.draw_spares(&p, t, view, list);
                if let Some(s) = self.focused_spare(view) {
                    self.draw_spare_detail(&p, t, s, detail);
                } else {
                    t.text(
                        &p,
                        list.min,
                        Align2::LEFT_TOP,
                        "No spare parts. Parts taken off a vehicle wait here.",
                        t.body(),
                        t.dim,
                    );
                }
            }
        }
        // Running crafts, bottom right.
        let mut jy = screen.bottom() - t.px(70.0);
        for j in view.jobs.iter().rev().take(3) {
            let left = if j.seconds_left > 0.0 {
                format!("{:.0} s", j.seconds_left.ceil())
            } else {
                "waiting for the store".into()
            };
            t.text(
                &p,
                pos2(screen.right() - m, jy),
                Align2::RIGHT_BOTTOM,
                format!("{}  ·  {left}", j.what),
                t.small(),
                t.cyan,
            );
            jy -= t.px(20.0);
        }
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
        t.text(
            &p,
            pos2(screen.left() + m, screen.bottom() - t.px(t.file.margin)),
            Align2::LEFT_BOTTOM,
            self.hint(view),
            t.small(),
            t.dim,
        );
        out
    }

    fn hint(&self, view: &WorkbenchView) -> String {
        match (&self.confirm, self.tab) {
            (Some(Confirm::Craft(..)), _) => "Enter / Ⓐ craft it   Esc / Ⓑ cancel".into(),
            (Some(Confirm::Tune(_)), _) => "E / Ⓧ tune it   Esc / Ⓑ cancel".into(),
            (Some(Confirm::Repair(_)), _) => "R / ▶ repair it   Esc / Ⓑ cancel".into(),
            (None, Tab::Craft) => {
                let perks = if self.focused_craft(view).is_some_and(|r| r.columns > 0) {
                    "   ←→ perk   E / Ⓧ next column"
                } else {
                    ""
                };
                format!(
                    "↑↓ / D-pad choose{perks}   Enter / Ⓐ craft   Shift / RB parts   Esc / Ⓑ close"
                )
            }
            (None, Tab::Parts) => {
                "↑↓ / D-pad choose   E / Ⓧ tune   R / ▶ repair   Shift / RB craft   Esc / Ⓑ close"
                    .into()
            }
        }
    }

    fn row_box(t: &Theme, p: &Painter, r: Rect, focused: bool, stripe: Color32) {
        p.rect_filled(
            r,
            0.0,
            Theme::fade(
                crate::theme::hex(&t.file.panel),
                if focused { 0.95 } else { 0.6 },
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
        p.rect_filled(
            Rect::from_min_size(r.min, vec2(t.px(4.0), r.height())),
            0.0,
            stripe,
        );
    }

    /// The rows that fit in `list`, around the focused one.
    fn window(n: usize, focus: usize, fit: usize) -> std::ops::Range<usize> {
        if n <= fit {
            return 0..n;
        }
        let start = focus.saturating_sub(fit / 2).min(n - fit);
        start..start + fit
    }

    fn draw_crafts(&self, p: &Painter, t: &Theme, view: &WorkbenchView, list: Rect) {
        let h = t.px(58.0);
        let gap = t.px(6.0);
        let fit = ((list.height() + gap) / (h + gap)).floor().max(1.0) as usize;
        let range = Self::window(view.crafts.len(), self.craft, fit);
        for (k, i) in range.enumerate() {
            let c = &view.crafts[i];
            let r = Rect::from_min_size(
                pos2(list.left(), list.top() + k as f32 * (h + gap)),
                vec2(list.width(), h),
            );
            let col = t.rarity(&c.rarity);
            Self::row_box(t, p, r, i == self.craft, col);
            let pad = t.px(14.0);
            let ok = affordable(&c.cost);
            let name = if c.count > 1 {
                format!("{} × {}", c.count, c.name)
            } else {
                c.name.clone()
            };
            t.text(
                p,
                r.min + vec2(pad, t.px(8.0)),
                Align2::LEFT_TOP,
                name,
                t.body(),
                if ok { t.text } else { t.dim },
            );
            let tag = if c.pattern {
                format!(
                    "{} · PATTERN · {}",
                    c.rarity.to_uppercase(),
                    c.station.to_uppercase()
                )
            } else {
                format!("{} · {}", c.rarity.to_uppercase(), c.station.to_uppercase())
            };
            t.text(
                p,
                r.min + vec2(pad, t.px(32.0)),
                Align2::LEFT_TOP,
                tag,
                t.small(),
                col,
            );
            t.text(
                p,
                pos2(r.right() - pad, r.top() + t.px(10.0)),
                Align2::RIGHT_TOP,
                if ok { "READY" } else { "MISSING" },
                t.small(),
                if ok { t.good } else { t.heat },
            );
        }
    }

    fn draw_cost(p: &Painter, t: &Theme, cost: &[CostLine], left: f32, w: f32, y: &mut f32) {
        for c in cost {
            t.text(
                p,
                pos2(left, *y),
                Align2::LEFT_TOP,
                &c.material,
                t.small(),
                t.text,
            );
            t.text(
                p,
                pos2(left + w, *y),
                Align2::RIGHT_TOP,
                format!(
                    "{} / {}",
                    crate::roster::grams(c.have),
                    crate::roster::grams(c.need)
                ),
                t.small(),
                if c.met() { t.good } else { t.danger },
            );
            let bar = Rect::from_min_size(pos2(left, *y + t.px(18.0)), vec2(w, t.px(4.0)));
            let frac = if c.need == 0 {
                1.0
            } else {
                (c.have as f32 / c.need as f32).min(1.0)
            };
            t.bar(p, bar, frac, if c.met() { t.good } else { t.danger });
            *y += t.px(30.0);
        }
    }

    fn draw_craft_detail(&self, p: &Painter, t: &Theme, row: &CraftRow, d: Rect) {
        let r = Rect::from_min_max(d.min, pos2(d.right(), d.bottom()));
        t.panel(p, r);
        let pad = t.px(20.0);
        let left = r.left() + pad;
        let w = r.width() - pad * 2.0;
        let mut y = r.top() + pad;
        t.text(
            p,
            pos2(left, y),
            Align2::LEFT_TOP,
            &row.name,
            t.title(),
            t.text,
        );
        y += t.px(36.0);
        t.label(
            p,
            pos2(left, y),
            &format!(
                "{} · {} · {:.0} S{}",
                row.rarity.to_uppercase(),
                row.station.to_uppercase(),
                row.seconds,
                if row.count > 1 {
                    format!(" · MAKES {}", row.count)
                } else {
                    String::new()
                }
            ),
            t.rarity(&row.rarity),
        );
        y += t.px(32.0);
        t.label(p, pos2(left, y), "COST", t.dim);
        y += t.px(22.0);
        Self::draw_cost(p, t, &row.cost, left, w, &mut y);
        if row.columns > 0 {
            y += t.px(8.0);
            t.label(p, pos2(left, y), "PERKS", t.dim);
            y += t.px(22.0);
            let chosen = self.chosen(row);
            let ok = self.perks_ok(row);
            for (c, i) in chosen.iter().enumerate() {
                let on = c == self.column;
                let chip = Rect::from_min_size(pos2(left, y), vec2(w, t.px(30.0)));
                p.rect_filled(chip, 0.0, Theme::fade(t.cyan, if on { 0.16 } else { 0.06 }));
                if on {
                    p.rect_stroke(
                        chip,
                        0.0,
                        Stroke::new(t.px(1.5), t.cyan),
                        egui::StrokeKind::Inside,
                    );
                }
                t.text(
                    p,
                    pos2(left + t.px(10.0), chip.center().y),
                    Align2::LEFT_CENTER,
                    format!("Column {}", c + 1),
                    t.small(),
                    t.dim,
                );
                let name = row.perks.get(*i).cloned().unwrap_or_default();
                t.text(
                    p,
                    pos2(chip.right() - t.px(10.0), chip.center().y),
                    Align2::RIGHT_CENTER,
                    if on {
                        format!("◀  {name}  ▶")
                    } else {
                        name
                    },
                    t.body(),
                    if ok { t.text } else { t.danger },
                );
                y += t.px(36.0);
            }
            if !ok {
                t.text(
                    p,
                    pos2(left, y),
                    Align2::LEFT_TOP,
                    "Each column needs its own perk.",
                    t.small(),
                    t.danger,
                );
                y += t.px(22.0);
            }
            t.text(
                p,
                pos2(left, y),
                Align2::LEFT_TOP,
                format!("{} perks known from this pattern", row.perks.len()),
                t.small(),
                t.dim,
            );
            y += t.px(24.0);
        }
        y += t.px(10.0);
        let confirming = matches!(&self.confirm, Some(Confirm::Craft(i, _)) if *i == self.craft);
        let ready = affordable(&row.cost) && self.perks_ok(row);
        let (label, note, col) = if confirming {
            ("Craft", "press again to confirm", t.cyan)
        } else if ready {
            ("Craft", "Enter / Ⓐ", t.cyan)
        } else {
            ("Craft", "not enough materials", t.dim)
        };
        t.text(
            p,
            pos2(left, y),
            Align2::LEFT_TOP,
            label,
            t.body(),
            if ready {
                t.text
            } else {
                Theme::fade(t.dim, 0.7)
            },
        );
        t.text(
            p,
            pos2(left + w, y + t.px(2.0)),
            Align2::RIGHT_TOP,
            note,
            t.small(),
            col,
        );
    }

    fn draw_spares(&self, p: &Painter, t: &Theme, view: &WorkbenchView, list: Rect) {
        let h = t.px(58.0);
        let gap = t.px(6.0);
        let fit = ((list.height() + gap) / (h + gap)).floor().max(1.0) as usize;
        let range = Self::window(view.spares.len(), self.spare, fit);
        for (k, i) in range.enumerate() {
            let s = &view.spares[i];
            let r = Rect::from_min_size(
                pos2(list.left(), list.top() + k as f32 * (h + gap)),
                vec2(list.width(), h),
            );
            let col = t.rarity(&s.rarity);
            Self::row_box(t, p, r, i == self.spare, col);
            let pad = t.px(14.0);
            t.text(
                p,
                r.min + vec2(pad, t.px(8.0)),
                Align2::LEFT_TOP,
                &s.name,
                t.body(),
                t.text,
            );
            t.text(
                p,
                r.min + vec2(pad, t.px(30.0)),
                Align2::LEFT_TOP,
                s.rarity.to_uppercase(),
                t.small(),
                col,
            );
            let bar = Rect::from_min_size(
                pos2(r.left() + pad, r.bottom() - t.px(12.0)),
                vec2(r.width() - pad * 2.0, t.px(4.0)),
            );
            t.bar(p, bar, s.condition, condition_colour(t, s.condition));
        }
    }

    fn draw_spare_detail(&self, p: &Painter, t: &Theme, s: &SpareRow, d: Rect) {
        t.panel(p, d);
        let pad = t.px(20.0);
        let left = d.left() + pad;
        let w = d.width() - pad * 2.0;
        let mut y = d.top() + pad;
        t.text(
            p,
            pos2(left, y),
            Align2::LEFT_TOP,
            &s.name,
            t.title(),
            t.text,
        );
        y += t.px(36.0);
        t.label(
            p,
            pos2(left, y),
            &s.rarity.to_uppercase(),
            t.rarity(&s.rarity),
        );
        y += t.px(30.0);
        t.text(
            p,
            pos2(left, y),
            Align2::LEFT_TOP,
            "Condition",
            t.small(),
            t.dim,
        );
        t.text(
            p,
            pos2(left + w, y),
            Align2::RIGHT_TOP,
            format!("{:.0} %", s.condition * 100.0),
            t.small(),
            t.text,
        );
        t.bar(
            p,
            Rect::from_min_size(pos2(left, y + t.px(18.0)), vec2(w, t.px(5.0))),
            s.condition,
            condition_colour(t, s.condition),
        );
        y += t.px(34.0);
        if !s.perks.is_empty() {
            t.text(
                p,
                pos2(left, y),
                Align2::LEFT_TOP,
                s.perks.join(" · "),
                t.small(),
                t.cyan,
            );
            y += t.px(24.0);
        }
        // Tune.
        y += t.px(6.0);
        let tune_label = match &s.tuning {
            Some((l, cap, stat)) => format!("TUNE {} · LEVEL {l} / {cap}", stat.to_uppercase()),
            None => "TUNE".into(),
        };
        t.label(p, pos2(left, y), &tune_label, t.dim);
        y += t.px(22.0);
        match (&s.tune_cost, &s.tune_off) {
            (Some(c), _) => Self::draw_cost(p, t, c, left, w, &mut y),
            (None, Some(why)) => {
                t.text(p, pos2(left, y), Align2::LEFT_TOP, why, t.small(), t.dim);
                y += t.px(22.0);
            }
            (None, None) => {}
        }
        let tuning = matches!(self.confirm, Some(Confirm::Tune(i)) if i == self.spare);
        action(
            p,
            t,
            left,
            w,
            &mut y,
            "Tune",
            if tuning {
                "press again to confirm"
            } else {
                "E / Ⓧ"
            },
            s.tune_cost.as_ref().is_some_and(|c| affordable(c)),
        );
        // Repair.
        y += t.px(10.0);
        t.label(p, pos2(left, y), "REPAIR TO 100 %", t.dim);
        y += t.px(22.0);
        match (&s.repair_cost, &s.repair_off) {
            (Some(c), _) => Self::draw_cost(p, t, c, left, w, &mut y),
            (None, Some(why)) => {
                t.text(p, pos2(left, y), Align2::LEFT_TOP, why, t.small(), t.dim);
                y += t.px(22.0);
            }
            (None, None) => {}
        }
        let repairing = matches!(self.confirm, Some(Confirm::Repair(i)) if i == self.spare);
        action(
            p,
            t,
            left,
            w,
            &mut y,
            "Repair",
            if repairing {
                "press again to confirm"
            } else {
                "R / ▶"
            },
            s.repair_cost.as_ref().is_some_and(|c| affordable(c)),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn action(
    p: &Painter,
    t: &Theme,
    left: f32,
    w: f32,
    y: &mut f32,
    label: &str,
    key: &str,
    on: bool,
) {
    t.text(
        p,
        pos2(left, *y),
        Align2::LEFT_TOP,
        label,
        t.body(),
        if on { t.text } else { Theme::fade(t.dim, 0.7) },
    );
    t.text(
        p,
        pos2(left + w, *y + t.px(2.0)),
        Align2::RIGHT_TOP,
        key,
        t.small(),
        if on { t.cyan } else { t.dim },
    );
    *y += t.px(28.0);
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

/// A representative workbench for previews and tests: two recipes, an
/// Uncommon pattern offer with three perks, and two spare parts.
pub fn demo_view() -> WorkbenchView {
    let line = |m: &str, have: u32, need: u32| CostLine {
        material: m.into(),
        have,
        need,
    };
    WorkbenchView {
        crafts: vec![
            CraftRow {
                name: "Street tyres".into(),
                rarity: "Common".into(),
                station: "Workbench".into(),
                count: 4,
                seconds: 8.0,
                cost: vec![
                    line("Rubber", 9_000, 5_000),
                    line("Scrap steel", 50_000, 1_500),
                    line("Polymer", 800, 500),
                ],
                columns: 0,
                perks: vec![],
                pattern: false,
            },
            CraftRow {
                name: "Armour sheet".into(),
                rarity: "Uncommon".into(),
                station: "Smelter".into(),
                count: 1,
                seconds: 8.0,
                cost: vec![
                    line("Scrap steel", 50_000, 18_000),
                    line("Copper wire", 2_000, 750),
                    line("Aluminium", 6_000, 4_000),
                ],
                columns: 1,
                perks: vec!["Reinforced".into(), "Lightweight".into(), "Sloped".into()],
                pattern: true,
            },
            CraftRow {
                name: "Aluminium".into(),
                rarity: "Uncommon".into(),
                station: "Smelter".into(),
                count: 1,
                seconds: 8.0,
                cost: vec![line("Bauxite", 2_000, 4_000)],
                columns: 0,
                perks: vec![],
                pattern: false,
            },
        ],
        spares: vec![
            SpareRow {
                name: "Street tyre".into(),
                rarity: "Common".into(),
                condition: 0.45,
                perks: vec![],
                tuning: None,
                tune_cost: None,
                tune_off: Some("Commons cannot be tuned".into()),
                repair_cost: Some(vec![
                    line("Rubber", 9_000, 830),
                    line("Scrap steel", 50_000, 250),
                ]),
                repair_off: None,
            },
            SpareRow {
                name: "Armour sheet".into(),
                rarity: "Uncommon".into(),
                condition: 1.0,
                perks: vec!["Reinforced".into()],
                tuning: Some((0, 2, "grip".into())),
                tune_cost: Some(vec![line("Aluminium", 6_000, 2_000)]),
                tune_off: None,
                repair_cost: None,
                repair_off: Some("undamaged".into()),
            },
        ],
        jobs: vec![JobLine {
            what: "4 × Street tyres".into(),
            seconds_left: 5.0,
        }],
        stations: vec!["Workbench".into(), "Smelter".into()],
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

    #[test]
    fn a_craft_needs_two_presses_and_carries_the_chosen_perk() {
        let v = demo_view();
        let mut s = WorkbenchScreen::default();
        assert!(s.handle(&press(Action::MenuDown), &v).is_empty());
        assert_eq!(s.craft, 1);
        // Choose the third perk.
        s.handle(&press(Action::MenuRight), &v);
        s.handle(&press(Action::MenuRight), &v);
        assert!(
            s.handle(&press(Action::MenuAccept), &v).is_empty(),
            "asks first"
        );
        assert!(matches!(s.confirm, Some(Confirm::Craft(1, _))));
        assert_eq!(
            s.handle(&press(Action::MenuAccept), &v),
            vec![WorkbenchEvent::Craft {
                row: 1,
                perks: vec![2]
            }]
        );
        // Changing the perk after the first press asks again.
        s.handle(&press(Action::MenuAccept), &v);
        s.handle(&press(Action::MenuLeft), &v);
        assert!(s.confirm.is_none());
    }

    #[test]
    fn an_unaffordable_craft_does_nothing_and_back_cancels_then_closes() {
        let v = demo_view();
        let mut s = WorkbenchScreen {
            craft: 2,
            ..Default::default()
        };
        assert!(s.handle(&press(Action::MenuAccept), &v).is_empty());
        assert!(s.confirm.is_none(), "too little bauxite");
        s.craft = 0;
        s.handle(&press(Action::MenuAccept), &v);
        assert!(s.confirm.is_some());
        assert!(s.handle(&press(Action::MenuBack), &v).is_empty(), "cancels");
        assert_eq!(
            s.handle(&press(Action::MenuBack), &v),
            vec![WorkbenchEvent::Close]
        );
    }

    #[test]
    fn spare_parts_tune_and_repair_on_the_second_press() {
        let v = demo_view();
        let mut s = WorkbenchScreen::default();
        s.handle(&press(Action::ShiftUp), &v);
        assert_eq!(s.tab, Tab::Parts);
        // The worn Common: repair yes, tune no.
        assert!(s.handle(&press(Action::Interact), &v).is_empty());
        assert!(s.confirm.is_none(), "a Common cannot be tuned");
        s.handle(&press(Action::AbilitySurge), &v);
        assert_eq!(
            s.handle(&press(Action::AbilitySurge), &v),
            vec![WorkbenchEvent::Repair(0)]
        );
        // The Uncommon: tune yes, repair no.
        s.handle(&press(Action::MenuDown), &v);
        assert!(s.handle(&press(Action::AbilitySurge), &v).is_empty());
        assert!(s.confirm.is_none(), "undamaged");
        s.handle(&press(Action::Interact), &v);
        assert_eq!(
            s.handle(&press(Action::Interact), &v),
            vec![WorkbenchEvent::Tune(1)]
        );
    }

    #[test]
    fn the_workbench_draws_headless_on_both_tabs() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &Theme::default());
        let t = Theme::default();
        let v = demo_view();
        for tab in [Tab::Craft, Tab::Parts] {
            let mut s = WorkbenchScreen {
                tab,
                craft: 1,
                ..Default::default()
            };
            let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
                s.draw(ctx, &ActionState::default(), &v, &t);
            });
            out.textures_delta.clear();
            assert!(!out.shapes.is_empty());
        }
        // And empty.
        let mut s = WorkbenchScreen::default();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            s.draw(ctx, &ActionState::default(), &WorkbenchView::default(), &t);
        });
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
    }
}
