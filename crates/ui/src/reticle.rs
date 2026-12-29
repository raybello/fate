//! Per-weapon vector reticles (FATE-143), loaded from `data/reticles.ron` and
//! drawn crisp at any resolution via egui.

use std::collections::{BTreeMap, HashSet};

use egui::{Color32, Painter, Pos2, Rect, Stroke, pos2, vec2};
use serde::Deserialize;

use crate::hud::Icons;
use crate::theme::{Theme, hex};

/// `data/reticles.ron`, embedded.
pub const RETICLES_FILE: (&str, &str) = (
    "data/reticles.ron",
    include_str!("../../../data/reticles.ron"),
);

/// One vector primitive in reticle space (points at 1080p, centred at `(0, 0)`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ReticlePrimitive {
    /// Straight line segment.
    Line {
        /// Start point.
        from: (f32, f32),
        /// End point.
        to: (f32, f32),
        /// Stroke width, pt.
        width: f32,
        /// Shifts radially with spread bloom.
        #[serde(default)]
        dynamic: bool,
    },
    /// Circular arc in degrees (0 = +X right, 90 = +Y down).
    Arc {
        /// Radius, pt.
        radius: f32,
        /// Start angle, degrees.
        start_deg: f32,
        /// End angle, degrees.
        end_deg: f32,
        /// Stroke width, pt.
        width: f32,
        /// Expands radius with spread bloom.
        #[serde(default)]
        dynamic: bool,
    },
    /// Full circle.
    Circle {
        /// Radius, pt.
        radius: f32,
        /// Stroke width, pt (ignored when `filled`).
        width: f32,
        /// Filled disc vs outline.
        #[serde(default)]
        filled: bool,
        /// Expands radius with spread bloom.
        #[serde(default)]
        dynamic: bool,
    },
    /// Angular chevron pointing along `angle_deg` (0 = up).
    Chevron {
        /// Apex position.
        at: (f32, f32),
        /// Arm length, pt.
        size: f32,
        /// Orientation, degrees (0 = pointing up).
        #[serde(default)]
        angle_deg: f32,
        /// Stroke width, pt.
        width: f32,
        /// Shifts radially with spread bloom.
        #[serde(default)]
        dynamic: bool,
    },
    /// Solid centre or marker dot.
    Dot {
        /// Position.
        at: (f32, f32),
        /// Radius, pt.
        radius: f32,
    },
    /// Vertical drop / range tick ladder below centre.
    TickLadder {
        /// First rung y offset below centre, pt.
        start_y: f32,
        /// Vertical spacing between rungs, pt.
        step_y: f32,
        /// Width of each rung, pt.
        widths: Vec<f32>,
        /// Stroke width, pt.
        width: f32,
    },
}

/// One reticle entry in `data/reticles.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReticleDef {
    /// Human-readable display name.
    pub name: String,
    /// Short description for reference docs.
    #[serde(default)]
    pub description: String,
    /// Optional base reticle id to inherit from (for derived exotic reticles).
    #[serde(default)]
    pub base: Option<String>,
    /// Optional hex colour accent override (e.g. `#9b6bff`).
    #[serde(default)]
    pub color_accent: Option<String>,
    /// Optional icon id (used by `possess` to keep the possess reticle icon).
    #[serde(default)]
    pub icon: Option<String>,
    /// Optional continuous spin speed for extra/derived primitives, deg/s.
    #[serde(default)]
    pub spin_deg_s: f32,
    /// Overall scale multiplier (defaults to 1.0).
    #[serde(default = "default_one")]
    pub scale: f32,
    /// Spread ring expansion scale (defaults to 1.0).
    #[serde(default = "default_one")]
    pub spread_ring_scale: f32,
    /// Vector primitives (appended to `base`'s primitives when derived).
    #[serde(default)]
    pub primitives: Vec<ReticlePrimitive>,
}

fn default_one() -> f32 {
    1.0
}

