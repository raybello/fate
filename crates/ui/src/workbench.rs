//! The workbench (FATE-136): crafting, tuning and repairing spare parts at
//! the camp's stations.
//!
//! Two tabs. **Craft** lists what the stations can make, grouped by kind
//! (parts, weapons, materials): each recipe, and each unlocked pattern at
//! every rarity. What cannot be made yet stays in the list, greyed, with the
//! reason (a pattern still to unlock, a station still to build, materials
//! short). The focused entry's panel shows the result's stats and their
//! change against what is fitted, the cost against what is held, one perk
//! picker per perk column with each perk's effect, and the Craft button.
//! **Parts** lists the spare parts (not fitted) with their condition and
//! tuning, and offers Tune and Repair with their costs.
//!
//! Every action asks first: Craft opens a confirm box, and Tune and Repair
//! ask on the first press. The client sends the craft, tune or repair to the
//! store and shows the result, or the store's refusal, in the message line.
//!
//! Input (prompts come from the player's bindings, [`Prompts`]): ↑↓ or the
//! D-pad choose; ←→ change the focused perk column's perk, and Interact
//! moves between columns; ShiftUp or ShiftDown switch tabs; Accept crafts
//! and confirms; Interact tunes and AbilitySurge repairs a spare part; Back
//! cancels a confirm, then closes. The mouse clicks any row, tab, perk arrow
//! or button.

use egui::{Align2, Color32, Painter, Pos2, Rect, Sense, Stroke, pos2, vec2};

use crate::hud::{Icons, icon};
use crate::input::ActionState;
use crate::settings::{Action, Input, PadButton, Settings};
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

/// A perk a pattern craft may choose.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PerkChoice {
    /// Its name (`"Hardened"`).
    pub name: String,
    /// What it does (`"Durability ×1.15"`).
    pub effect: String,
}

/// One stat of the result, as shown.
#[derive(Clone, Debug, PartialEq)]
pub struct StatLine {
    /// Name.
    pub name: String,
    /// Value as text (`"104 kW"`).
    pub value: String,
}

/// One thing the stations can make, or could once unlocked.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CraftRow {
    /// The output's name (`"Armour sheet"`).
    pub name: String,
    /// The group it is listed under (`"Parts"`, `"Weapons"`, `"Materials"`).
    pub kind: String,
    /// Icon id (`part.panel_hood`, `material.aluminium`).
    pub icon: String,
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
    /// Why it cannot be made yet, other than materials (`"Needs the
    /// Smelter"`, `"Needs a pattern: dismantle 2 more"`). Shown greyed.
    pub locked: Option<String>,
    /// The result's stats.
    pub stats: Vec<StatLine>,
    /// What it fits against, when a part of its kind is fitted.
    pub replaces: Option<String>,
    /// Vehicle stat changes if fitted in place of that: `(stat, change)`.
    pub deltas: Vec<(String, f32)>,
    /// Perks to choose: one per column.
    pub columns: u8,
    /// The pattern's unlocked perks.
    pub perks: Vec<PerkChoice>,
    /// For each column, the perks (indices into `perks`) it offers. A
    /// column missing here offers every perk.
    pub column_perks: Vec<Vec<usize>>,
    /// From a pattern (not a plain recipe).
    pub pattern: bool,
}

impl CraftRow {
    /// The perks column `c` offers, as indices into [`Self::perks`].
    pub fn options(&self, c: usize) -> Vec<usize> {
        match self.column_perks.get(c) {
            Some(o) if !o.is_empty() => o.clone(),
            _ => (0..self.perks.len()).collect(),
        }
    }

    /// The first choice: per column, its first perk no earlier column took.
    pub fn default_perks(&self) -> Vec<usize> {
        let mut out: Vec<usize> = vec![];
        for c in 0..usize::from(self.columns) {
            let o = self.options(c);
            let pick = o
                .iter()
                .copied()
                .find(|i| !out.contains(i))
                .or_else(|| o.first().copied())
                .unwrap_or(0);
            out.push(pick);
        }
        out
    }

