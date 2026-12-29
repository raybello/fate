//! The playtest feedback note (FATE-116): F8 opens a box to type into;
//! Enter saves the note with a screenshot and the session's input replay
//! (the client writes them), Esc cancels. A toast says where it went.

use egui::{Align2, Color32, Rect, Stroke, pos2, vec2};

use crate::theme::Theme;

/// Longest note, in characters.
pub const MAX_CHARS: usize = 2000;

/// Draws the note box with `text` typed so far; `time` blinks the caret.
pub fn draw_note(ctx: &egui::Context, t: &Theme, text: &str, time: f32) {
    let screen = ctx.content_rect();
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("fate-feedback"));
    let p = ctx.layer_painter(layer);
    p.rect_filled(screen, 0.0, Theme::fade(Color32::from_rgb(4, 7, 11), 0.45));
    let r = Rect::from_center_size(screen.center(), vec2(t.px(680.0), t.px(260.0)));
    p.rect_filled(r, 0.0, Theme::fade(crate::theme::hex(&t.file.panel), 0.95));
    t.panel(&p, r);
    let pad = t.px(20.0);
    t.label(&p, r.min + vec2(pad, pad), "Playtest feedback", t.cyan);
    t.text(
        &p,
        r.min + vec2(pad, pad + t.px(24.0)),
        Align2::LEFT_TOP,
        "What happened? Enter saves the note with a screenshot and the replay of this session. Esc cancels.",
        t.small(),
        t.dim,
    );
    let field = Rect::from_min_max(
        r.min + vec2(pad, pad + t.px(56.0)),
        r.max - vec2(pad, pad + t.px(22.0)),
    );
    p.rect_stroke(
        field,
        0.0,
        Stroke::new(t.px(1.0), Theme::fade(t.rule, 0.8)),
        egui::StrokeKind::Inside,
    );
    let galley = p.layout(
        text.to_string(),
        t.body(),
        t.text,
        field.width() - t.px(16.0),
    );
    // Keep the end of a long note in view.
    let over = (galley.size().y - (field.height() - t.px(16.0))).max(0.0);
    let clip = p.with_clip_rect(field.shrink(t.px(2.0)));
    let origin = field.min + vec2(t.px(8.0), t.px(8.0) - over);
    // The caret, a thin bar after the last character (FATE-159: it was the
    // character U+258F, which Inter does not have, so it drew as a
    // missing-glyph box).
    let end = galley
        .pos_from_cursor(galley.end())
        .translate(origin.to_vec2());
    clip.galley(origin, galley, t.text);
    if (time * 2.0) as i64 % 2 == 0 {
        clip.rect_filled(
            Rect::from_min_size(end.min, vec2(t.px(1.5), end.height())),
            0.0,
            t.text,
        );
    }
    t.text(
        &p,
        pos2(r.right() - pad, r.bottom() - pad),
        Align2::RIGHT_BOTTOM,
        format!("{} / {MAX_CHARS}", text.chars().count()),
        t.small(),
        t.dim,
    );
}

/// A one-line toast at the top centre, fading with `alpha`.
pub fn draw_toast(ctx: &egui::Context, t: &Theme, msg: &str, alpha: f32) {
    let screen = ctx.content_rect();
    let layer = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("fate-feedback-toast"),
    );
    let p = ctx.layer_painter(layer);
    let galley = p.layout_no_wrap(msg.to_string(), t.body(), t.text);
    // Below the cutscene letterbox's top bar (about 11 % of the height), so
    // a notice shown during the intro is not covered.
    let y = (screen.top() + t.px(120.0)).max(screen.top() + screen.height() * 0.12 + t.px(28.0));
    let r = Rect::from_center_size(
        pos2(screen.center().x, y),
        galley.size() + vec2(t.px(32.0), t.px(16.0)),
    );
    p.rect_filled(
        r,
        0.0,
        Theme::fade(crate::theme::hex(&t.file.panel), 0.9 * alpha),
    );
    p.line_segment(
        [r.left_top(), r.left_bottom()],
        Stroke::new(t.px(3.0), Theme::fade(t.good, alpha)),
    );
    t.text(
        &p,
        r.center(),
        Align2::CENTER_CENTER,
        msg,
        t.body(),
        Theme::fade(t.text, alpha),
    );
}

/// Applies typed `s` to `note`: printable characters only, up to
/// [`MAX_CHARS`].
pub fn type_into(note: &mut String, s: &str) {
    for c in s.chars().filter(|c| !c.is_control()) {
        if note.chars().count() >= MAX_CHARS {
            break;
        }
        note.push(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_keeps_printable_text_within_the_limit() {
        let mut n = String::new();
        type_into(&mut n, "Fell\u{8} through\n the road ");
        assert_eq!(n, "Fell through the road ");
        type_into(&mut n, &"x".repeat(MAX_CHARS));
        assert_eq!(n.chars().count(), MAX_CHARS);
    }

    #[test]
    fn the_note_draws_headless() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &Theme::default());
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            draw_note(ctx, &Theme::default(), "The forklift fell over", 0.3);
            draw_toast(ctx, &Theme::default(), "Saved", 1.0);
        });
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
    }

    /// The caret is a bar drawn while the blink is on (FATE-159: it was a
    /// character Inter does not have).
    #[test]
    fn the_caret_blinks_as_a_bar() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &Theme::default());
        let mut count = |time: f32| {
            let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
                draw_note(ctx, &Theme::default(), "Note", time);
            });
            out.textures_delta.clear();
            out.shapes.len()
        };
        let (on, off) = (count(0.1), count(0.6));
        assert_eq!(on, off + 1, "caret on {on} shapes, off {off}");
    }
}