/// `data/reticles.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReticlesFile {
    /// Format version (1).
    pub version: u32,
    /// Reticles keyed by id (`mg_rapid`, `rocket`, `exotic_resonance_lance`, ...).
    pub reticles: BTreeMap<String, ReticleDef>,
}

/// A reticle with `base` inheritance resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedReticle {
    /// Reticle id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Accent colour override if specified.
    pub accent: Option<Color32>,
    /// Optional icon id.
    pub icon: Option<String>,
    /// Spin speed, rad/s.
    pub spin_rad_s: f32,
    /// Scale factor.
    pub scale: f32,
    /// Spread expansion factor.
    pub spread_ring_scale: f32,
    /// Base primitives (non-spinning).
    pub base_primitives: Vec<ReticlePrimitive>,
    /// Own primitives (spin at `spin_rad_s` when non-zero).
    pub own_primitives: Vec<ReticlePrimitive>,
}

impl ReticlesFile {
    /// Parses and validates `data/reticles.ron`.
    pub fn parse(src: &str) -> Result<Self, String> {
        let f: Self = ron::from_str(src).map_err(|e| format!("{}: {e}", RETICLES_FILE.0))?;
        if f.version != 1 {
            return Err(format!(
                "{}: unsupported version {}",
                RETICLES_FILE.0, f.version
            ));
        }
        for id in f.reticles.keys() {
            f.resolve(id)?;
        }
        Ok(f)
    }

    /// The embedded reticle catalogue.
    pub fn builtin() -> &'static Self {
        static C: std::sync::OnceLock<ReticlesFile> = std::sync::OnceLock::new();
        C.get_or_init(|| Self::parse(RETICLES_FILE.1).expect("embedded data/reticles.ron"))
    }

    /// Resolves `id`, walking any `base` chain and rejecting cycles or missing ids.
    pub fn resolve(&self, id: &str) -> Result<ResolvedReticle, String> {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = id;
        while let Some(def) = self.reticles.get(cur) {
            if !seen.insert(cur) {
                return Err(format!("reticle inheritance cycle at {cur}"));
            }
            chain.push((cur, def));
            match def.base.as_deref() {
                Some(parent) => cur = parent,
                None => break,
            }
        }
        if chain.is_empty() || !self.reticles.contains_key(cur) {
            return Err(format!("unknown reticle id {cur}"));
        }
        let leaf = chain[0].1;
        let mut base_primitives = Vec::new();
        for (_, def) in chain.iter().skip(1).rev() {
            base_primitives.extend(def.primitives.iter().cloned());
        }
        let accent = chain
            .iter()
            .find_map(|(_, d)| d.color_accent.as_deref().map(hex));
        let icon = chain.iter().find_map(|(_, d)| d.icon.clone());
        Ok(ResolvedReticle {
            id: id.to_string(),
            name: leaf.name.clone(),
            accent,
            icon,
            spin_rad_s: leaf.spin_deg_s.to_radians(),
            scale: leaf.scale,
            spread_ring_scale: leaf.spread_ring_scale,
            base_primitives,
            own_primitives: leaf.primitives.clone(),
        })
    }
}

/// Live weapon & aim state driving the reticle each frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ReticleState {
    /// Reticle id in `data/reticles.ron` (defaults to `"mg_balanced"`).
    pub id: String,
    /// Current weapon spread cone half-angle, rad.
    pub spread_rad: f32,
    /// Weapon heat 0..1.
    pub heat: f32,
    /// Reload progress 0..1 while reloading.
    pub reload: Option<f32>,
    /// True when overheated and locked.
    pub overheat_lock: bool,
    /// True when locked onto a visible enemy.
    pub locked: bool,
    /// True when the active barrel is aligned with the firing solution.
    pub aligned: bool,
    /// True when the firing solution is clamped by mount limits.
    pub blocked: bool,
    /// Screen-space `(0..1, 0..1)` point where the barrel actually points when
    /// slewing (`None` when aligned or off-screen).
    pub barrel_at: Option<(f32, f32)>,
    /// Ballistic shortfall fraction `0..1` when target is out of range.
    pub shortfall_frac: Option<f32>,
    /// Elapsed UI time, s (for animated exotic spin).
    pub time_s: f32,
}