    /// Why the craft cannot go ahead with `perks`, in plain words.
    pub fn blocked(&self, perks: &[usize]) -> Option<String> {
        if let Some(l) = &self.locked {
            return Some(l.clone());
        }
        if !affordable(&self.cost) {
            return Some("Not enough materials".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        if perks.len() != usize::from(self.columns)
            || perks
                .iter()
                .enumerate()
                .any(|(c, i)| !self.options(c).contains(i) || !seen.insert(*i))
        {
            return Some("Each column needs its own perk".into());
        }
        None
    }
}

/// One spare part: tune it or repair it.
#[derive(Clone, Debug, PartialEq)]
pub struct SpareRow {
    /// Name.
    pub name: String,
    /// Icon id.
    pub icon: String,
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
    /// What the stations can make, grouped by [`CraftRow::kind`] (the
    /// client keeps a group's rows together).
    pub crafts: Vec<CraftRow>,
    /// Spare parts.
    pub spares: Vec<SpareRow>,
    /// Crafts running.
    pub jobs: Vec<JobLine>,
    /// The stations the camp has, by name, for the title.
    pub stations: Vec<String>,
    /// A one-line message (the last action's result).
    pub message: Option<String>,
    /// Whether the message is a refusal (drawn in the danger colour).
    pub refused: bool,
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
    /// The focused craft, with these perks (the confirm box is open).
    Craft(usize, Vec<usize>),
    /// Tune this spare part.
    Tune(usize),
    /// Repair this spare part.
    Repair(usize),
}

/// The button prompts, from the player's bindings: the first key (or pad
/// button, while the pad is in use) bound to each action.
#[derive(Clone, Debug, PartialEq)]
pub struct Prompts {
    /// Accept (craft, confirm).
    pub accept: String,
    /// Back (cancel, close).
    pub back: String,
    /// Interact (next perk column, tune).
    pub interact: String,
    /// AbilitySurge (repair).
    pub repair: String,
    /// ShiftUp (switch tab).
    pub tab: String,
    /// Up and down.
    pub choose: String,
    /// Left and right.
    pub change: String,
}

/// The pad button's glyph.
fn pad_glyph(b: PadButton) -> String {
    match b {
        PadButton::South => "Ⓐ".into(),
        PadButton::East => "Ⓑ".into(),
        PadButton::West => "Ⓧ".into(),
        PadButton::North => "Ⓨ".into(),
        PadButton::LeftBumper => "LB".into(),
        PadButton::RightBumper => "RB".into(),
        PadButton::View => "View".into(),
        PadButton::Menu => "Menu".into(),
        PadButton::LeftStick => "L3".into(),
        PadButton::RightStick => "R3".into(),
        PadButton::DPadUp => "D-pad ↑".into(),
        PadButton::DPadDown => "D-pad ↓".into(),
        PadButton::DPadLeft => "D-pad ←".into(),
        PadButton::DPadRight => "D-pad →".into(),
    }
}

/// The prompt for `a`: its first keyboard or mouse input, or its first pad
/// input when `pad`.
pub fn prompt(s: &Settings, a: Action, pad: bool) -> String {
    let inputs = s.inputs(a);
    let pick = inputs
        .iter()
        .find(|i| i.is_pad() == pad)
        .or_else(|| inputs.first());
    match pick {
        Some(Input::Pad(b)) => pad_glyph(*b),
        Some(Input::Key(k)) if k == "Escape" => "Esc".into(),
        Some(i) => i.label(),
        None => "—".into(),
    }
}

/// The prompt for AbilitySurge on both devices, "R / D-pad →": the garage's
/// key for opening the workbench, and the roster's Repair.
pub fn surge_prompt(s: &Settings) -> String {
    format!(
        "{} / {}",
        prompt(s, Action::AbilitySurge, false),
        prompt(s, Action::AbilitySurge, true)
    )
}

impl Prompts {
    /// The prompts for `s`, for the pad when `pad`.
    pub fn new(s: &Settings, pad: bool) -> Self {
        let p = |a| prompt(s, a, pad);
        let (choose, change) = if pad {
            ("D-pad ↑↓".to_string(), "D-pad ←→".to_string())
        } else {
            (
                format!("{}{}", p(Action::MenuUp), p(Action::MenuDown)),
                format!("{}{}", p(Action::MenuLeft), p(Action::MenuRight)),
            )
        };
        Self {
            accept: p(Action::MenuAccept),
            back: p(Action::MenuBack),
            interact: p(Action::Interact),
            repair: p(Action::AbilitySurge),
            tab: p(Action::ShiftUp),
            choose: choose.replace("ArrowUp", "↑").replace("ArrowDown", "↓"),
            change: change.replace("ArrowLeft", "←").replace("ArrowRight", "→"),
        }
    }
}

impl Default for Prompts {
    fn default() -> Self {
        Self::new(&Settings::default(), false)
    }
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
    /// An action asked for once: the confirm box (a craft), or the next
    /// press of the same key (tune, repair), does it.
    pub confirm: Option<Confirm>,
}

/// What a mouse click hit, applied after drawing.
#[derive(Clone, Debug, PartialEq)]
enum Click {
    Tab(Tab),
    Craft(usize),
    Spare(usize),
    Column(usize),
    Perk(usize, i32),
    CraftButton,
    Confirm,
    Cancel,
    Tune,
    Repair,
    Close,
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

    /// The chosen perks for the focused craft: one per column.
    pub fn chosen(&self, row: &CraftRow) -> Vec<usize> {
        if self.perks.len() == usize::from(row.columns) {
            self.perks.clone()
        } else {
            row.default_perks()
        }
    }

    fn reset_choice(&mut self, view: &WorkbenchView) {
        self.column = 0;
        self.perks = self
            .focused_craft(view)
            .map_or(vec![], CraftRow::default_perks);
        self.confirm = None;
    }

    fn focus_craft(&mut self, view: &WorkbenchView, i: usize) {
        if i != self.craft {
            self.craft = i;
            self.reset_choice(view);
        }
    }

    /// Cycles column `c`'s perk by `by` options.
    fn cycle_perk(&mut self, view: &WorkbenchView, c: usize, by: i32) {
        let Some(row) = self.focused_craft(view) else {
            return;
        };
        let opts = row.options(c);
        if opts.is_empty() || c >= usize::from(row.columns) {
            return;
        }
        self.perks = self.chosen(row);
        let at = opts.iter().position(|i| *i == self.perks[c]).unwrap_or(0) as i32;
        let n = opts.len() as i32;
        self.perks[c] = opts[(at + by).rem_euclid(n) as usize];
        self.column = c;
        self.confirm = None;
    }

    /// Asks to craft the focused row: opens the confirm box when it can go
    /// ahead.
    fn ask_craft(&mut self, view: &WorkbenchView) {
        let Some(row) = self.focused_craft(view) else {
            return;
        };
        let perks = self.chosen(row);
        if row.blocked(&perks).is_none() {
            self.confirm = Some(Confirm::Craft(self.craft, perks));
        }
    }

    /// The confirm box's yes: the craft event.
    fn confirm_craft(&mut self, out: &mut Vec<WorkbenchEvent>) {
        if let Some(Confirm::Craft(row, perks)) = self.confirm.take() {
            out.push(WorkbenchEvent::Craft { row, perks });
        }
    }

    fn two_press(
        &mut self,
        c: Confirm,
        ev: WorkbenchEvent,
        ok: bool,
        out: &mut Vec<WorkbenchEvent>,
    ) {
        if !ok {
            return;
        }
        if self.confirm.as_ref() == Some(&c) {
            self.confirm = None;
            out.push(ev);
        } else {
            self.confirm = Some(c);
        }
    }

    fn tune(&mut self, view: &WorkbenchView, out: &mut Vec<WorkbenchEvent>) {
        let ok = self
            .focused_spare(view)
            .and_then(|s| s.tune_cost.as_ref())
            .is_some_and(|c| affordable(c));
        let n = self.spare;
        self.two_press(Confirm::Tune(n), WorkbenchEvent::Tune(n), ok, out);
    }

    fn repair(&mut self, view: &WorkbenchView, out: &mut Vec<WorkbenchEvent>) {
        let ok = self
            .focused_spare(view)
            .and_then(|s| s.repair_cost.as_ref())
            .is_some_and(|c| affordable(c));
        let n = self.spare;
        self.two_press(Confirm::Repair(n), WorkbenchEvent::Repair(n), ok, out);
    }

    fn switch_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.confirm = None;
    }

    /// Applies this frame's actions; returns what the client should do.
    pub fn handle(&mut self, a: &ActionState, view: &WorkbenchView) -> Vec<WorkbenchEvent> {
        let mut out = Vec::new();
        let p = |x: Action| a.pressed.contains(&x);
        // The confirm box takes the input while it is open.
        if matches!(self.confirm, Some(Confirm::Craft(..))) {
            if p(Action::MenuAccept) {
                self.confirm_craft(&mut out);
            } else if p(Action::MenuBack) {
                self.confirm = None;
            }
            return out;
        }
        if p(Action::MenuBack) {
            if self.confirm.take().is_none() {
                out.push(WorkbenchEvent::Close);
            }
            return out;
        }
        if p(Action::ShiftUp) || p(Action::ShiftDown) {
            self.switch_tab(match self.tab {
                Tab::Craft => Tab::Parts,
                Tab::Parts => Tab::Craft,
            });
            return out;
        }
        match self.tab {
            Tab::Craft => self.handle_craft(a, view),
            Tab::Parts => self.handle_parts(a, view, &mut out),
        }
        out
    }

    fn handle_craft(&mut self, a: &ActionState, view: &WorkbenchView) {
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
        let cols = usize::from(view.crafts[self.craft].columns);
        if cols > 0 {
            if p(Action::MenuRight) {
                self.cycle_perk(view, self.column, 1);
            }
            if p(Action::MenuLeft) {
                self.cycle_perk(view, self.column, -1);
            }
            if p(Action::Interact) {
                self.column = (self.column + 1) % cols;
            }
        }
        if p(Action::MenuAccept) {
            self.ask_craft(view);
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
        if p(Action::Interact) {
            self.tune(view, out);
        } else if p(Action::AbilitySurge) {
            self.repair(view, out);
        }
    }

    fn click(&mut self, c: Click, view: &WorkbenchView, out: &mut Vec<WorkbenchEvent>) {
        // Only the confirm box's buttons while it is open.
        if matches!(self.confirm, Some(Confirm::Craft(..)))
            && !matches!(c, Click::Confirm | Click::Cancel)
        {
            return;
        }
        match c {
            Click::Tab(t) => self.switch_tab(t),
            Click::Craft(i) => self.focus_craft(view, i),
            Click::Spare(i) => {
                if i != self.spare {
                    self.spare = i;
                    self.confirm = None;
                }
            }
            Click::Column(c) => self.column = c,
            Click::Perk(c, by) => self.cycle_perk(view, c, by),
            Click::CraftButton => self.ask_craft(view),
            Click::Confirm => self.confirm_craft(out),
            Click::Cancel => self.confirm = None,
            Click::Tune => self.tune(view, out),
            Click::Repair => self.repair(view, out),
            Click::Close => out.push(WorkbenchEvent::Close),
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
        keys: &Prompts,
        icons: Icons<'_>,
    ) -> Vec<WorkbenchEvent> {
        let mut out = self.handle(actions, view);
        let mut clicks: Vec<Click> = vec![];
        let screen = ctx.content_rect();
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("fate-workbench"));
        let p = ctx.layer_painter(layer);
        let hit = Hits { ctx };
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
        // Close, top right.
        let close = t.text(
            &p,
            pos2(screen.right() - m, screen.top() + m),
            Align2::RIGHT_TOP,
            format!("{}  Close", keys.back),
            t.small(),
            t.dim,
        );
        if hit.clicked("wb-close", close.expand(t.px(6.0))) {
            clicks.push(Click::Close);
        }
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
            if hit.clicked(("wb-tab", name), r.expand(t.px(6.0))) {
                clicks.push(Click::Tab(tab));
            }
            x = r.right() + t.px(28.0);
        }
        t.text(
            &p,
            pos2(x, tabs_y + t.px(2.0)),
            Align2::LEFT_TOP,
            keys.tab.as_str(),
            t.small(),
            t.dim,
        );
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
                if view.crafts.is_empty() {
                    t.text(
                        &p,
                        list.min,
                        Align2::LEFT_TOP,
                        "Nothing to craft here yet.",
                        t.body(),
                        t.dim,
                    );
                } else {
                    self.draw_crafts(&p, t, view, list, icons, &hit, &mut clicks);
                }
                if let Some(row) = self.focused_craft(view) {
                    self.draw_craft_detail(&p, t, row, detail, keys, icons, &hit, &mut clicks);
                }
            }
            Tab::Parts => {
                if view.spares.is_empty() {
                    t.text(
                        &p,
                        list.min,
                        Align2::LEFT_TOP,
                        "No spare parts. Parts taken off a vehicle wait here.",
                        t.body(),
                        t.dim,
                    );
                } else {
                    self.draw_spares(&p, t, view, list, icons, &hit, &mut clicks);
                }
                if let Some(s) = self.focused_spare(view) {
                    self.draw_spare_detail(&p, t, s, detail, keys, &hit, &mut clicks);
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
                if view.refused { t.danger } else { t.text },
            );
        }
        t.text(
            &p,
            pos2(screen.left() + m, screen.bottom() - t.px(t.file.margin)),
            Align2::LEFT_BOTTOM,
            self.hint(view, keys),
            t.small(),
            t.dim,
        );
        if let Some(Confirm::Craft(i, perks)) = &self.confirm
            && let Some(row) = view.crafts.get(*i)
        {
            confirm_box(ctx, t, row, perks, keys, screen, &hit, &mut clicks);
        }
        for c in clicks {
            self.click(c, view, &mut out);
        }
        out
    }

