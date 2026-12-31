//! The activity HUD (FATE-62, FATE-63): what a group activity shows over
//! the driving HUD, from a plain [`ActivityHud`] the client fills from the
//! server's activity record.
//!
//! - **Match clock**, top centre under the compass, with the phase when the
//!   match is not running.
//! - **Team scores** either side of the clock, each with a bar to the
//!   winning score (Scrapyard Brawl).
//! - **Quota bar** under the clock and the **wave line** under that, which
//!   turns into a warning banner before a wave (Quarry Rush).
//! - **Crew**: the roles on your side with how many play each, yours marked
//!   (Quarry Rush).
//! - **Kill feed**, top right, each line fading after a few seconds.
//! - **Scoreboard**, centred, while Tab or the controller's View button is
//!   held.
//! - **Hold zone** under the clock: who has it, or contested, with the time
//!   to the next hold, and your contribution (Scrapyard Brawl).
//! - **Result** banner once the match is decided, then in a match with teams
//!   the **end screen**: the final score, every player's contribution and
//!   drops, and what scored.
//!
//! The times are in `data/activity_hud.ron`.

use egui::{Align2, Color32, Painter, Rect, Stroke, pos2, vec2};

use crate::hud::Icons;
use crate::theme::Theme;

/// `data/activity_hud.ron`, compiled in.
pub const ACTIVITY_HUD_RON: &str = include_str!("../../../data/activity_hud.ron");

/// The activity HUD's tunable numbers.
#[derive(Copy, Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HudTimes {
    /// Seconds a kill-feed line stays at full strength.
    pub feed_hold_s: f32,
    /// Seconds it then takes to fade.
    pub feed_fade_s: f32,
    /// The clock turns to the danger colour with this many seconds left.
    pub urgent_s: f32,
    /// Seconds the result banner shows before the end screen.
    pub banner_s: f32,
}

impl HudTimes {
    /// The embedded file.
    pub fn builtin() -> &'static Self {
        static F: std::sync::OnceLock<HudTimes> = std::sync::OnceLock::new();
        F.get_or_init(|| ron::from_str(ACTIVITY_HUD_RON).expect("data/activity_hud.ron is valid"))
    }
}

/// Who has the hold zone.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub enum ZoneState {
    /// Nobody is in it.
    #[default]
    Open,
    /// Both teams are in it.
    Contested,
    /// One team has it to itself.
    Held {
        /// The local player's team.
        mine: bool,
        /// Seconds until it earns the next hold.
        next_in_s: f32,
        /// The share of that wait done, 0 to 1.
        done: f32,
    },
}

/// Where the match is.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum MatchPhase {
    /// Waiting for players.
    #[default]
    Lobby,
    /// Counting down to the start.
    Countdown,
    /// Playing.
    Running,
    /// Decided: the result shows.
    Ended,
}

/// A team's score.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TeamLine {
    /// The team.
    pub team: u8,
    /// Its score.
    pub score: i32,
    /// The local player's team.
    pub mine: bool,
}

/// The wave clock.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WaveLine {
    /// Waves started so far.
    pub started: u16,
    /// Seconds to the next wave, if one is coming.
    pub next_in_s: Option<f32>,
    /// The warning shows.
    pub warning: bool,
    /// Enemies of the waves alive.
    pub alive: u16,
    /// What the enemies are called ("Hollow").
    pub enemy: String,
}

/// A role on the local player's side.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoleLine {
    /// The role's data id (`"digger"`), which names its icon (`role.digger`).
    pub id: String,
    /// Its name.
    pub name: String,
    /// Players in it.
    pub count: u8,
    /// The local player's role.
    pub mine: bool,
}

/// A kill-feed line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KillLine {
    /// Who earned it, if anybody did.
    pub by: Option<String>,
    /// Their side is the local player's.
    pub by_friendly: bool,
    /// Who was wrecked.
    pub victim: String,
    /// Their side is the local player's.
    pub victim_friendly: bool,
    /// The local player is in it.
    pub mine: bool,
    /// Seconds since it happened.
    pub age_s: f32,
}

/// A scoreboard row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoardRow {
    /// The player's name.
    pub name: String,
    /// Their team.
    pub team: Option<u8>,
    /// Their role's name, if the activity has roles.
    pub role: Option<String>,
    /// Kills.
    pub kills: u16,
    /// Deaths.
    pub deaths: u16,
    /// Score or contribution.
    pub score: i32,
    /// The drops their contribution earns, once the match is over.
    pub drops: Option<u32>,
    /// The local player.
    pub me: bool,
    /// Connected now.
    pub connected: bool,
}