impl Default for ReticleState {
    fn default() -> Self {
        Self {
            id: "mg_balanced".into(),
            spread_rad: 0.008,
            heat: 0.0,
            reload: None,
            overheat_lock: false,
            locked: false,
            aligned: true,
            blocked: false,
            barrel_at: None,
            shortfall_frac: None,
            time_s: 0.0,
        }
    }
}

fn lerp_color(a: Color32, b: Color32, k: f32) -> Color32 {
    let k = k.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * k).round() as u8;
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

fn rotate(pt: (f32, f32), ang: f32) -> (f32, f32) {
    if ang == 0.0 {
        return pt;
    }
    let (s, c) = ang.sin_cos();
    (pt.0 * c - pt.1 * s, pt.0 * s + pt.1 * c)
}

fn expand_point(pt: (f32, f32), bloom_pt: f32) -> (f32, f32) {
    let len = (pt.0 * pt.0 + pt.1 * pt.1).sqrt();
    if len < 1e-4 {
        return pt;
    }
    let k = (len + bloom_pt) / len;
    (pt.0 * k, pt.1 * k)
}

fn draw_arc(p: &Painter, center: Pos2, radius: f32, start_rad: f32, end_rad: f32, stroke: Stroke) {
    let steps =
        (((end_rad - start_rad).abs() * 18.0 / std::f32::consts::PI).ceil() as usize).max(4);
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let a = start_rad + (end_rad - start_rad) * (i as f32 / steps as f32);
            center + vec2(a.cos() * radius, a.sin() * radius)
        })
        .collect();
    p.add(egui::Shape::line(pts, stroke));
}

struct DrawParams {
    scale: f32,
    bloom_pt: f32,
    rot_rad: f32,
    color: Color32,
    outline: Color32,
    out_pad: f32,
    shortfall_frac: Option<f32>,
}

fn draw_outlined_line(
    p: &Painter,
    a: Pos2,
    b: Pos2,
    fg_w: f32,
    fg: Color32,
    out_pad: f32,
    out: Color32,
) {
    let d = b - a;
    let len = d.length();
    let ext = if len > 1e-3 {
        d / len * (out_pad * 0.35)
    } else {
        vec2(0.0, 0.0)
    };
    p.line_segment([a - ext, b + ext], Stroke::new(fg_w + out_pad, out));
    p.line_segment([a, b], Stroke::new(fg_w, fg));
}