    fn hint(&self, view: &WorkbenchView, k: &Prompts) -> String {
        match (&self.confirm, self.tab) {
            (Some(Confirm::Craft(..)), _) => {
                format!("{} craft it   {} cancel", k.accept, k.back)
            }
            (Some(Confirm::Tune(_)), _) => {
                format!("{} again to tune   {} cancel", k.interact, k.back)
            }
            (Some(Confirm::Repair(_)), _) => {
                format!("{} again to repair   {} cancel", k.repair, k.back)
            }
            (None, Tab::Craft) => {
                let perks = if self.focused_craft(view).is_some_and(|r| r.columns > 1) {
                    format!("   {} perk   {} next column", k.change, k.interact)
                } else if self.focused_craft(view).is_some_and(|r| r.columns > 0) {
                    format!("   {} perk", k.change)
                } else {
                    String::new()
                };
                format!(
                    "{} choose{perks}   {} craft   {} parts   {} close",
                    k.choose, k.accept, k.tab, k.back
                )
            }
            (None, Tab::Parts) => format!(
                "{} choose   {} tune   {} repair   {} craft   {} close",
                k.choose, k.interact, k.repair, k.tab, k.back
            ),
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

    #[allow(clippy::too_many_arguments)]
    fn draw_crafts(
        &self,
        p: &Painter,
        t: &Theme,
        view: &WorkbenchView,
        list: Rect,
        icons: Icons<'_>,
        hit: &Hits<'_>,
        clicks: &mut Vec<Click>,
    ) {
        let h = t.px(54.0);
        let head = t.px(26.0);
        let gap = t.px(6.0);
        // Group headers take about half a row each.
        let groups = {
            let mut g: Vec<&str> = view.crafts.iter().map(|c| c.kind.as_str()).collect();
            g.dedup();
            g.len()
        };
        let room = list.height() - groups as f32 * head;
        let fit = ((room + gap) / (h + gap)).floor().max(1.0) as usize;
        let range = Self::window(view.crafts.len(), self.craft, fit);
        let mut y = list.top();
        let mut last: Option<&str> = range
            .start
            .checked_sub(1)
            .map(|i| view.crafts[i].kind.as_str());
        for i in range {
            let c = &view.crafts[i];
            if last != Some(c.kind.as_str()) {
                t.label(p, pos2(list.left(), y + t.px(4.0)), &c.kind, t.dim);
                y += head;
                last = Some(c.kind.as_str());
            }
            let r = Rect::from_min_size(pos2(list.left(), y), vec2(list.width(), h));
            y += h + gap;
            let col = t.rarity(&c.rarity);
            let blocked = c.blocked(&c.default_perks());
            let ok = blocked.is_none();
            Self::row_box(
                t,
                p,
                r,
                i == self.craft,
                if ok { col } else { Theme::fade(col, 0.35) },
            );
            let pad = t.px(12.0);
            let ic = Rect::from_min_size(
                r.min + vec2(pad, (h - t.px(36.0)) * 0.5),
                vec2(t.px(36.0), t.px(36.0)),
            );
            icon(
                p,
                t,
                icons,
                &c.icon,
                ic,
                if ok {
                    Color32::WHITE
                } else {
                    Theme::fade(Color32::WHITE, 0.35)
                },
            );
            let tx = ic.right() + t.px(10.0);
            let name = if c.count > 1 {
                format!("{} × {}", c.count, c.name)
            } else {
                c.name.clone()
            };
            t.text(
                p,
                pos2(tx, r.top() + t.px(7.0)),
                Align2::LEFT_TOP,
                name,
                t.body(),
                if ok { t.text } else { t.dim },
            );
            let tag = if c.pattern {
                format!("{} · PATTERN · {}", c.rarity, c.station)
            } else {
                format!("{} · {}", c.rarity, c.station)
            };
            t.text(
                p,
                pos2(tx, r.top() + t.px(30.0)),
                Align2::LEFT_TOP,
                tag.to_uppercase(),
                t.small(),
                if ok { col } else { Theme::fade(col, 0.5) },
            );
            let (status, sc) = match &blocked {
                None => ("READY".to_string(), t.good),
                Some(why) if c.locked.is_some() => (why.clone(), t.dim),
                Some(why) => (why.clone(), t.danger),
            };
            t.text(
                p,
                pos2(r.right() - pad, r.top() + t.px(8.0)),
                Align2::RIGHT_TOP,
                ellipsis(&status, 30),
                t.small(),
                sc,
            );
            if hit.clicked(("wb-craft", i), r) {
                clicks.push(Click::Craft(i));
            }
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
            let short = if c.met() {
                String::new()
            } else {
                format!(
                    "  (short {})",
                    crate::roster::grams(c.need.saturating_sub(c.have))
                )
            };
            t.text(
                p,
                pos2(left + w, *y),
                Align2::RIGHT_TOP,
                format!(
                    "have {} / need {}{short}",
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
            *y += t.px(28.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_craft_detail(
        &self,
        p: &Painter,
        t: &Theme,
        row: &CraftRow,
        d: Rect,
        keys: &Prompts,
        icons: Icons<'_>,
        hit: &Hits<'_>,
        clicks: &mut Vec<Click>,
    ) {
        t.panel(p, d);
        let pad = t.px(20.0);
        let left = d.left() + pad;
        let w = d.width() - pad * 2.0;
        let mut y = d.top() + pad;
        let ic = Rect::from_min_size(pos2(left, y), vec2(t.px(52.0), t.px(52.0)));
        icon(p, t, icons, &row.icon, ic, Color32::WHITE);
        let tx = ic.right() + t.px(14.0);
        t.text(
            p,
            pos2(tx, y),
            Align2::LEFT_TOP,
            &row.name,
            t.title(),
            t.rarity(&row.rarity),
        );
        t.label(
            p,
            pos2(tx, y + t.px(32.0)),
            &format!(
                "{} · {} · {:.0} S{}",
                row.rarity,
                row.station,
                row.seconds,
                if row.count > 1 {
                    format!(" · MAKES {}", row.count)
                } else {
                    String::new()
                }
            ),
            t.dim,
        );
        y += t.px(64.0);
        if let Some(why) = &row.locked {
            let r = Rect::from_min_size(pos2(left, y), vec2(w, t.px(30.0)));
            p.rect_filled(r, 0.0, Theme::fade(t.heat, 0.14));
            t.text(
                p,
                pos2(left + t.px(10.0), r.center().y),
                Align2::LEFT_CENTER,
                format!("Locked: {why}"),
                t.small(),
                t.heat,
            );
            y += t.px(40.0);
        }
        // Stats, and the change against what is fitted, side by side.
        let half = (w - t.px(20.0)) * 0.5;
        let top = y;
        if !row.stats.is_empty() {
            t.label(p, pos2(left, y), "Stats", t.dim);
            y += t.px(22.0);
            for s in row.stats.iter().take(6) {
                t.text(
                    p,
                    pos2(left, y),
                    Align2::LEFT_TOP,
                    &s.name,
                    t.small(),
                    t.dim,
                );
                t.text(
                    p,
                    pos2(left + half, y),
                    Align2::RIGHT_TOP,
                    &s.value,
                    t.small(),
                    t.text,
                );
                y += t.px(20.0);
            }
        }
        let mut y2 = top;
        let dx = left + half + t.px(20.0);
        if let Some(fitted) = &row.replaces {
            t.label(
                p,
                pos2(dx, y2),
                &format!("Against {}", ellipsis(fitted, 26)),
                t.dim,
            );
            y2 += t.px(22.0);
            if row.deltas.is_empty() {
                t.text(
                    p,
                    pos2(dx, y2),
                    Align2::LEFT_TOP,
                    "No change to the vehicle's stats",
                    t.small(),
                    t.dim,
                );
                y2 += t.px(20.0);
            }
            for (name, dv) in row.deltas.iter().take(6) {
                t.text(p, pos2(dx, y2), Align2::LEFT_TOP, name, t.small(), t.dim);
                t.text(
                    p,
                    pos2(dx + half, y2),
                    Align2::RIGHT_TOP,
                    // Under half a point reads as no change.
                    if dv.abs() < 0.5 {
                        "0".to_string()
                    } else {
                        format!("{dv:+.0}")
                    },
                    t.small(),
                    if dv.abs() < 0.5 {
                        t.dim
                    } else if *dv > 0.0 {
                        t.good
                    } else {
                        t.danger
                    },
                );
                y2 += t.px(20.0);
            }
        }
        y = y.max(y2) + t.px(10.0);
        t.label(p, pos2(left, y), "Cost", t.dim);
        y += t.px(22.0);
        Self::draw_cost(p, t, &row.cost, left, w, &mut y);
        let chosen = self.chosen(row);
        if row.columns > 0 {
            y += t.px(6.0);
            t.label(p, pos2(left, y), "Perks: choose one per column", t.dim);
            y += t.px(22.0);
            let mut seen = std::collections::BTreeSet::new();
            for (c, i) in chosen.iter().enumerate() {
                let on = c == self.column;
                let dup = !seen.insert(*i);
                let chip = Rect::from_min_size(pos2(left, y), vec2(w, t.px(46.0)));
                p.rect_filled(chip, 0.0, Theme::fade(t.cyan, if on { 0.16 } else { 0.06 }));
                if on {
                    p.rect_stroke(
                        chip,
                        0.0,
                        Stroke::new(t.px(1.5), t.cyan),
                        egui::StrokeKind::Inside,
                    );
                }
                if hit.clicked(("wb-col", c), chip) {
                    clicks.push(Click::Column(c));
                }
                t.text(
                    p,
                    pos2(left + t.px(10.0), chip.top() + t.px(6.0)),
                    Align2::LEFT_TOP,
                    format!("Column {}", c + 1),
                    t.small(),
                    t.dim,
                );
                let perk = row.perks.get(*i).cloned().unwrap_or_default();
                let n = row.options(c).len();
                // ◀ name ▶, the arrows clickable.
                let arrow = t.px(26.0);
                let right = Rect::from_min_size(
                    pos2(chip.right() - arrow - t.px(4.0), chip.top() + t.px(4.0)),
                    vec2(arrow, t.px(22.0)),
                );
                let leftr = Rect::from_min_size(
                    pos2(chip.center().x - t.px(40.0), chip.top() + t.px(4.0)),
                    vec2(arrow, t.px(22.0)),
                );
                if n > 1 {
                    t.text(
                        p,
                        right.center(),
                        Align2::CENTER_CENTER,
                        "▶",
                        t.small(),
                        t.cyan,
                    );
                    t.text(
                        p,
                        leftr.center(),
                        Align2::CENTER_CENTER,
                        "◀",
                        t.small(),
                        t.cyan,
                    );
                    if hit.clicked(("wb-perk+", c), right) {
                        clicks.push(Click::Perk(c, 1));
                    }
                    if hit.clicked(("wb-perk-", c), leftr) {
                        clicks.push(Click::Perk(c, -1));
                    }
                }
                t.text(
                    p,
                    pos2(leftr.right() + t.px(6.0), chip.top() + t.px(4.0)),
                    Align2::LEFT_TOP,
                    &perk.name,
                    t.body(),
                    if dup { t.danger } else { t.text },
                );
                t.text(
                    p,
                    pos2(leftr.right() + t.px(6.0), chip.top() + t.px(26.0)),
                    Align2::LEFT_TOP,
                    if dup {
                        "Already chosen in another column".to_string()
                    } else {
                        perk.effect.clone()
                    },
                    t.small(),
                    if dup { t.danger } else { t.cyan },
                );
                y += t.px(52.0);
            }
        }
        // The Craft button.
        y += t.px(8.0);
        let blocked = row.blocked(&chosen);
        let b = Rect::from_min_size(pos2(left, y), vec2(t.px(220.0), t.px(40.0)));
        let ready = blocked.is_none();
        p.rect_filled(
            b,
            0.0,
            if ready {
                Theme::fade(t.cyan, 0.85)
            } else {
                Theme::fade(t.dim, 0.18)
            },
        );
        t.text(
            p,
            b.center(),
            Align2::CENTER_CENTER,
            format!("{}  Craft", keys.accept),
            t.body(),
            if ready { Color32::BLACK } else { t.dim },
        );
        if let Some(why) = &blocked {
            t.text(
                p,
                pos2(b.right() + t.px(14.0), b.center().y),
                Align2::LEFT_CENTER,
                why,
                t.small(),
                if row.locked.is_some() {
                    t.heat
                } else {
                    t.danger
                },
            );
        }
        if hit.clicked("wb-craft-button", b) {
            clicks.push(Click::CraftButton);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_spares(
        &self,
        p: &Painter,
        t: &Theme,
        view: &WorkbenchView,
        list: Rect,
        icons: Icons<'_>,
        hit: &Hits<'_>,
        clicks: &mut Vec<Click>,
    ) {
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
            let pad = t.px(12.0);
            let ic =
                Rect::from_min_size(r.min + vec2(pad, t.px(8.0)), vec2(t.px(34.0), t.px(34.0)));
            icon(p, t, icons, &s.icon, ic, Color32::WHITE);
            let tx = ic.right() + t.px(10.0);
            t.text(
                p,
                pos2(tx, r.top() + t.px(8.0)),
                Align2::LEFT_TOP,
                &s.name,
                t.body(),
                t.text,
            );
            t.text(
                p,
                pos2(tx, r.top() + t.px(30.0)),
                Align2::LEFT_TOP,
                s.rarity.to_uppercase(),
                t.small(),
                col,
            );
            let bar = Rect::from_min_size(
                pos2(tx, r.bottom() - t.px(8.0)),
                vec2(r.right() - pad - tx, t.px(4.0)),
            );
            t.bar(p, bar, s.condition, condition_colour(t, s.condition));
            if hit.clicked(("wb-spare", i), r) {
                clicks.push(Click::Spare(i));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_spare_detail(
        &self,
        p: &Painter,
        t: &Theme,
        s: &SpareRow,
        d: Rect,
        keys: &Prompts,
        hit: &Hits<'_>,
        clicks: &mut Vec<Click>,
    ) {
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
            t.rarity(&s.rarity),
        );
        y += t.px(36.0);
        t.label(p, pos2(left, y), &s.rarity, t.dim);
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
            Some((l, cap, stat)) => format!("Tune {stat} · level {l} / {cap}"),
            None => "Tune".into(),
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
        let b = button(
            p,
            t,
            pos2(left, y),
            &if tuning {
                format!("{}  Confirm tune", keys.interact)
            } else {
                format!("{}  Tune", keys.interact)
            },
            s.tune_cost.as_ref().is_some_and(|c| affordable(c)),
            tuning,
        );
        if hit.clicked("wb-tune", b) {
            clicks.push(Click::Tune);
        }
        y = b.bottom() + t.px(16.0);
        // Repair.
        t.label(p, pos2(left, y), "Repair to 100 %", t.dim);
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
        let b = button(
            p,
            t,
            pos2(left, y),
            &if repairing {
                format!("{}  Confirm repair", keys.repair)
            } else {
                format!("{}  Repair", keys.repair)
            },
            s.repair_cost.as_ref().is_some_and(|c| affordable(c)),
            repairing,
        );
        if hit.clicked("wb-repair", b) {
            clicks.push(Click::Repair);
        }
    }
}

/// Click targets: an egui area per rectangle, on top of the screen's layer.
struct Hits<'a> {
    ctx: &'a egui::Context,
}

impl Hits<'_> {
    fn clicked(&self, id: impl std::hash::Hash + std::fmt::Debug, r: Rect) -> bool {
        let id = egui::Id::unique(("fate-workbench-hit", id));
        egui::Area::new(id)
            .order(egui::Order::Foreground)
            .fixed_pos(r.min)
            .show(self.ctx, |ui| ui.interact(r, id.with("r"), Sense::click()))
            .inner
            .clicked()
    }
}

/// A button at `at`; returns its rectangle.
fn button(p: &Painter, t: &Theme, at: Pos2, label: &str, on: bool, armed: bool) -> Rect {
    let r = Rect::from_min_size(at, vec2(t.px(220.0), t.px(36.0)));
    let fill = match (on, armed) {
        (true, true) => Theme::fade(t.violet, 0.9),
        (true, false) => Theme::fade(t.cyan, 0.85),
        (false, _) => Theme::fade(t.dim, 0.18),
    };
    p.rect_filled(r, 0.0, fill);
    t.text(
        p,
        r.center(),
        Align2::CENTER_CENTER,
        label,
        t.body(),
        if on { Color32::BLACK } else { t.dim },
    );
    r
}

/// The craft's confirm box, over the screen.
#[allow(clippy::too_many_arguments)]
fn confirm_box(
    ctx: &egui::Context,
    t: &Theme,
    row: &CraftRow,
    perks: &[usize],
    keys: &Prompts,
    screen: Rect,
    hit: &Hits<'_>,
    clicks: &mut Vec<Click>,
) {
    let layer = egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("fate-workbench-confirm"),
    );
    let p = ctx.layer_painter(layer);
    p.rect_filled(screen, 0.0, Color32::from_black_alpha(200));
    let lines = row.cost.len() + perks.len();
    let size = vec2(t.px(560.0), t.px(170.0) + lines as f32 * t.px(22.0));
    let r = Rect::from_center_size(screen.center(), size);
    t.panel(&p, r);
    p.rect_stroke(
        r,
        0.0,
        Stroke::new(t.px(1.5), t.cyan),
        egui::StrokeKind::Inside,
    );
    let pad = t.px(22.0);
    let left = r.left() + pad;
    let mut y = r.top() + pad;
    let what = if row.count > 1 {
        format!("{} × {} {}", row.count, row.rarity, row.name)
    } else {
        format!("{} {}", row.rarity, row.name)
    };
    t.text(
        &p,
        pos2(left, y),
        Align2::LEFT_TOP,
        format!("Craft {what}?"),
        t.body(),
        t.text,
    );
    y += t.px(30.0);
    for i in perks {
        if let Some(k) = row.perks.get(*i) {
            t.text(
                &p,
                pos2(left, y),
                Align2::LEFT_TOP,
                format!("{}: {}", k.name, k.effect),
                t.small(),
                t.cyan,
            );
            y += t.px(22.0);
        }
    }
    for c in &row.cost {
        t.text(
            &p,
            pos2(left, y),
            Align2::LEFT_TOP,
            format!(
                "Uses {} {} (of {})",
                crate::roster::grams(c.need),
                c.material,
                crate::roster::grams(c.have)
            ),
            t.small(),
            t.dim,
        );
        y += t.px(22.0);
    }
    t.text(
        &p,
        pos2(left, y),
        Align2::LEFT_TOP,
        format!("At the {} · {:.0} s", row.station, row.seconds),
        t.small(),
        t.dim,
    );
    let by = r.bottom() - pad - t.px(36.0);
    let yes = button(
        &p,
        t,
        pos2(left, by),
        &format!("{}  Craft", keys.accept),
        true,
        false,
    );
    let no = button(
        &p,
        t,
        pos2(yes.right() + t.px(16.0), by),
        &format!("{}  Cancel", keys.back),
        false,
        false,
    );
    if hit.clicked("wb-confirm-yes", yes) {
        clicks.push(Click::Confirm);
    }
    if hit.clicked("wb-confirm-no", no) {
        clicks.push(Click::Cancel);
    }
}

fn ellipsis(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut o: String = s.chars().take(max.saturating_sub(1)).collect();
        o.push('…');
        o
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

/// A representative workbench for previews and tests: two recipes, an
/// Uncommon pattern offer with three perks, a locked Rare, a refinement,
/// and two spare parts.
pub fn demo_view() -> WorkbenchView {
    let line = |m: &str, have: u32, need: u32| CostLine {
        material: m.into(),
        have,
        need,
    };
    let perk = |n: &str, e: &str| PerkChoice {
        name: n.into(),
        effect: e.into(),
    };
    let sheet_perks = vec![
        perk("Hardened", "Durability ×1.15"),
        perk("Light alloy", "Speed +2, durability ×0.95"),
        perk("Composite", "Durability ×1.25, speed −2"),
    ];
    let stat = |n: &str, v: &str| StatLine {
        name: n.into(),
        value: v.into(),
    };
    WorkbenchView {
        crafts: vec![
            CraftRow {
                name: "Street tyres".into(),
                kind: "Parts".into(),
                icon: "part.tire".into(),
                rarity: "Common".into(),
                station: "Workbench".into(),
                count: 4,
                seconds: 8.0,
                cost: vec![
                    line("Rubber", 9_000, 5_000),
                    line("Scrap steel", 50_000, 1_500),
                    line("Polymer", 800, 500),
                ],
                stats: vec![stat("Grip", "62"), stat("Traction", "40")],
                replaces: Some("All-terrain tyres".into()),
                deltas: vec![("Handling".into(), 4.0), ("Off-road".into(), -6.0)],
                ..Default::default()
            },
            CraftRow {
                name: "Armour sheet".into(),
                kind: "Parts".into(),
                icon: "part.panel_hood".into(),
                rarity: "Uncommon".into(),
                station: "Smelter".into(),
                count: 1,
                seconds: 8.0,
                cost: vec![
                    line("Scrap steel", 50_000, 18_000),
                    line("Copper wire", 2_000, 750),
                    line("Aluminium", 6_000, 4_000),
                ],
                stats: vec![stat("Health", "900 hp"), stat("Mass", "40 kg")],
                columns: 1,
                perks: sheet_perks.clone(),
                pattern: true,
                ..Default::default()
            },
            CraftRow {
                name: "Armour sheet".into(),
                kind: "Parts".into(),
                icon: "part.panel_hood".into(),
                rarity: "Rare".into(),
                station: "Fabricator".into(),
                count: 1,
                seconds: 8.0,
                cost: vec![line("Scrap steel", 50_000, 30_000)],
                locked: Some("Needs the Fabricator".into()),
                columns: 2,
                perks: sheet_perks,
                pattern: true,
                ..Default::default()
            },
            CraftRow {
                name: "Aluminium".into(),
                kind: "Materials".into(),
                icon: "material.aluminium".into(),
                rarity: "Uncommon".into(),
                station: "Smelter".into(),
                count: 1,
                seconds: 8.0,
                cost: vec![line("Bauxite", 2_000, 4_000)],
                ..Default::default()
            },
        ],
        spares: vec![
            SpareRow {
                name: "Street tyre".into(),
                icon: "part.tire".into(),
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
                icon: "part.panel_hood".into(),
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
        refused: false,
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
    fn a_craft_asks_in_a_box_and_carries_the_chosen_perk() {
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
        assert_eq!(s.confirm, Some(Confirm::Craft(1, vec![2])));
        // The box takes the input: arrows do not change the perk.
        s.handle(&press(Action::MenuLeft), &v);
        assert_eq!(s.confirm, Some(Confirm::Craft(1, vec![2])));
        assert_eq!(
            s.handle(&press(Action::MenuAccept), &v),
            vec![WorkbenchEvent::Craft {
                row: 1,
                perks: vec![2]
            }]
        );
        assert!(s.confirm.is_none());
        // Cancelled, nothing is sent.
        s.handle(&press(Action::MenuAccept), &v);
        assert!(s.handle(&press(Action::MenuBack), &v).is_empty());
        assert!(s.confirm.is_none());
    }

    #[test]
    fn locked_and_short_entries_say_why_and_do_not_craft() {
        let v = demo_view();
        let rare = &v.crafts[2];
        assert_eq!(
            rare.blocked(&rare.default_perks()).as_deref(),
            Some("Needs the Fabricator")
        );
        let alu = &v.crafts[3];
        assert_eq!(alu.blocked(&[]).as_deref(), Some("Not enough materials"));
        for row in [2, 3] {
            let mut s = WorkbenchScreen {
                craft: row,
                ..Default::default()
            };
            assert!(s.handle(&press(Action::MenuAccept), &v).is_empty());
            assert!(s.confirm.is_none(), "row {row} cannot be crafted");
        }
        // The Rare's two columns start on two different perks.
        assert_eq!(rare.default_perks(), vec![0, 1]);
        assert_eq!(
            rare.blocked(&[0, 0]).as_deref(),
            Some("Needs the Fabricator"),
            "the lock comes first"
        );
        let mut open = rare.clone();
        open.locked = None;
        assert_eq!(
            open.blocked(&[1, 1]).as_deref(),
            Some("Each column needs its own perk")
        );
        assert_eq!(open.blocked(&[1, 2]), None);
    }

    #[test]
    fn back_cancels_then_closes() {
        let v = demo_view();
        let mut s = WorkbenchScreen::default();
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
    fn prompts_follow_the_bindings() {
        let mut st = Settings::default();
        let k = Prompts::new(&st, false);
        assert_eq!((k.accept.as_str(), k.back.as_str()), ("Enter", "Esc"));
        assert_eq!(Prompts::new(&st, true).accept, "Ⓐ");
        st.rebind(Action::MenuAccept, Input::Key("Space".into()));
        assert_eq!(Prompts::new(&st, false).accept, "Space");
        assert_eq!(Prompts::new(&st, true).accept, "Ⓐ", "the pad keeps its own");
    }

    #[test]
    fn the_workbench_draws_headless_on_both_tabs_and_in_the_box() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &Theme::default());
        let t = Theme::default();
        let v = demo_view();
        let k = Prompts::default();
        let none = |_: &str| None;
        for (tab, confirm) in [
            (Tab::Craft, None),
            (Tab::Craft, Some(Confirm::Craft(1, vec![0]))),
            (Tab::Parts, None),
        ] {
            let mut s = WorkbenchScreen {
                tab,
                craft: 1,
                confirm,
                ..Default::default()
            };
            let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
                s.draw(ctx, &ActionState::default(), &v, &t, &k, &none);
            });
            out.textures_delta.clear();
            assert!(!out.shapes.is_empty());
        }
        // And empty.
        let mut s = WorkbenchScreen::default();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            s.draw(
                ctx,
                &ActionState::default(),
                &WorkbenchView::default(),
                &t,
                &k,
                &none,
            );
        });
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
    }
}
