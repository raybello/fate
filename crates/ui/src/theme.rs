//! The Fate UI theme (FATE-38): palette, type scale and drawing helpers for
//! chamfered translucent panels with thin rules. Values come from
//! `data/ui_theme.ron`; the type is Inter (OFL, `assets/fonts/`).

use egui::{
    Color32, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2, Rect, Stroke, pos2, vec2,
};
use serde::Deserialize;

/// One rarity colour.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RarityColor {
    /// Tier name, as in `data/rarity.ron`.
    pub tier: String,
    /// sRGB hex.
    pub color: String,
}

/// `data/ui_theme.ron`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ThemeFile {
    /// File format version.
    pub version: u32,
    /// Font family name.
    pub font: String,
    /// Small text, points at 1080p.
    pub text_small: f32,
    /// Body text.
    pub text_body: f32,
    /// Uppercase labels.
    pub text_label: f32,
    /// Titles.
    pub text_title: f32,
    /// The objective line under the radar (playtest finding 14).
    pub text_objective: f32,
    /// Big numbers (speed, ammo).
    pub text_display: f32,
    /// Letter spacing of labels, points.
    pub label_tracking: f32,
    /// Panel fill.
    pub panel: String,
    /// Panel fill alpha.
    pub panel_alpha: f32,
    /// Alpha of the panel fill behind the garage and roster side columns,
    /// over the 3D view: high enough that secondary text keeps 4.5:1
    /// contrast over a white sky (FATE-53 playtest QA, finding 3).
    pub scene_panel_alpha: f32,
    /// Rule colour.
    pub rule: String,
    /// Rule alpha.
    pub rule_alpha: f32,
    /// Text.
    pub text: String,
    /// Secondary text.
    pub text_dim: String,
    /// Secondary text, labels and headings on the garage and roster columns
    /// over the 3D view (`scene_panel_alpha`): 4.5:1 over a white sky.
    pub text_dim_scene: String,
    /// Resonance (cyan).
    pub resonance: String,
    /// Resonance (violet).
    pub resonance_alt: String,
    /// Heat and warnings.
    pub heat: String,
    /// Danger.
    pub danger: String,
    /// Healthy.
    pub good: String,
    /// Rarity tiers.
    pub rarity: Vec<RarityColor>,
    /// Panel corner chamfer, points.
    pub chamfer: f32,
    /// Screen margin, points.
    pub margin: f32,
    /// Opacity of the grain texture over panels (0 turns it off).
    pub grain_alpha: f32,
    /// Grain texture scale: points per texture repeat at 1080p.
    pub grain_tile: f32,
}

/// `data/ui_theme.ron`, compiled in.
pub const THEME_RON: &str = include_str!("../../../data/ui_theme.ron");

impl ThemeFile {
    /// The embedded theme file.
    pub fn builtin() -> &'static Self {
        static F: std::sync::OnceLock<ThemeFile> = std::sync::OnceLock::new();
        F.get_or_init(|| ron::from_str(THEME_RON).expect("data/ui_theme.ron is valid"))
    }

    /// A palette colour by its key in the file (`"resonance"`, `"good"`,
    /// ...), as `#rrggbb`: how other data files name the theme's colours
    /// (FATE-158's objective cues).
    pub fn color_of(&self, key: &str) -> Option<&str> {
        Some(match key {
            "panel" => &self.panel,
            "rule" => &self.rule,
            "text" => &self.text,
            "text_dim" => &self.text_dim,
            "text_dim_scene" => &self.text_dim_scene,
            "resonance" => &self.resonance,
            "resonance_alt" => &self.resonance_alt,
            "heat" => &self.heat,
            "danger" => &self.danger,
            "good" => &self.good,
            _ => return None,
        })
    }
}