fn draw_primitives(
    p: &Painter,
    t: &Theme,
    center: Pos2,
    prims: &[ReticlePrimitive],
    dp: &DrawParams,
) {
    let to_pos = |pt: (f32, f32), dynamic: bool| {
        let pt = if dynamic {
            expand_point(pt, dp.bloom_pt)
        } else {
            pt
        };
        let pt = rotate(pt, dp.rot_rad);
        center + vec2(t.px(pt.0 * dp.scale), t.px(pt.1 * dp.scale))
    };

    for prim in prims {
        match prim {
            ReticlePrimitive::Line {
                from,
                to,
                width,
                dynamic,
            } => {
                let w = t.px(*width).max(1.5);
                draw_outlined_line(
                    p,
                    to_pos(*from, *dynamic),
                    to_pos(*to, *dynamic),
                    w,
                    dp.color,
                    dp.out_pad,
                    dp.outline,
                );
            }
            ReticlePrimitive::Arc {
                radius,
                start_deg,
                end_deg,
                width,
                dynamic,
            } => {
                let r = t.px((*radius + if *dynamic { dp.bloom_pt } else { 0.0 }) * dp.scale);
                let w = t.px(*width).max(1.5);
                let s = start_deg.to_radians() + dp.rot_rad;
                let e = end_deg.to_radians() + dp.rot_rad;
                draw_arc(p, center, r, s, e, Stroke::new(w + dp.out_pad, dp.outline));
                draw_arc(p, center, r, s, e, Stroke::new(w, dp.color));
            }
            ReticlePrimitive::Circle {
                radius,
                width,
                filled,
                dynamic,
            } => {
                let r = t.px((*radius + if *dynamic { dp.bloom_pt } else { 0.0 }) * dp.scale);
                if *filled {
                    p.circle_filled(center, r + dp.out_pad * 0.5, dp.outline);
                    p.circle_filled(center, r, dp.color);
                } else {
                    let w = t.px(*width).max(1.5);
                    p.circle_stroke(center, r, Stroke::new(w + dp.out_pad, dp.outline));
                    p.circle_stroke(center, r, Stroke::new(w, dp.color));
                }
            }
            ReticlePrimitive::Chevron {
                at,
                size,
                angle_deg,
                width,
                dynamic,
            } => {
                let apex = to_pos(*at, *dynamic);
                let a = angle_deg.to_radians() + dp.rot_rad;
                let s = t.px(*size * dp.scale);
                // 0 deg points up (-Y); wings trail back at ±135 deg.
                let left_ang = a + 2.356_194_5;
                let right_ang = a - 2.356_194_5;
                let l = apex + vec2(left_ang.sin() * s, -left_ang.cos() * s);
                let r = apex + vec2(right_ang.sin() * s, -right_ang.cos() * s);
                let w = t.px(*width).max(1.5);
                p.add(egui::Shape::line(
                    vec![l, apex, r],
                    Stroke::new(w + dp.out_pad, dp.outline),
                ));
                p.add(egui::Shape::line(
                    vec![l, apex, r],
                    Stroke::new(w, dp.color),
                ));
            }
            ReticlePrimitive::Dot { at, radius } => {
                let pos = to_pos(*at, false);
                let r = t.px(*radius * dp.scale).max(1.6);
                p.circle_filled(pos, r + dp.out_pad * 0.5, dp.outline);
                p.circle_filled(pos, r, dp.color);
            }
            ReticlePrimitive::TickLadder {
                start_y,
                step_y,
                widths,
                width,
            } => {
                let w = t.px(*width).max(1.5);
                for (i, tw) in widths.iter().enumerate() {
                    let y = start_y + step_y * i as f32;
                    let half = tw * 0.5;
                    draw_outlined_line(
                        p,
                        to_pos((-half, y), false),
                        to_pos((half, y), false),
                        w,
                        dp.color,
                        dp.out_pad,
                        dp.outline,
                    );
                }
                if let Some(frac) = dp.shortfall_frac
                    && !widths.is_empty()
                {
                    let max_y = start_y + step_y * (widths.len().saturating_sub(1) as f32);
                    let y = start_y + (max_y - start_y) * frac.clamp(0.0, 1.0);
                    let m = to_pos((0.0, y), false);
                    let r = t.px(5.5 * dp.scale).max(4.5);
                    let xw = t.px(2.0).max(1.8);
                    draw_outlined_line(
                        p,
                        m + vec2(-r, -r * 0.65),
                        m + vec2(r, r * 0.65),
                        xw,
                        t.danger,
                        dp.out_pad,
                        dp.outline,
                    );
                    draw_outlined_line(
                        p,
                        m + vec2(-r, r * 0.65),
                        m + vec2(r, -r * 0.65),
                        xw,
                        t.danger,
                        dp.out_pad,
                        dp.outline,
                    );
                }
            }
        }
    }
}