/// Everything the activity HUD shows. Empty parts are not drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActivityHud {
    /// The activity's name.
    pub title: String,
    /// Where the match is.
    pub phase: MatchPhase,
    /// Seconds left in the phase, if it ends.
    pub seconds_left: Option<f32>,
    /// Team scores, by team (none: no teams).
    pub teams: Vec<TeamLine>,
    /// The score that wins, if there is one.
    pub to_win: Option<i32>,
    /// Shared quota: (done, target) and its unit ("ore").
    pub quota: Option<(u32, u32, String)>,
    /// The wave clock, if there are waves.
    pub wave: Option<WaveLine>,
    /// The roles on the local player's side.
    pub roles: Vec<RoleLine>,
    /// The local player's contribution, shown under the crew or the zone.
    pub my_score: Option<i32>,
    /// The hold zone, if the activity has one.
    pub zone: Option<ZoneState>,
    /// What earns contribution: (what, how much), from the activity's data.
    pub scoring: Vec<(String, String)>,
    /// Seconds since the match was decided.
    pub ended_for_s: Option<f32>,
    /// The kill feed, oldest first.
    pub feed: Vec<KillLine>,
    /// Every player, in scoreboard order.
    pub board: Vec<BoardRow>,
    /// Tab or View is held.
    pub board_open: bool,
    /// The result line once decided ("Victory", "Quota met").
    pub result: Option<String>,
    /// The result is good for the local player.
    pub result_good: bool,
    /// Seconds since start, for the warning pulse.
    pub time: f32,
}

/// `m:ss`, rounding up so the clock reads 0:00 only at the end.
pub fn clock(seconds: f32) -> String {
    let s = seconds.max(0.0).ceil() as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

/// `12,400`.
pub fn thousands(v: u32) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Draws the activity HUD over the screen.
pub fn draw(ctx: &egui::Context, s: &ActivityHud, t: &Theme, icons: Icons<'_>) {
    let p = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::unique("fate-activity-hud"),
    ));
    let screen = ctx.content_rect();
    let m = t.px(t.file.margin);
    // Under the compass.
    let top = screen.top() + m + t.px(50.0);
    let clock_r = match_clock(&p, t, s, screen.center().x, top);
    if s.teams.len() >= 2 {
        team_scores(&p, t, s, clock_r);
    }
    let mut y = clock_r.bottom() + t.px(14.0);
    if let Some(q) = &s.quota {
        y = quota_bar(&p, t, q, screen.center().x, y) + t.px(10.0);
    }
    if let Some(w) = &s.wave {
        wave_line(&p, t, s, w, screen.center().x, y);
    }
    if let Some(z) = &s.zone
        && s.phase == MatchPhase::Running
    {
        zone_line(&p, t, s, z, screen.center().x, y + t.px(8.0));
    }
    if !s.roles.is_empty() {
        crew(&p, t, s, icons, screen);
    }
    kill_feed(&p, t, s, icons, screen);
    if s.end_screen() {
        scoreboard(&p, t, s, screen);
        return;
    }
    if let Some(r) = &s.result {
        result(&p, t, s, r, screen);
    }
    if s.board_open && !s.board.is_empty() {
        scoreboard(&p, t, s, screen);
    }
}

impl ActivityHud {
    /// Whether the end screen is up: a match with teams is decided and the
    /// banner has had its time.
    pub fn end_screen(&self) -> bool {
        self.result.is_some()
            && self.teams.len() >= 2
            && !self.board.is_empty()
            && self
                .ended_for_s
                .is_some_and(|s| s >= HudTimes::builtin().banner_s)
    }
}

/// The hold zone's state in the score's size, as wide as the score row, in the
/// colour of the team that has it, with the time to the next hold; contested,
/// it is white over a bar in both teams' colours. The local player's
/// contribution is under it.
fn zone_line(p: &Painter, t: &Theme, s: &ActivityHud, z: &ZoneState, cx: f32, top: f32) {
    let r = Rect::from_min_size(
        pos2(cx - t.px(176.0), top),
        vec2(
            t.px(352.0),
            t.px(if s.my_score.is_some() { 66.0 } else { 42.0 }),
        ),
    );
    t.panel(p, r);
    let (text, colour) = match z {
        ZoneState::Open => ("Zone open".to_string(), t.text),
        ZoneState::Contested => ("Zone contested".to_string(), t.text),
        ZoneState::Held {
            mine, next_in_s, ..
        } => (
            format!(
                "{} the zone · {}",
                if *mine { "You hold" } else { "Rivals hold" },
                clock(*next_in_s)
            ),
            team_colour(t, *mine),
        ),
    };
    t.text(
        p,
        pos2(cx, r.top() + t.px(20.0)),
        Align2::CENTER_CENTER,
        text,
        t.title(),
        colour,
    );
    if let Some(v) = s.my_score {
        t.text(
            p,
            pos2(cx, r.top() + t.px(45.0)),
            Align2::CENTER_CENTER,
            format!("Your contribution {v}"),
            t.body(),
            t.text,
        );
    }
    let bar = Rect::from_min_max(pos2(r.left(), r.bottom() - t.px(4.0)), r.max);
    let part = |from: f32, to: f32| {
        Rect::from_min_max(
            pos2(bar.left() + bar.width() * from, bar.top()),
            pos2(bar.left() + bar.width() * to, bar.bottom()),
        )
    };
    match z {
        ZoneState::Open => {}
        ZoneState::Contested => {
            // Your team's side is the left, as in the score.
            p.rect_filled(part(0.0, 0.5), 0.0, team_colour(t, true));
            p.rect_filled(part(0.5, 1.0), 0.0, team_colour(t, false));
        }
        ZoneState::Held { done, .. } => {
            p.rect_filled(bar, 0.0, Theme::fade(t.text, 0.12));
            p.rect_filled(part(0.0, done.clamp(0.0, 1.0)), 0.0, colour);
        }
    }
}