/// Parses `#rrggbb`.
pub fn hex(s: &str) -> Color32 {
    let c = |i: usize| {
        s.get(i..i + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .unwrap_or(0)
    };
    Color32::from_rgb(c(1), c(3), c(5))
}

/// The theme, resolved for drawing.
#[derive(Clone, Debug)]
pub struct Theme {
    /// The file.
    pub file: ThemeFile,
    /// Points per 1080p point (window height / 1080).
    pub scale: f32,
    /// Panel fill.
    pub panel: Color32,
    /// Rule.
    pub rule: Color32,
    /// Text.
    pub text: Color32,
    /// Dim text.
    pub dim: Color32,
    /// [`ThemeFile::text_dim_scene`].
    pub dim_scene: Color32,
    /// Cyan.
    pub cyan: Color32,
    /// Violet.
    pub violet: Color32,
    /// Orange.
    pub heat: Color32,
    /// Red.
    pub danger: Color32,
    /// Green.
    pub good: Color32,
    /// The panel grain texture (`assets/ui/panel_grain.png`), once the
    /// client has registered it.
    pub grain: Option<egui::TextureId>,
}

impl Default for Theme {
    fn default() -> Self {
        Self::new(1.0)
    }
}

impl Theme {
    /// The compiled-in theme at `scale`.
    pub fn new(scale: f32) -> Self {
        let file: ThemeFile = ron::from_str(THEME_RON).expect("data/ui_theme.ron is valid");
        let a = |c: Color32, alpha: f32| {
            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha * 255.0) as u8)
        };
        Self {
            panel: a(hex(&file.panel), file.panel_alpha),
            rule: a(hex(&file.rule), file.rule_alpha),
            text: hex(&file.text),
            dim: hex(&file.text_dim),
            dim_scene: hex(&file.text_dim_scene),
            cyan: hex(&file.resonance),
            violet: hex(&file.resonance_alt),
            heat: hex(&file.heat),
            danger: hex(&file.danger),
            good: hex(&file.good),
            grain: None,
            file,
            scale,
        }
    }

    /// A rarity colour by tier name (white if unknown).
    pub fn rarity(&self, tier: &str) -> Color32 {
        self.file
            .rarity
            .iter()
            .find(|r| r.tier.eq_ignore_ascii_case(tier))
            .map_or(Color32::WHITE, |r| hex(&r.color))
    }

    /// `v` 1080p points in screen points.
    pub fn px(&self, v: f32) -> f32 {
        v * self.scale
    }

    /// Body font.
    pub fn body(&self) -> FontId {
        FontId::new(self.px(self.file.text_body), FontFamily::Proportional)
    }

    /// The objective line's font (semibold, `text_objective`).
    pub fn objective(&self) -> FontId {
        FontId::new(
            self.px(self.file.text_objective),
            FontFamily::Name("semibold".into()),
        )
    }

    /// Small font.
    pub fn small(&self) -> FontId {
        FontId::new(self.px(self.file.text_small), FontFamily::Proportional)
    }

    /// Label font (semibold).
    pub fn label_font(&self) -> FontId {
        FontId::new(
            self.px(self.file.text_label),
            FontFamily::Name("semibold".into()),
        )
    }

    /// Title font (semibold).
    pub fn title(&self) -> FontId {
        FontId::new(
            self.px(self.file.text_title),
            FontFamily::Name("semibold".into()),
        )
    }

    /// Display font for big numbers (semibold).
    pub fn display(&self) -> FontId {
        FontId::new(
            self.px(self.file.text_display),
            FontFamily::Name("semibold".into()),
        )
    }

    /// The same colour at `alpha` (0..1) of its alpha.
    pub fn fade(c: Color32, alpha: f32) -> Color32 {
        Color32::from_rgba_unmultiplied(
            c.r(),
            c.g(),
            c.b(),
            (f32::from(c.a()) * alpha.clamp(0.0, 1.0)) as u8,
        )
    }

    /// The outline of `r` with its top-left and bottom-right corners cut.
    pub fn chamfer_points(&self, r: Rect, cut: f32) -> Vec<Pos2> {
        let c = cut.min(r.width() * 0.5).min(r.height() * 0.5);
        vec![
            pos2(r.left() + c, r.top()),
            pos2(r.right(), r.top()),
            pos2(r.right(), r.bottom() - c),
            pos2(r.right() - c, r.bottom()),
            pos2(r.left(), r.bottom()),
            pos2(r.left(), r.top() + c),
        ]
    }

    /// A chamfered translucent panel with a thin rule.
    pub fn panel(&self, p: &Painter, r: Rect) {
        let pts = self.chamfer_points(r, self.px(self.file.chamfer));
        p.add(egui::Shape::convex_polygon(
            pts.clone(),
            self.panel,
            Stroke::NONE,
        ));
        if let Some(tex) = self.grain
            && self.file.grain_alpha > 0.0
        {
            // A fan over the chamfered outline, the texture tiling in screen
            // space so neighbouring panels share one grain.
            let tile = self.px(self.file.grain_tile).max(1.0);
            let colour = Theme::fade(Color32::WHITE, self.file.grain_alpha);
            let mut mesh = egui::Mesh::with_texture(tex);
            for q in &pts {
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: *q,
                    uv: pos2(q.x / tile, q.y / tile),
                    color: colour,
                });
            }
            for i in 1..pts.len() as u32 - 1 {
                mesh.add_triangle(0, i, i + 1);
            }
            p.add(egui::Shape::mesh(mesh));
        }
        p.add(egui::Shape::closed_line(
            pts,
            Stroke::new(self.px(1.0).max(1.0), self.rule),
        ));
    }

    /// An uppercase, letter-spaced label at `pos` (top-left).
    pub fn label(&self, p: &Painter, pos: Pos2, text: &str, color: Color32) -> Rect {
        let mut job = egui::text::LayoutJob::default();
        job.append(
            &text.to_uppercase(),
            0.0,
            egui::TextFormat {
                font_id: self.label_font(),
                color,
                extra_letter_spacing: self.px(self.file.label_tracking),
                ..Default::default()
            },
        );
        let g = p.layout_job(job);
        let r = Rect::from_min_size(pos, g.size());
        p.galley(
            pos + vec2(0.0, self.shadow_offset()),
            g.clone(),
            Theme::shadow(color),
        );
        p.galley(pos, g, color);
        r
    }

    /// Text with a soft drop shadow, so it reads over bright sky and sand
    /// as well as over panels.
    pub fn text(
        &self,
        p: &Painter,
        pos: Pos2,
        align: egui::Align2,
        text: impl ToString,
        font: FontId,
        color: Color32,
    ) -> Rect {
        let text = text.to_string();
        p.text(
            pos + vec2(0.0, self.shadow_offset()),
            align,
            &text,
            font.clone(),
            Theme::shadow(color),
        );
        p.text(pos, align, text, font, color)
    }

    fn shadow_offset(&self) -> f32 {
        self.px(1.2).max(1.0)
    }

    fn shadow(c: Color32) -> Color32 {
        Color32::from_rgba_unmultiplied(0, 0, 0, (f32::from(c.a()) * 0.55) as u8)
    }

    /// A horizontal bar: track plus fill `frac` (0..1).
    pub fn bar(&self, p: &Painter, r: Rect, frac: f32, color: Color32) {
        p.rect_filled(r, 0.0, Theme::fade(self.text, 0.12));
        let w = r.width() * frac.clamp(0.0, 1.0);
        p.rect_filled(Rect::from_min_size(r.min, vec2(w, r.height())), 0.0, color);
    }

    /// A regular hexagon frame (flat top) of `radius` at `c`.
    pub fn hex_points(c: Pos2, radius: f32) -> Vec<Pos2> {
        (0..6)
            .map(|i| {
                let a = std::f32::consts::FRAC_PI_3 * i as f32;
                pos2(c.x + radius * a.cos(), c.y + radius * a.sin())
            })
            .collect()
    }

    /// A ring arc from 12 o'clock clockwise through `frac` of a turn.
    pub fn ring(&self, p: &Painter, c: Pos2, radius: f32, frac: f32, width: f32, color: Color32) {
        let n = 48;
        let pts: Vec<Pos2> = (0..=((n as f32 * frac.clamp(0.0, 1.0)) as usize))
            .map(|i| {
                let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * i as f32 / n as f32;
                pos2(c.x + radius * a.cos(), c.y + radius * a.sin())
            })
            .collect();
        if pts.len() > 1 {
            p.add(egui::Shape::line(pts, Stroke::new(width, color)));
        }
    }
}