/// Draws the active weapon's vector reticle and reactive state indicators
/// (spread bloom, heat tint, reload ring, overheat lock, enemy lock bracket,
/// slewing barrel marker, and blocked state).
pub fn draw_reticle(p: &Painter, t: &Theme, icons: Icons<'_>, screen: Rect, state: &ReticleState) {
    let center = screen.center();
    let catalogue = ReticlesFile::builtin();
    let resolved = catalogue
        .resolve(&state.id)
        .or_else(|_| catalogue.resolve("mg_balanced"))
        .expect("mg_balanced reticle exists");

    // Dark outline from theme panel (#0A0F16) guarantees >= 4.5:1 contrast
    // against bright sky, pale ground, and dark terrain alike.
    let outline = Theme::fade(t.panel, 0.90);
    let out_pad = t.px(2.4).max(2.0);

    // Base colour reacts to lock, overheat lock, heat and exotic accent.
    let base_color = if state.overheat_lock {
        t.heat
    } else if state.locked {
        t.danger
    } else {
        let base = resolved.accent.unwrap_or(t.text);
        if state.heat > 0.15 {
            lerp_color(base, t.heat, ((state.heat - 0.15) / 0.85).clamp(0.0, 1.0))
        } else {
            base
        }
    };

    // Spread bloom in 1080p points (~550 pt per radian at standard FOV).
    let bloom_pt = (state.spread_rad * 420.0 * resolved.spread_ring_scale).clamp(0.0, 22.0);

    // Optional icon (used by `possess` to preserve the possess reticle icon).
    if let Some(icon_id) = &resolved.icon
        && let Some(tex) = icons(icon_id)
    {
        let s = t.px(26.0 * resolved.scale);
        let r = Rect::from_center_size(center, vec2(s, s));
        p.image(
            tex,
            r.translate(vec2(1.0, 1.0)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            outline,
        );
        p.image(
            tex,
            r,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            base_color,
        );
    }

    draw_primitives(
        p,
        t,
        center,
        &resolved.base_primitives,
        &DrawParams {
            scale: resolved.scale,
            bloom_pt,
            rot_rad: 0.0,
            color: base_color,
            outline,
            out_pad,
            shortfall_frac: state.shortfall_frac,
        },
    );
    draw_primitives(
        p,
        t,
        center,
        &resolved.own_primitives,
        &DrawParams {
            scale: resolved.scale,
            bloom_pt,
            rot_rad: resolved.spin_rad_s * state.time_s,
            color: base_color,
            outline,
            out_pad,
            shortfall_frac: state.shortfall_frac,
        },
    );

    // Enemy lock: unmistakable danger-red bracket ring + chamfered corner
    // brackets, dark-outlined for crisp contrast over bright sky and ground.
    if state.locked {
        let ring_r = t.px(19.0 + bloom_pt * 0.4);
        let rw = t.px(1.5).max(1.4);
        p.circle_stroke(center, ring_r, Stroke::new(rw + out_pad, outline));
        p.circle_stroke(center, ring_r, Stroke::new(rw, Theme::fade(t.danger, 0.92)));

        let r = t.px(23.0 + bloom_pt * 0.4);
        let ch = t.px(7.0);
        let bw = t.px(2.2).max(2.0);
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let corner = center + vec2(sx * r, sy * r);
            let pts = vec![
                corner + vec2(-sx * ch, 0.0),
                corner + vec2(-sx * ch * 0.35, -sy * ch * 0.35),
                corner + vec2(0.0, -sy * ch),
            ];
            p.add(egui::Shape::line(
                pts.clone(),
                Stroke::new(bw + out_pad, outline),
            ));
            p.add(egui::Shape::line(pts, Stroke::new(bw, t.danger)));
        }
    }

    // Reloading: dark backing track + outlined cyan progress arc around reticle.
    if let Some(prog) = state.reload {
        let r = t.px(19.0);
        let aw = t.px(2.4).max(2.0);
        p.circle_stroke(
            center,
            r,
            Stroke::new(aw + out_pad, Theme::fade(t.panel, 0.72)),
        );
        let start = -std::f32::consts::FRAC_PI_2;
        let end = start + std::f32::consts::TAU * prog.clamp(0.0, 1.0);
        draw_arc(p, center, r, start, end, Stroke::new(aw + out_pad, outline));
        draw_arc(p, center, r, start, end, Stroke::new(aw, t.cyan));
    }

    // Overheat lock or mount limit blocked indicator (outlined X).
    if state.overheat_lock || state.blocked {
        let c = if state.overheat_lock {
            t.danger
        } else {
            t.heat
        };
        let d = t.px(7.5).max(6.0);
        let off = vec2(t.px(17.0), t.px(-17.0));
        let m = center + off;
        let xw = t.px(2.2).max(1.8);
        draw_outlined_line(
            p,
            m + vec2(-d * 0.5, -d * 0.5),
            m + vec2(d * 0.5, d * 0.5),
            xw,
            c,
            out_pad,
            outline,
        );
        draw_outlined_line(
            p,
            m + vec2(-d * 0.5, d * 0.5),
            m + vec2(d * 0.5, -d * 0.5),
            xw,
            c,
            out_pad,
            outline,
        );
    }

    // Secondary barrel marker while turret is slewing / unaligned.
    if !state.aligned
        && let Some((bx, by)) = state.barrel_at
    {
        let bpos = pos2(
            screen.left() + bx * screen.width(),
            screen.top() + by * screen.height(),
        );
        let d = t.px(5.0).max(4.5);
        let dw = t.px(1.8).max(1.5);
        let diamond = vec![
            bpos + vec2(0.0, -d),
            bpos + vec2(d, 0.0),
            bpos + vec2(0.0, d),
            bpos + vec2(-d, 0.0),
        ];
        p.add(egui::Shape::closed_line(
            diamond.clone(),
            Stroke::new(dw + out_pad, outline),
        ));
        p.add(egui::Shape::closed_line(diamond, Stroke::new(dw, t.cyan)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel_luminance(c: Color32) -> f32 {
        let lin = |v: u8| {
            let s = v as f32 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }

    fn contrast_ratio(a: Color32, b: Color32) -> f32 {
        let (la, lb) = (rel_luminance(a), rel_luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn reticle_contrast_meets_wcag_aa_over_sky_ground_and_dark_terrain() {
        let t = Theme::default();
        let bright_sky = Color32::from_rgb(0xD8, 0xE2, 0xEC);
        let pale_ground = Color32::from_rgb(0xC8, 0xD0, 0xD8);
        let dark_terrain = Color32::from_rgb(0x1A, 0x20, 0x28);
        // Dark outline holds >= 4.5:1 against bright sky and pale ground.
        assert!(contrast_ratio(t.panel, bright_sky) >= 4.5);
        assert!(contrast_ratio(t.panel, pale_ground) >= 4.5);
        // Bright foreground holds >= 4.5:1 against dark outline and dark terrain.
        assert!(contrast_ratio(t.text, t.panel) >= 4.5);
        assert!(contrast_ratio(t.text, dark_terrain) >= 4.5);
        assert!(contrast_ratio(t.danger, t.panel) >= 4.5);
    }

    #[test]
    fn builtin_reticles_parse_and_resolve_all_required_ids() {
        let f = ReticlesFile::builtin();
        for id in [
            "mg_rapid",
            "mg_balanced",
            "mg_heavy",
            "automatic",
            "lmg",
            "rocket",
            "cannon",
            "possess",
            "exotic_resonance_lance",
        ] {
            let r = f.resolve(id).expect(id);
            assert!(!r.own_primitives.is_empty(), "{id} has primitives");
        }
        let exotic = f.resolve("exotic_resonance_lance").unwrap();
        assert!(!exotic.base_primitives.is_empty(), "exotic inherits base");
        assert!(exotic.accent.is_some());
        assert!(exotic.spin_rad_s > 0.0);
    }
}
