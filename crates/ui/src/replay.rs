//! The replay viewer's panel (FATE-64 part 2): a timeline to scrub along,
//! play, pause and speed, the players to follow, and the match's state at
//! the tick shown: who is in, each vehicle's health, the wrecks so far and
//! whether the replay still matches the hashes the server stored.
//!
//! The client fills a [`ReplayView`] each frame and applies the
//! [`ReplayEvent`]s that [`draw`] returns. The buttons say what they do in
//! words: Inter has no transport glyphs.

use egui::{Align2, RichText, vec2};

use crate::theme::Theme;

/// Playback speeds offered, × real time.
pub const SPEEDS: [f32; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0];

/// What the panel shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplayView {
    /// "Match 41 · Yard skirmish".
    pub title: String,
    /// Where the replay came from (a path or `s3://` URL).
    pub source: String,
    /// The tick shown.
    pub tick: u32,
    /// Ticks in the replay.
    pub ticks: u32,
    /// Ticks per second.
    pub tick_rate: u32,
    /// Playing, not paused.
    pub playing: bool,
    /// × real time.
    pub speed: f32,
    /// The hash check so far, in words.
    pub check: String,
    /// `Some(true)` while every checkpoint so far matched, `Some(false)` after
    /// a mismatch, `None` before the first checkpoint.
    pub check_ok: Option<bool>,
    /// One row per player slot.
    pub players: Vec<PlayerRow>,
    /// The slot the camera follows.
    pub following: Option<usize>,
    /// What has happened up to the tick shown, newest last.
    pub feed: Vec<String>,
}

/// A player slot's state at the tick shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerRow {
    /// The slot.
    pub slot: usize,
    /// "Slot 3 · account 1007".
    pub name: String,
    /// The team, in team activities.
    pub team: Option<u8>,
    /// "in", "dropped" or "left", from the match log.
    pub status: String,
    /// Part health, 0 to 1.
    pub health: f32,
    /// Ground speed, km/h.
    pub speed_kmh: f32,
    /// Wrecked by now.
    pub wrecked: bool,
}

/// What the user asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReplayEvent {
    /// Play (true) or pause.
    Play(bool),
    /// Go to this tick.
    Seek(u32),
    /// Play at this speed.
    Speed(f32),
    /// Follow this slot's vehicle, or free the camera.
    Follow(Option<usize>),
}