/// Installs Inter (regular and semibold) and the Fate visuals into `ctx`.
pub fn install(ctx: &egui::Context, theme: &Theme) {
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        "inter".into(),
        FontData::from_static(include_bytes!("../../../assets/fonts/Inter-Regular.ttf")).into(),
    );
    fonts.font_data.insert(
        "inter-semibold".into(),
        FontData::from_static(include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf")).into(),
    );
    fonts
        .families
        .insert(FontFamily::Proportional, vec!["inter".into()]);
    fonts
        .families
        .insert(FontFamily::Monospace, vec!["inter".into()]);
    fonts.families.insert(
        FontFamily::Name("semibold".into()),
        vec!["inter-semibold".into()],
    );
    ctx.set_fonts(fonts);
    let mut style = (*ctx.global_style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = theme.panel;
    style.visuals.window_fill = theme.panel;
    style.visuals.override_text_color = Some(theme.text);
    style.visuals.selection.bg_fill = Theme::fade(theme.cyan, 0.35);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, theme.cyan);
    ctx.set_global_style(style);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_parses_and_resolves_colours() {
        let t = Theme::new(2.0);
        assert_eq!(t.cyan, Color32::from_rgb(0x3f, 0xe6, 0xff));
        assert_eq!(t.rarity("Exotic"), Color32::from_rgb(0xff, 0xb2, 0x3f));
        assert_eq!(t.px(10.0), 20.0);
        assert_eq!(t.file.rarity.len(), 5);
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 40.0));
        assert_eq!(t.chamfer_points(r, 6.0).len(), 6);
    }

    /// WCAG relative luminance of an sRGB colour (0..1 channels).
    fn luminance(c: [f32; 3]) -> f32 {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
    }

    fn rgb(c: Color32) -> [f32; 3] {
        [c.r(), c.g(), c.b()].map(|v| f32::from(v) / 255.0)
    }

    /// FATE-53 playtest QA, finding 3: the roster column's labels and
    /// headings (`text_dim_scene`) keep WCAG's 4.5:1 over the column's
    /// backing on a white sky, the worst case. The UI blends in linear
    /// light, so the backing's luminance is the blend of the panel's and
    /// white's (1.0).
    #[test]
    fn secondary_text_keeps_4_5_to_1_over_a_white_sky() {
        let t = Theme::new(1.0);
        let a = t.file.scene_panel_alpha;
        let bg = a * luminance(rgb(hex(&t.file.panel))) + (1.0 - a);
        let fg = luminance(rgb(t.dim_scene));
        let ratio = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
        assert!(ratio >= 4.5, "text_dim over the column: {ratio:.2}:1");
    }
}