fn team_colour(t: &Theme, friendly: bool) -> Color32 {
    if friendly { t.cyan } else { t.heat }
}

/// The match clock; returns its panel.
fn match_clock(p: &Painter, t: &Theme, s: &ActivityHud, cx: f32, top: f32) -> Rect {
    let r = Rect::from_min_size(pos2(cx - t.px(64.0), top), vec2(t.px(128.0), t.px(48.0)));
    t.panel(p, r);
    let label = match s.phase {
        MatchPhase::Lobby => "Waiting",
        MatchPhase::Countdown => "Starts in",
        MatchPhase::Running => "",
        MatchPhase::Ended => "Final",
    };
    let time = s.seconds_left.map_or_else(|| "--:--".into(), clock);
    let urgent = s.phase == MatchPhase::Running
        && s.seconds_left
            .is_some_and(|x| x <= HudTimes::builtin().urgent_s);
    let colour = if urgent { t.danger } else { t.text };
    if label.is_empty() {
        t.text(
            p,
            r.center(),
            Align2::CENTER_CENTER,
            time,
            t.title(),
            colour,
        );
    } else {
        t.text(
            p,
            pos2(r.center().x, r.top() + t.px(13.0)),
            Align2::CENTER_CENTER,
            label.to_uppercase(),
            t.small(),
            t.dim,
        );
        t.text(
            p,
            pos2(r.center().x, r.top() + t.px(32.0)),
            Align2::CENTER_CENTER,
            time,
            t.body(),
            colour,
        );
    }
    r
}

/// Your team left of the clock, the others right, each with a bar to the
/// winning score.
fn team_scores(p: &Painter, t: &Theme, s: &ActivityHud, clock: Rect) {
    let mine = s.teams.iter().find(|x| x.mine).or(s.teams.first());
    let other = s.teams.iter().find(|x| Some(*x) != mine);
    let (Some(mine), Some(other)) = (mine, other) else {
        return;
    };
    let w = t.px(104.0);
    let gap = t.px(8.0);
    for (line, left) in [(mine, true), (other, false)] {
        let x = if left {
            clock.left() - gap - w
        } else {
            clock.right() + gap
        };
        let r = Rect::from_min_size(pos2(x, clock.top()), vec2(w, clock.height()));
        t.panel(p, r);
        let colour = team_colour(t, line.mine || (left && !s.teams.iter().any(|x| x.mine)));
        t.text(
            p,
            pos2(r.center().x, r.top() + t.px(21.0)),
            Align2::CENTER_CENTER,
            line.score,
            t.title(),
            colour,
        );
        let name = if line.mine { "Your crew" } else { "Rivals" };
        t.text(
            p,
            pos2(r.center().x, r.bottom() - t.px(11.0)),
            Align2::CENTER_CENTER,
            name.to_uppercase(),
            t.small(),
            t.dim,
        );
        if let Some(win) = s.to_win.filter(|w| *w > 0) {
            let frac = line.score as f32 / win as f32;
            let bar =
                Rect::from_min_size(pos2(r.left(), r.bottom() + t.px(4.0)), vec2(w, t.px(3.0)));
            // Fills towards the clock.
            p.rect_filled(bar, 0.0, Theme::fade(t.text, 0.12));
            let fw = w * frac.clamp(0.0, 1.0);
            let fill = if left {
                Rect::from_min_max(pos2(bar.right() - fw, bar.top()), bar.max)
            } else {
                Rect::from_min_size(bar.min, vec2(fw, bar.height()))
            };
            p.rect_filled(fill, 0.0, colour);
        }
    }
    if let Some(win) = s.to_win.filter(|w| *w > 0) {
        t.text(
            p,
            pos2(clock.center().x, clock.bottom() + t.px(8.0)),
            Align2::CENTER_CENTER,
            format!("FIRST TO {win}"),
            t.small(),
            t.dim,
        );
    }
}