/// `m:ss.d` for `tick` at `rate`.
pub fn clock(tick: u32, rate: u32) -> String {
    let tenths = u64::from(tick) * 10 / u64::from(rate.max(1));
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// Draws the panel; returns what was asked for this frame.
pub fn draw(ctx: &egui::Context, v: &ReplayView, t: &Theme) -> Vec<ReplayEvent> {
    let mut out = Vec::new();
    let frame = egui::Frame::new()
        .fill(Theme::fade(crate::theme::hex(&t.file.panel), 0.92))
        .stroke(egui::Stroke::new(t.px(1.0), Theme::fade(t.rule, 0.8)))
        .inner_margin(t.px(12.0));
    let rate = v.tick_rate.max(1);
    let step = rate * 5;

    egui::Area::new(egui::Id::unique("fate-replay-bar"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -t.px(16.0)))
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(t.px(980.0));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&v.title).color(t.cyan).strong());
                    ui.label(RichText::new(&v.source).color(t.dim).small());
                });
                ui.horizontal(|ui| {
                    if ui.button("Back 5 s").clicked() {
                        out.push(ReplayEvent::Seek(v.tick.saturating_sub(step)));
                    }
                    let play = if v.playing { "Pause" } else { "Play" };
                    if ui.button(play).clicked() {
                        out.push(ReplayEvent::Play(!v.playing));
                    }
                    if ui.button("Forward 5 s").clicked() {
                        out.push(ReplayEvent::Seek((v.tick + step).min(v.ticks)));
                    }
                    ui.separator();
                    for s in SPEEDS {
                        let label = if s < 1.0 {
                            format!("{s}×")
                        } else {
                            format!("{s:.0}×")
                        };
                        if ui.selectable_label(v.speed == s, label).clicked() {
                            out.push(ReplayEvent::Speed(s));
                        }
                    }
                    ui.separator();
                    ui.label(
                        RichText::new(format!(
                            "{} / {}  (tick {})",
                            clock(v.tick, rate),
                            clock(v.ticks, rate),
                            v.tick
                        ))
                        .color(t.text)
                        .monospace(),
                    );
                });
                let mut at = v.tick;
                let slider = egui::Slider::new(&mut at, 0..=v.ticks.max(1))
                    .show_value(false)
                    .trailing_fill(true);
                ui.spacing_mut().slider_width = t.px(950.0);
                if ui.add(slider).changed() && at != v.tick {
                    out.push(ReplayEvent::Seek(at));
                }
                let color = match v.check_ok {
                    Some(true) => t.good,
                    Some(false) => t.danger,
                    None => t.dim,
                };
                ui.label(RichText::new(&v.check).color(color));
            });
        });

    egui::Area::new(egui::Id::unique("fate-replay-players"))
        .order(egui::Order::Foreground)
        .anchor(Align2::RIGHT_TOP, vec2(-t.px(16.0), t.px(16.0)))
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(t.px(360.0));
                ui.label(RichText::new("Players").color(t.cyan).strong());
                if ui
                    .selectable_label(v.following.is_none(), "Free camera")
                    .clicked()
                {
                    out.push(ReplayEvent::Follow(None));
                }
                egui::ScrollArea::vertical()
                    .id_salt("fate-replay-rows")
                    .max_height(t.px(420.0))
                    .show(ui, |ui| {
                        for p in &v.players {
                            let mut line = p.name.clone();
                            if let Some(team) = p.team {
                                line.push_str(&format!(" · team {team}"));
                            }
                            let health = if p.wrecked {
                                "wrecked".to_string()
                            } else {
                                format!("{:.0} %", p.health * 100.0)
                            };
                            line.push_str(&format!(
                                "\n{} · {health} · {:.0} km/h",
                                p.status, p.speed_kmh
                            ));
                            let color = if p.wrecked || p.status != "in" {
                                t.dim
                            } else {
                                t.text
                            };
                            let followed = v.following == Some(p.slot);
                            if ui
                                .selectable_label(followed, RichText::new(line).color(color))
                                .clicked()
                            {
                                out.push(ReplayEvent::Follow(Some(p.slot)));
                            }
                        }
                    });
                if !v.feed.is_empty() {
                    ui.separator();
                    ui.label(RichText::new("Match").color(t.cyan).strong());
                    for line in v.feed.iter().rev().take(8) {
                        ui.label(RichText::new(line).color(t.dim).small());
                    }
                }
            });
        });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_reads_minutes_seconds_and_tenths() {
        assert_eq!(clock(0, 60), "0:00.0");
        assert_eq!(clock(90, 60), "0:01.5");
        assert_eq!(clock(60 * 75, 60), "1:15.0");
    }

    #[test]
    fn the_panel_draws_with_no_input_and_asks_for_nothing() {
        let ctx = egui::Context::default();
        let v = ReplayView {
            title: "Match 41 · Yard skirmish".into(),
            ticks: 600,
            tick_rate: 60,
            speed: 1.0,
            players: vec![PlayerRow {
                slot: 0,
                name: "Slot 0".into(),
                status: "in".into(),
                health: 1.0,
                ..Default::default()
            }],
            ..Default::default()
        };
        let t = Theme::default();
        crate::theme::install(&ctx, &t);
        let mut events = Vec::new();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            events = draw(ctx, &v, &t);
        });
        out.textures_delta.clear();
        assert!(events.is_empty());
        assert!(!out.shapes.is_empty(), "nothing drawn");
    }
}
