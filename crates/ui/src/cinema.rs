//! Cutscene presentation (FATE-37): letterbox bars, the subtitle line and
//! the skip hint, drawn over the scene; and mission subtitles outside
//! cutscenes.
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────────┐
//! │██████████████████████████████████████████████████████████████████│
//! │                                                                  │
//! │                                                                  │
//! │              A spark falls on a dead world.                      │
//! │██████████████████████████████████████████  ◔ HOLD E  SKIP ███████│
//! └──────────────────────────────────────────────────────────────────┘
//! ```
//!
//! Like the HUD, nothing here reads the ECS: the client fills a
//! [`CinemaState`] each frame.

use egui::{Align2, Color32, Rect, pos2, vec2};

use crate::theme::Theme;

/// Each letterbox bar's height, as a fraction of the screen height, fully in.
pub const BAR_FRACTION: f32 = 0.11;
/// How fast the bars slide in and out, fraction of their height per second.
pub const BAR_SPEED: f32 = 2.5;

/// What the cutscene layer shows this frame.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CinemaState {
    /// Letterbox 0 (none) to 1 (bars fully in). Animate it with [`ease_bars`].
    pub letterbox: f32,
    /// The subtitle line.
    pub subtitle: Option<String>,
    /// Skip hold progress 0..1, while the scene can be skipped.
    pub skip: Option<f32>,
    /// The skip button's label, for example `E` or `X`.
    pub skip_button: String,
    /// A contextual tutorial hint (outside cutscenes).
    pub hint: Option<String>,
}

/// Moves the bars towards `on` over `dt` seconds.
pub fn ease_bars(current: f32, on: bool, dt: f32) -> f32 {
    let target = if on { 1.0 } else { 0.0 };
    let step = BAR_SPEED * dt;
    if (target - current).abs() <= step {
        target
    } else {
        current + step * (target - current).signum()
    }
}

/// Draws the layer (nothing when there is nothing to show).
pub fn draw(ctx: &egui::Context, s: &CinemaState, t: &Theme) {
    let p = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("fate-cinema"),
    ));
    let screen = ctx.content_rect();
    let k = s.letterbox.clamp(0.0, 1.0);
    let k = k * k * (3.0 - 2.0 * k);
    let bar = screen.height() * BAR_FRACTION * k;
    if bar > 0.5 {
        p.rect_filled(
            Rect::from_min_size(screen.min, vec2(screen.width(), bar)),
            0.0,
            Color32::BLACK,
        );
        p.rect_filled(
            Rect::from_min_size(
                pos2(screen.left(), screen.bottom() - bar),
                vec2(screen.width(), bar),
            ),
            0.0,
            Color32::BLACK,
        );
    }
    if let Some(line) = &s.subtitle {
        // Above the bottom bar in a cutscene; on the lower third otherwise.
        let y = if bar > 0.5 {
            screen.bottom() - bar - t.px(26.0)
        } else {
            screen.bottom() - screen.height() * 0.27
        };
        let font = t.title();
        let galley = p.layout_no_wrap(line.clone(), font.clone(), t.text);
        let w = galley.size().x + t.px(36.0);
        let h = galley.size().y + t.px(14.0);
        p.rect_filled(
            Rect::from_center_size(pos2(screen.center().x, y), vec2(w, h)),
            t.px(3.0),
            Color32::from_rgba_unmultiplied(0, 0, 0, if bar > 0.5 { 90 } else { 140 }),
        );
        t.text(
            &p,
            pos2(screen.center().x, y),
            Align2::CENTER_CENTER,
            line,
            font,
            t.text,
        );
    }
    if let Some(h) = &s.hint
        && bar <= 0.5
    {
        // Above the interaction prompt.
        let c = pos2(
            screen.center().x,
            screen.bottom() - t.px(t.file.margin + 206.0),
        );
        let galley = p.layout_no_wrap(h.clone(), t.small(), t.text);
        let r = Rect::from_center_size(
            c,
            vec2(galley.size().x + t.px(40.0), galley.size().y + t.px(16.0)),
        );
        t.panel(&p, r);
        p.line_segment(
            [
                pos2(r.left() + t.px(10.0), r.top() + t.px(6.0)),
                pos2(r.left() + t.px(10.0), r.bottom() - t.px(6.0)),
            ],
            egui::Stroke::new(t.px(2.0), t.cyan),
        );
        t.text(&p, c, Align2::CENTER_CENTER, h, t.small(), t.text);
    }
    if let Some(frac) = s.skip
        && bar > t.px(20.0)
    {
        let cy = screen.bottom() - bar * 0.5;
        let x = screen.right() - t.px(t.file.margin);
        let label = t.text(
            &p,
            pos2(x, cy),
            Align2::RIGHT_CENTER,
            format!("HOLD {}  SKIP", s.skip_button),
            t.label_font(),
            if frac > 0.0 { t.text } else { t.dim },
        );
        let c = pos2(label.left() - t.px(16.0), cy);
        t.ring(&p, c, t.px(8.0), 1.0, t.px(2.0), Theme::fade(t.dim, 0.5));
        t.ring(&p, c, t.px(8.0), frac, t.px(2.5), t.cyan);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bars_ease_in_and_out_and_stop_at_the_ends() {
        let mut k = 0.0;
        for _ in 0..30 {
            k = ease_bars(k, true, 1.0 / 60.0);
        }
        assert!(k > 0.9 && k <= 1.0, "{k}");
        for _ in 0..60 {
            k = ease_bars(k, true, 1.0 / 60.0);
        }
        assert_eq!(k, 1.0);
        for _ in 0..60 {
            k = ease_bars(k, false, 1.0 / 60.0);
        }
        assert_eq!(k, 0.0);
    }

    fn run(s: &CinemaState) -> usize {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &Theme::default());
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1080.0))),
            ..Default::default()
        };
        let mut out = ctx.run_pass(input, |ctx| draw(ctx, s, &Theme::default()));
        out.textures_delta.clear();
        out.shapes.len()
    }

    #[test]
    fn it_draws_headless() {
        let cut = CinemaState {
            letterbox: 1.0,
            subtitle: Some("A spark falls on a dead world.".into()),
            skip: Some(0.4),
            skip_button: "E".into(),
            hint: None,
        };
        assert!(run(&cut) >= 4, "bars, subtitle, skip");
        let play = CinemaState {
            subtitle: Some("This body still moves.".into()),
            hint: Some("W / S: throttle and brake".into()),
            ..Default::default()
        };
        assert!(run(&play) >= 2);
        assert_eq!(run(&CinemaState::default()), 0);
    }
}