/// The quota bar; returns its bottom.
fn quota_bar(p: &Painter, t: &Theme, q: &(u32, u32, String), cx: f32, top: f32) -> f32 {
    let (done, target, unit) = q;
    let w = t.px(440.0);
    // A panel behind the block, so it reads over bright ground.
    let pad = t.px(10.0);
    t.panel(
        p,
        Rect::from_min_size(
            pos2(cx - w * 0.5 - pad, top - pad * 0.6),
            vec2(w + pad * 2.0, t.px(40.0)),
        ),
    );
    let label_r = t.label(p, pos2(cx - w * 0.5, top), unit, t.dim);
    let frac = if *target == 0 {
        0.0
    } else {
        *done as f32 / *target as f32
    };
    let met = frac >= 1.0;
    t.text(
        p,
        pos2(cx + w * 0.5, label_r.center().y),
        Align2::RIGHT_CENTER,
        format!("{} / {}", thousands(*done), thousands(*target)),
        t.body(),
        if met { t.good } else { t.text },
    );
    let bar = Rect::from_min_size(
        pos2(cx - w * 0.5, label_r.bottom() + t.px(4.0)),
        vec2(w, t.px(9.0)),
    );
    t.bar(p, bar, frac, if met { t.good } else { t.cyan });
    for k in 1..4 {
        let x = bar.left() + bar.width() * k as f32 / 4.0;
        p.line_segment(
            [pos2(x, bar.top()), pos2(x, bar.bottom())],
            Stroke::new(t.px(1.5), Theme::fade(t.panel, 0.9)),
        );
    }
    bar.bottom() + pad * 0.6
}

/// The wave line, or the warning banner before a wave.
fn wave_line(p: &Painter, t: &Theme, s: &ActivityHud, w: &WaveLine, cx: f32, top: f32) {
    let next = w.started + 1;
    if w.warning {
        let pulse = 0.65 + 0.35 * (s.time * 6.0).sin().abs();
        let r = Rect::from_min_size(
            pos2(cx - t.px(170.0), top + t.px(4.0)),
            vec2(t.px(340.0), t.px(46.0)),
        );
        t.panel(p, r);
        p.rect_filled(
            Rect::from_min_size(r.min, vec2(t.px(4.0), r.height())),
            0.0,
            Theme::fade(t.danger, pulse),
        );
        t.text(
            p,
            pos2(r.center().x, r.top() + t.px(15.0)),
            Align2::CENTER_CENTER,
            format!("{} WAVE {next} INCOMING", w.enemy.to_uppercase()),
            t.label_font(),
            Theme::fade(t.danger, pulse),
        );
        if let Some(n) = w.next_in_s {
            t.text(
                p,
                pos2(r.center().x, r.top() + t.px(33.0)),
                Align2::CENTER_CENTER,
                clock(n),
                t.body(),
                t.text,
            );
        }
        return;
    }
    let text = match (w.alive, w.next_in_s) {
        (a, _) if a > 0 => format!("WAVE {} · {a} {} LEFT", w.started, w.enemy.to_uppercase()),
        (_, Some(n)) => format!("WAVE {next} IN {}", clock(n)),
        _ => format!("{} WAVES CLEARED", w.started),
    };
    let colour = if w.alive > 0 { t.heat } else { t.dim };
    t.text(
        p,
        pos2(cx, top + t.px(8.0)),
        Align2::CENTER_CENTER,
        text,
        t.small(),
        colour,
    );
}

/// The roles on your side, right of centre: an icon (or its initial in a
/// hexagon until the icon exists), the name and the head count.
fn crew(p: &Painter, t: &Theme, s: &ActivityHud, icons: Icons<'_>, screen: Rect) {
    let m = t.px(t.file.margin);
    let w = t.px(210.0);
    let row = t.px(34.0);
    let extra = if s.my_score.is_some() { row } else { 0.0 };
    let top = screen.top() + m + t.px(230.0);
    let r = Rect::from_min_size(
        pos2(screen.right() - m - w, top),
        vec2(w, t.px(30.0) + row * s.roles.len() as f32 + extra),
    );
    t.panel(p, r);
    t.label(
        p,
        pos2(r.left() + t.px(12.0), r.top() + t.px(8.0)),
        "Crew",
        t.dim,
    );
    for (i, role) in s.roles.iter().enumerate() {
        let y = r.top() + t.px(30.0) + row * i as f32 + row * 0.5;
        let c = pos2(r.left() + t.px(26.0), y);
        let colour = if role.mine { t.cyan } else { t.text };
        let size = t.px(12.0);
        if role.mine {
            p.rect_filled(
                Rect::from_min_max(
                    pos2(r.left() + t.px(2.0), y - row * 0.45),
                    pos2(r.right() - t.px(2.0), y + row * 0.45),
                ),
                0.0,
                Theme::fade(t.cyan, 0.12),
            );
        }
        p.add(egui::Shape::closed_line(
            Theme::hex_points(c, size),
            Stroke::new(t.px(1.5), colour),
        ));
        // The `role.<id>` icon, or until it exists a placeholder: the
        // role's initial in the hexagon.
        if let Some(tex) = icons(&format!("role.{}", role.id)) {
            let ic = Rect::from_center_size(c, vec2(size * 1.3, size * 1.3));
            p.image(
                tex,
                ic,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                colour,
            );
        } else {
            let initial: String = role.name.chars().take(1).collect();
            t.text(p, c, Align2::CENTER_CENTER, initial, t.small(), colour);
        }
        let name = if role.mine {
            format!("{} (you)", role.name)
        } else {
            role.name.clone()
        };
        t.text(
            p,
            pos2(c.x + t.px(22.0), y),
            Align2::LEFT_CENTER,
            name,
            t.body(),
            colour,
        );
        t.text(
            p,
            pos2(r.right() - t.px(12.0), y),
            Align2::RIGHT_CENTER,
            format!("×{}", role.count),
            t.small(),
            t.dim,
        );
    }
    if let Some(score) = s.my_score {
        let y = r.bottom() - row * 0.5;
        p.line_segment(
            [
                pos2(r.left() + t.px(10.0), y - row * 0.5),
                pos2(r.right() - t.px(10.0), y - row * 0.5),
            ],
            Stroke::new(t.px(1.0), t.rule),
        );
        t.text(
            p,
            pos2(r.left() + t.px(12.0), y),
            Align2::LEFT_CENTER,
            "YOUR SHARE",
            t.small(),
            t.dim,
        );
        t.text(
            p,
            pos2(r.right() - t.px(12.0), y),
            Align2::RIGHT_CENTER,
            thousands(score.max(0) as u32),
            t.body(),
            t.text,
        );
    }
}

/// The kill feed, top right, newest at the top.
fn kill_feed(p: &Painter, t: &Theme, s: &ActivityHud, icons: Icons<'_>, screen: Rect) {
    let m = t.px(t.file.margin);
    let right = screen.right() - m;
    let mut y = screen.top() + m;
    let h = t.px(32.0);
    for k in s.feed.iter().rev() {
        let times = HudTimes::builtin();
        let alpha = if k.age_s <= times.feed_hold_s {
            1.0
        } else {
            (1.0 - (k.age_s - times.feed_hold_s) / times.feed_fade_s.max(1e-3)).max(0.0)
        };
        if alpha <= 0.0 {
            continue;
        }
        let font = t.body();
        let victim = p.layout_no_wrap(k.victim.clone(), font.clone(), Color32::WHITE);
        let by =
            k.by.as_ref()
                .map(|b| p.layout_no_wrap(b.clone(), font.clone(), Color32::WHITE));
        let mark = t.px(16.0);
        let pad = t.px(12.0);
        let gap = t.px(8.0);
        let w = pad * 2.0
            + victim.size().x
            + mark
            + by.as_ref().map_or(0.0, |g| g.size().x + gap * 2.0);
        let r = Rect::from_min_size(pos2(right - w, y), vec2(w, h));
        p.rect_filled(r, 0.0, Theme::fade(t.panel, alpha));
        if k.mine {
            p.rect_filled(
                Rect::from_min_size(pos2(r.right() - t.px(3.0), r.top()), vec2(t.px(3.0), h)),
                0.0,
                Theme::fade(t.cyan, alpha),
            );
        }
        let cy = r.center().y;
        let mut x = r.left() + pad;
        if let Some(b) = &k.by {
            let c = Theme::fade(team_colour(t, k.by_friendly), alpha);
            let g = t.text(p, pos2(x, cy), Align2::LEFT_CENTER, b, font.clone(), c);
            x = g.right() + gap;
        }
        // The wreck mark: the `hud.wreck` icon, or until it exists a
        // placeholder, a ring with a cross.
        let mc = pos2(x + mark * 0.5, cy);
        let colour = Theme::fade(t.text, alpha);
        if let Some(tex) = icons("hud.wreck") {
            p.image(
                tex,
                Rect::from_center_size(mc, vec2(mark, mark)),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                colour,
            );
        } else {
            let stroke = Stroke::new(t.px(1.5), colour);
            p.circle_stroke(mc, mark * 0.45, stroke);
            for d in [-1.0, 1.0] {
                p.line_segment(
                    [
                        pos2(mc.x - mark * 0.3, mc.y - d * mark * 0.3),
                        pos2(mc.x + mark * 0.3, mc.y + d * mark * 0.3),
                    ],
                    stroke,
                );
            }
        }
        x += mark + if k.by.is_some() { gap } else { gap * 0.5 };
        let c = Theme::fade(team_colour(t, k.victim_friendly), alpha);
        t.text(p, pos2(x, cy), Align2::LEFT_CENTER, &k.victim, font, c);
        y += h + t.px(4.0);
    }
}

/// The result banner, under the clock.
fn result(p: &Painter, t: &Theme, s: &ActivityHud, text: &str, screen: Rect) {
    let r = Rect::from_center_size(
        pos2(screen.center().x, screen.top() + screen.height() * 0.3),
        vec2(t.px(520.0), t.px(96.0)),
    );
    t.panel(p, r);
    let c = if s.result_good { t.good } else { t.heat };
    p.rect_filled(
        Rect::from_min_size(
            pos2(r.left(), r.bottom() - t.px(4.0)),
            vec2(r.width(), t.px(4.0)),
        ),
        0.0,
        c,
    );
    t.text(
        p,
        r.center(),
        Align2::CENTER_CENTER,
        text.to_uppercase(),
        t.display(),
        c,
    );
}

/// The scoreboard: a column per team (one for no teams), a row per player.
/// As the end screen it is headed by the result and adds each player's drops.
fn scoreboard(p: &Painter, t: &Theme, s: &ActivityHud, screen: Rect) {
    let mut teams: Vec<Option<u8>> = Vec::new();
    for r in &s.board {
        if !teams.contains(&r.team) {
            teams.push(r.team);
        }
    }
    // The local player's team first.
    let mine = s.board.iter().find(|r| r.me).and_then(|r| r.team);
    teams.sort_by_key(|x| (*x != mine, *x));
    let has_roles = s.board.iter().any(|r| r.role.is_some());
    let ended = s.end_screen();
    let has_drops = ended && s.board.iter().any(|r| r.drops.is_some());
    let row_h = t.px(30.0);
    let drops_w = t.px(if has_drops { 70.0 } else { 0.0 });
    let col_w = t.px(if has_roles { 470.0 } else { 400.0 }) + drops_w;
    // Wide enough for "CONTRIBUTION" on the end screen.
    let score_w = t.px(if ended { 55.0 } else { 0.0 });
    let foot_h = t.px(if s.scoring.is_empty() { 0.0 } else { 30.0 });
    let gap = t.px(16.0);
    let rows = teams
        .iter()
        .map(|team| s.board.iter().filter(|r| r.team == *team).count())
        .max()
        .unwrap_or(0);
    let w = col_w * teams.len() as f32 + gap * (teams.len() as f32 + 1.0);
    let h = t.px(64.0) + row_h * (rows as f32 + 1.0) + t.px(20.0) + foot_h;
    let panel = Rect::from_center_size(screen.center(), vec2(w, h));
    t.panel(p, panel);
    t.text(
        p,
        pos2(panel.left() + gap, panel.top() + t.px(28.0)),
        Align2::LEFT_CENTER,
        &s.title,
        t.title(),
        t.text,
    );
    if let Some(r) = s.result.as_ref().filter(|_| ended) {
        let c = if s.result_good { t.good } else { t.heat };
        p.rect_filled(
            Rect::from_min_size(panel.min, vec2(panel.width(), t.px(4.0))),
            0.0,
            c,
        );
        t.text(
            p,
            pos2(panel.center().x, panel.top() + t.px(28.0)),
            Align2::CENTER_CENTER,
            r.to_uppercase(),
            t.title(),
            c,
        );
    }
    if !s.scoring.is_empty() {
        let parts: Vec<String> = s.scoring.iter().map(|(k, v)| format!("{k} {v}")).collect();
        t.text(
            p,
            pos2(panel.center().x, panel.bottom() - t.px(20.0)),
            Align2::CENTER_CENTER,
            format!("Contribution: {}", parts.join("  ·  ")),
            t.small(),
            t.dim,
        );
    }
    if let Some(left) = s.seconds_left {
        t.text(
            p,
            pos2(panel.right() - gap, panel.top() + t.px(28.0)),
            Align2::RIGHT_CENTER,
            clock(left),
            t.body(),
            t.dim,
        );
    }
    for (ci, team) in teams.iter().enumerate() {
        let x0 = panel.left() + gap + (col_w + gap) * ci as f32;
        let y0 = panel.top() + t.px(64.0);
        let friendly = *team == mine;
        let colour = team_colour(t, friendly);
        let heading = match (team, s.teams.iter().find(|x| Some(x.team) == *team)) {
            (Some(_), Some(score)) => format!(
                "{} · {}",
                if friendly { "Your crew" } else { "Rivals" },
                score.score
            ),
            (Some(_), None) => (if friendly { "Your crew" } else { "Rivals" }).to_string(),
            (None, _) => "Players".to_string(),
        };
        t.label(p, pos2(x0, y0 - t.px(4.0)), &heading, colour);
        // Columns: name, role, K, D, score (right-aligned numbers).
        let sx = col_w - drops_w;
        let mut cols: Vec<(f32, &str)> = vec![
            (sx - t.px(150.0) - score_w * 0.6, "K"),
            (sx - t.px(95.0) - score_w * 0.6, "D"),
            (sx, if ended { "Contribution" } else { "Score" }),
        ];
        if has_drops {
            cols.push((col_w, "Drops"));
        }
        let head_y = y0 + row_h * 0.75;
        for (cx, name) in &cols {
            t.text(
                p,
                pos2(x0 + cx, head_y),
                Align2::RIGHT_CENTER,
                name.to_uppercase(),
                t.small(),
                t.dim,
            );
        }
        if has_roles {
            t.text(
                p,
                pos2(x0 + t.px(170.0), head_y),
                Align2::LEFT_CENTER,
                "ROLE",
                t.small(),
                t.dim,
            );
        }
        for (ri, r) in s.board.iter().filter(|r| r.team == *team).enumerate() {
            let y = y0 + row_h * (ri as f32 + 1.5) + t.px(4.0);
            let row = Rect::from_min_max(
                pos2(x0 - t.px(6.0), y - row_h * 0.45),
                pos2(x0 + col_w + t.px(6.0), y + row_h * 0.45),
            );
            if r.me {
                p.rect_filled(row, 0.0, Theme::fade(t.cyan, 0.14));
                p.rect_filled(
                    Rect::from_min_size(row.min, vec2(t.px(3.0), row.height())),
                    0.0,
                    t.cyan,
                );
            } else if ri % 2 == 1 {
                p.rect_filled(row, 0.0, Theme::fade(t.text, 0.04));
            }
            let c = if !r.connected {
                t.dim
            } else if r.me {
                t.cyan
            } else {
                t.text
            };
            let name = if r.connected {
                r.name.clone()
            } else {
                format!("{} (away)", r.name)
            };
            t.text(p, pos2(x0, y), Align2::LEFT_CENTER, name, t.body(), c);
            if let Some(role) = &r.role {
                t.text(
                    p,
                    pos2(x0 + t.px(170.0), y),
                    Align2::LEFT_CENTER,
                    role,
                    t.small(),
                    t.dim,
                );
            }
            let nums = [
                r.kills.to_string(),
                r.deaths.to_string(),
                r.score.to_string(),
                r.drops.map_or_else(|| "–".to_string(), |d| d.to_string()),
            ];
            for ((cx, _), v) in cols.iter().zip(nums) {
                t.text(p, pos2(x0 + cx, y), Align2::RIGHT_CENTER, v, t.body(), c);
            }
        }
    }
}

/// A Quarry Rush HUD mid-match, for tests and the gallery.
pub fn demo_quarry(time: f32) -> ActivityHud {
    let role = |id: &str, name: &str, count, mine| RoleLine {
        id: id.into(),
        name: name.into(),
        count,
        mine,
    };
    ActivityHud {
        title: "Quarry Rush".into(),
        phase: MatchPhase::Running,
        seconds_left: Some(372.0),
        quota: Some((2_450, 6_000, "Ore".into())),
        wave: Some(WaveLine {
            started: 1,
            next_in_s: Some(9.0),
            warning: true,
            alive: 0,
            enemy: "Hollow".into(),
        }),
        roles: vec![
            role("digger", "Digger", 2, true),
            role("hauler", "Hauler", 2, false),
            role("guard", "Guard", 2, false),
        ],
        my_score: Some(640),
        time,
        ..Default::default()
    }
}

/// A Scrapyard Brawl HUD mid-match, for tests and the gallery.
pub fn demo_brawl(time: f32, board_open: bool) -> ActivityHud {
    let row = |i: u8, team, kills, deaths| BoardRow {
        name: format!("Player {}", i + 1),
        team: Some(team),
        kills,
        deaths,
        score: i32::from(kills),
        me: i == 0,
        connected: i != 7,
        ..Default::default()
    };
    ActivityHud {
        title: "Scrapyard Brawl".into(),
        phase: MatchPhase::Running,
        seconds_left: Some(204.0),
        teams: vec![
            TeamLine {
                team: 0,
                score: 14,
                mine: true,
            },
            TeamLine {
                team: 1,
                score: 11,
                mine: false,
            },
        ],
        to_win: Some(25),
        zone: Some(ZoneState::Held {
            mine: true,
            next_in_s: 6.0,
            done: 0.6,
        }),
        my_score: Some(342),
        scoring: vec![
            ("Wreck".into(), "30".into()),
            ("Assist".into(), "10".into()),
            ("150 damage".into(), "1".into()),
            ("Zone hold".into(), "150".into()),
        ],
        feed: vec![
            KillLine {
                by: Some("Player 4".into()),
                by_friendly: false,
                victim: "Player 3".into(),
                victim_friendly: true,
                mine: false,
                age_s: 3.0,
            },
            KillLine {
                by: Some("Player 1".into()),
                by_friendly: true,
                victim: "Player 8".into(),
                victim_friendly: false,
                mine: true,
                age_s: 1.0,
            },
        ],
        board: (0..12)
            .map(|i| row(i, i % 2, u16::from(6 - i / 2), u16::from(i / 3)))
            .collect(),
        board_open,
        time,
        ..Default::default()
    }
}

/// The end screen of the same match, for tests and the gallery.
pub fn demo_brawl_end(time: f32) -> ActivityHud {
    let mut s = demo_brawl(time, false);
    s.phase = MatchPhase::Ended;
    s.seconds_left = Some(9.0);
    s.ended_for_s = Some(6.0);
    s.result = Some("Victory".into());
    s.result_good = true;
    s.feed.clear();
    for r in &mut s.board {
        r.score = i32::from(r.kills) * 130 + 40;
        r.drops = r.connected.then_some((1 + r.score as u32 / 190).min(3));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Pos2;

    fn run(state: &ActivityHud) -> usize {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &Theme::default());
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0))),
            ..Default::default()
        };
        let mut out = ctx.run_pass(input, |ctx| draw(ctx, state, &Theme::default(), &|_| None));
        out.textures_delta.clear();
        out.shapes.len()
    }

    #[test]
    fn both_huds_draw_headless() {
        let quarry = run(&demo_quarry(0.0));
        let brawl = run(&demo_brawl(0.0, false));
        let board = run(&demo_brawl(0.0, true));
        assert!(quarry > 10 && brawl > 10);
        assert!(board > brawl, "the scoreboard adds shapes");
        assert!(run(&ActivityHud::default()) > 0);
    }

    #[test]
    fn the_end_screen_follows_the_banner() {
        let mut s = demo_brawl_end(0.0);
        assert!(s.end_screen());
        let full = run(&s);
        s.ended_for_s = Some(0.0);
        assert!(!s.end_screen(), "the banner first");
        assert!(run(&s) < full);
        // Without teams there is only the banner.
        let mut s = demo_brawl_end(0.0);
        s.teams.clear();
        assert!(!s.end_screen());
    }

    #[test]
    fn the_zone_line_shows_only_in_play() {
        let mut s = demo_brawl(0.0, false);
        let held = run(&s);
        s.zone = Some(ZoneState::Open);
        assert!(run(&s) < held, "no bar while nobody is in it");
        s.phase = MatchPhase::Countdown;
        let before = run(&s);
        s.zone = None;
        assert_eq!(run(&s), before);
    }

    #[test]
    fn delivered_icons_replace_the_placeholders() {
        // With `role.*` and `hud.wreck` delivered, each is one image instead
        // of a drawn placeholder.
        let count = |icons: crate::hud::Icons<'_>| {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx, &Theme::default());
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0))),
                ..Default::default()
            };
            let mut s = demo_brawl(0.0, false);
            s.roles = demo_quarry(0.0).roles;
            let mut out = ctx.run_pass(input, |ctx| draw(ctx, &s, &Theme::default(), icons));
            out.textures_delta.clear();
            out.shapes.len()
        };
        let none = count(&|_| None);
        let all = count(&|id: &str| {
            (id.starts_with("role.") || id == "hud.wreck").then_some(egui::TextureId::User(1))
        });
        assert!(all < none, "{all} shapes with icons, {none} without");
    }

    #[test]
    fn clocks_and_numbers_read_as_people_expect() {
        assert_eq!(clock(372.0), "6:12");
        assert_eq!(clock(0.2), "0:01");
        assert_eq!(clock(-3.0), "0:00");
        assert_eq!(thousands(6_000), "6,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(12), "12");
    }

    #[test]
    fn old_feed_lines_are_not_drawn() {
        let mut s = demo_brawl(0.0, false);
        let with = run(&s);
        for k in &mut s.feed {
            k.age_s = 60.0;
        }
        assert!(run(&s) < with);
    }
}
