//! The HUD (FATE-38): an original Fate layout on the genre's conventions.
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────────┐
//! │ (radar)            [ compass strip / waypoint ]                  │
//! │ objective          [ boss or elite bar ]                         │
//! │                                                                  │
//! │                         +  hit numbers                 toasts    │
//! │ event feed                                                       │
//! │ (super)(1)(2)(3)        [ hold F  POSSESS ]                      │
//! │ [primary  12 | 240]     [ shield ]                SPEED   GEAR   │
//! │ [special][heavy]        [ integrity ▮▮▮▮▮▯ ]      rpm charge heat│
//! └──────────────────────────────────────────────────────────────────┘
//! ```
//!
//! The client fills a [`HudState`] each frame from the game; nothing here
//! reads the ECS. Icons are looked up by id (`assets/icons/<kind>/<id>.png`)
//! through an [`Icons`] callback; missing icons draw as theme glyphs.

use egui::{Align2, Color32, Painter, Pos2, Rect, Stroke, TextureId, pos2, vec2};

use crate::theme::Theme;

/// A radar contact.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum BlipKind {
    /// The current objective.
    Objective,
    /// A waypoint.
    Waypoint,
    /// Friendly.
    Ally,
    /// Hostile.
    Enemy,
    /// A salvage node or pickup.
    Salvage,
}

/// One radar contact, relative to the player in metres (x right, z
/// forward in world axes; the radar rotates by the heading).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Blip {
    /// World x offset, m.
    pub dx: f32,
    /// World z offset, m.
    pub dz: f32,
    /// What it is.
    pub kind: BlipKind,
}

/// One part's health, for the integrity bar and damage silhouette.
#[derive(Clone, Debug, PartialEq)]
pub struct PartBar {
    /// Display name.
    pub name: String,
    /// Health 0..1 (0 = broken off or dead).
    pub frac: f32,
}

/// An ability slot.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AbilitySlot {
    /// Icon id (`ability.pulse`, ...).
    pub icon: String,
    /// Display name.
    pub name: String,
    /// Charge 0..1 (1 = ready).
    pub charge: f32,
}

/// A weapon slot.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WeaponSlot {
    /// The mount it sits on, as labelled on the HUD (`BED H`, `TURRET`).
    pub mount: String,
    /// Icon id (`weapon.mg_light`, ...); empty when the mount has no weapon.
    pub icon: String,
    /// Display name.
    pub name: String,
    /// Rounds in the magazine.
    pub mag: u32,
    /// Reserve rounds.
    pub reserve: u32,
    /// Rarity tier name.
    pub rarity: String,
}

/// A boss or elite health bar.
#[derive(Clone, Debug, PartialEq)]
pub struct BossBar {
    /// Name.
    pub name: String,
    /// Health 0..1.
    pub frac: f32,
    /// Segments (phases).
    pub segments: u32,
    /// An elite (smaller bar) rather than a boss.
    pub elite: bool,
}

/// A floating hit number.
#[derive(Clone, Debug, PartialEq)]
pub struct HitNumber {
    /// Screen position, 0..1.
    pub at: (f32, f32),
    /// Damage.
    pub value: u32,
    /// Critical hit.
    pub crit: bool,
    /// Seconds since the hit.
    pub age: f32,
}

/// A line in the event feed or a pickup toast.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Text.
    pub text: String,
    /// Seconds since it appeared.
    pub age: f32,
}

/// An interaction prompt (possess, scavenge).
#[derive(Clone, Debug, PartialEq)]
pub struct Prompt {
    /// Verb, e.g. "Possess".
    pub verb: String,
    /// What it acts on, e.g. "Abandoned forklift".
    pub target: String,
    /// Button label, e.g. "F" or "Y".
    pub button: String,
    /// Hold progress 0..1.
    pub progress: f32,
    /// Seconds of cooldown left (0 = available).
    pub cooldown: f32,
    /// Cooldown left as a fraction of the whole (1 just used, 0 ready): the
    /// key ring drains with it.
    pub cooldown_frac: f32,
}

/// Everything the HUD shows this frame.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct HudState {
    /// Speed, km/h.
    pub speed_kmh: f32,
    /// Gear: −1 reverse, 0 neutral, 1.. forward.
    pub gear: i8,
    /// Engine speed and redline, rpm.
    pub rpm: f32,
    /// Redline, rpm.
    pub rpm_max: f32,
    /// Power-cell charge 0..1.
    pub charge: f32,
    /// Engine heat 0..1.
    pub heat: f32,
    /// The cell is empty and power is capped.
    pub limp: bool,
    /// Heading, radians: 0 faces −Z (north), positive turns right.
    pub heading: f32,
    /// Radar contacts.
    pub blips: Vec<Blip>,
    /// Radar range, m.
    pub radar_range: f32,
    /// Mission name and current step.
    pub objective: Option<(String, String)>,
    /// Waypoint bearing (radians, world, same convention as heading) and
    /// distance (m).
    pub waypoint: Option<(f32, f32)>,
    /// Vehicle integrity 0..1.
    pub integrity: f32,
    /// Shield 0..1.
    pub shield: f32,
    /// Per-part health, for the segmented bar.
    pub parts: Vec<PartBar>,
    /// Health by glb part node, for the damage silhouette (the client
    /// paints it into the `vehicle.damage` image).
    pub part_nodes: Vec<(String, f32)>,
    /// Recent damage 0..1: shows the part silhouette while above 0.
    pub damage_flash: f32,
    /// Super charge 0..1.
    pub super_charge: f32,
    /// The three abilities: Pulse, Surge, Possession.
    pub abilities: [AbilitySlot; 3],
    /// The current vehicle's weapon mounts, in mount order: weapons belong to
    /// the vehicle, so most have one or two and construction vehicles none.
    pub weapons: Vec<WeaponSlot>,
    /// Selected weapon.
    pub active_weapon: usize,
    /// Boss or elite.
    pub boss: Option<BossBar>,
    /// Hit numbers.
    pub hits: Vec<HitNumber>,
    /// Kill feed and event log, newest last.
    pub feed: Vec<Line>,
    /// Pickup toasts, newest last.
    pub toasts: Vec<Line>,
    /// Interaction prompt.
    pub prompt: Option<Prompt>,
    /// Scavenge progress 0..1 while scavenging.
    pub scavenge: Option<f32>,
}

/// Looks up an icon texture by id.
pub type Icons<'a> = &'a dyn Fn(&str) -> Option<TextureId>;

/// Draws an icon, or a theme glyph when there is no texture yet.
pub(crate) fn icon(p: &Painter, t: &Theme, icons: Icons<'_>, id: &str, r: Rect, tint: Color32) {
    if let Some(tex) = icons(id) {
        p.image(
            tex,
            r,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            tint,
        );
        return;
    }
    // Placeholder glyph: a chamfered outline with the id's initial.
    let inner = r.shrink(r.width() * 0.18);
    p.add(egui::Shape::closed_line(
        t.chamfer_points(inner, inner.width() * 0.25),
        Stroke::new(t.px(1.5), Theme::fade(tint, 0.8)),
    ));
    let letter = id
        .rsplit('.')
        .next()
        .and_then(|s| s.chars().next())
        .unwrap_or('?');
    t.text(
        p,
        r.center(),
        Align2::CENTER_CENTER,
        letter.to_ascii_uppercase(),
        egui::FontId::new(
            inner.height() * 0.55,
            egui::FontFamily::Name("semibold".into()),
        ),
        tint,
    );
}

/// A weapon mount's HUD label from its anchor and part id: the anchor's
/// name (`ANCHOR_mount_bed` → `BED`) and the mount size the part id names
/// (`L`, `M` or `H`), e.g. `BED H`, or `TURRET` when the id names no size.
pub fn mount_label(anchor: &str, part_id: &str) -> String {
    let name = anchor
        .trim_start_matches("ANCHOR_")
        .trim_start_matches("mount_")
        .replace('_', " ")
        .to_uppercase();
    let size = ["light", "medium", "heavy"]
        .iter()
        .find(|w| part_id.contains(*w))
        .map(|w| w[..1].to_uppercase());
    match size {
        Some(s) => format!("{name} {s}"),
        None => name,
    }
}

/// The active weapon slot after this frame's input, among `n` mounts:
/// Weapon 1, 2 and 3 pick a slot that exists; next and previous (the wheel,
/// a tap of gamepad Y) cycle through the slots there are.
pub fn cycle_weapon(active: usize, n: usize, a: &crate::input::ActionState) -> usize {
    use crate::settings::Action;
    if n == 0 {
        return 0;
    }
    let active = active.min(n - 1);
    for (i, x) in [Action::Weapon1, Action::Weapon2, Action::Weapon3]
        .iter()
        .enumerate()
    {
        if a.pressed.contains(x) && i < n {
            return i;
        }
    }
    if a.tapped.contains(&Action::WeaponNext) {
        return (active + 1) % n;
    }
    if a.tapped.contains(&Action::WeaponPrev) {
        return (active + n - 1) % n;
    }
    active
}

/// Draws the HUD over the whole screen.
pub fn draw(ctx: &egui::Context, s: &HudState, t: &Theme, icons: Icons<'_>) {
    let p = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::unique("fate-hud"),
    ));
    let screen = ctx.content_rect();
    let m = t.px(t.file.margin);
    radar(
        &p,
        t,
        s,
        pos2(
            screen.left() + m + t.px(92.0),
            screen.top() + m + t.px(92.0),
        ),
    );
    compass(&p, t, s, screen);
    if let Some(b) = &s.boss {
        boss(&p, t, b, screen);
    }
    crosshair(&p, t, s, screen);
    let cluster_top = cluster(&p, t, s, icons, screen);
    feed(&p, t, s, pos2(screen.left() + m, cluster_top - t.px(12.0)));
    health(&p, t, s, screen);
    readouts(&p, t, s, screen);
    if let Some(tex) = icons("vehicle.damage") {
        silhouette(&p, t, screen, tex);
    }
    if let Some(pr) = &s.prompt {
        prompt(&p, t, pr, screen);
    }
    if let Some(f) = s.scavenge {
        let c = pos2(screen.center().x, screen.center().y + t.px(70.0));
        t.ring(&p, c, t.px(22.0), 1.0, t.px(3.0), Theme::fade(t.text, 0.2));
        t.ring(&p, c, t.px(22.0), f, t.px(3.0), t.cyan);
        t.label(
            &p,
            pos2(c.x - t.px(40.0), c.y + t.px(30.0)),
            "Scavenging",
            t.dim,
        );
    }
    toasts(&p, t, s, screen);
}

fn radar(p: &Painter, t: &Theme, s: &HudState, c: Pos2) {
    let r = t.px(84.0);
    p.circle_filled(c, r, t.panel);
    p.circle_stroke(c, r, Stroke::new(t.px(1.0), t.rule));
    for k in 1..3 {
        p.circle_stroke(
            c,
            r * k as f32 / 3.0,
            Stroke::new(t.px(1.0), Theme::fade(t.rule, 0.35)),
        );
    }
    // The radar is heading-up: world points rotate by −heading.
    let (sn, cs) = (-s.heading).sin_cos();
    let to_screen = |dx: f32, dz: f32| {
        let (x, y) = (dx * cs - dz * sn, dx * sn + dz * cs);
        let k = r / s.radar_range.max(1.0);
        let v = vec2(x * k, y * k);
        let len = v.length();
        c + if len > r * 0.92 {
            v * (r * 0.92 / len)
        } else {
            v
        }
    };
    // North marker on the rim.
    let n = to_screen(0.0, -s.radar_range * 1.2);
    t.text(p, n, Align2::CENTER_CENTER, "N", t.label_font(), t.dim);
    for b in &s.blips {
        let q = to_screen(b.dx, b.dz);
        match b.kind {
            BlipKind::Objective => {
                p.add(egui::Shape::convex_polygon(
                    vec![
                        q + vec2(0.0, -t.px(6.0)),
                        q + vec2(t.px(6.0), 0.0),
                        q + vec2(0.0, t.px(6.0)),
                        q + vec2(-t.px(6.0), 0.0),
                    ],
                    t.cyan,
                    Stroke::NONE,
                ));
            }
            BlipKind::Waypoint => {
                p.circle_stroke(q, t.px(5.0), Stroke::new(t.px(1.5), t.cyan));
            }
            BlipKind::Ally => {
                p.circle_filled(q, t.px(3.5), t.cyan);
            }
            BlipKind::Enemy => {
                p.circle_filled(q, t.px(3.5), t.danger);
            }
            BlipKind::Salvage => {
                p.rect_filled(
                    Rect::from_center_size(q, vec2(t.px(5.0), t.px(5.0))),
                    0.0,
                    t.heat,
                );
            }
        }
    }
    // The player: a chevron pointing up.
    let w = t.px(6.0);
    p.add(egui::Shape::convex_polygon(
        vec![
            c + vec2(0.0, -w * 1.4),
            c + vec2(w, w),
            c + vec2(0.0, w * 0.4),
            c + vec2(-w, w),
        ],
        t.text,
        Stroke::NONE,
    ));
    if let Some((mission, step)) = &s.objective {
        let x = c.x - r;
        let y = c.y + r + t.px(14.0);
        t.label(p, pos2(x, y), mission, t.dim);
        t.text(
            p,
            pos2(x, y + t.px(18.0)),
            Align2::LEFT_TOP,
            step,
            t.body(),
            t.text,
        );
        p.line_segment(
            [pos2(x - t.px(8.0), y), pos2(x - t.px(8.0), y + t.px(38.0))],
            Stroke::new(t.px(2.0), t.cyan),
        );
    }
}

fn compass(p: &Painter, t: &Theme, s: &HudState, screen: Rect) {
    let w = t.px(420.0);
    let top = screen.top() + t.px(t.file.margin);
    let cx = screen.center().x;
    let span = std::f32::consts::PI * 0.6;
    let x_of = |bearing: f32| {
        let d = (bearing - s.heading + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        (d.abs() <= span * 0.5).then(|| cx + d / span * w)
    };
    p.line_segment(
        [
            pos2(cx - w * 0.5, top + t.px(18.0)),
            pos2(cx + w * 0.5, top + t.px(18.0)),
        ],
        Stroke::new(t.px(1.0), t.rule),
    );
    for (i, name) in ["N", "NE", "E", "SE", "S", "SW", "W", "NW"]
        .iter()
        .enumerate()
    {
        if let Some(x) = x_of(i as f32 * std::f32::consts::FRAC_PI_4) {
            let major = i % 2 == 0;
            t.text(
                p,
                pos2(x, top + t.px(6.0)),
                Align2::CENTER_CENTER,
                *name,
                if major { t.label_font() } else { t.small() },
                if major { t.text } else { t.dim },
            );
            p.line_segment(
                [pos2(x, top + t.px(14.0)), pos2(x, top + t.px(22.0))],
                Stroke::new(t.px(1.0), t.dim),
            );
        }
    }
    p.line_segment(
        [pos2(cx, top + t.px(14.0)), pos2(cx, top + t.px(26.0))],
        Stroke::new(t.px(2.0), t.text),
    );
    if let Some((bearing, dist)) = s.waypoint {
        let x = x_of(bearing).unwrap_or(if (bearing - s.heading).sin() > 0.0 {
            cx + w * 0.5
        } else {
            cx - w * 0.5
        });
        let y = top + t.px(30.0);
        p.add(egui::Shape::convex_polygon(
            vec![
                pos2(x, y + t.px(8.0)),
                pos2(x - t.px(6.0), y),
                pos2(x + t.px(6.0), y),
            ],
            t.cyan,
            Stroke::NONE,
        ));
        t.text(
            p,
            pos2(x, y + t.px(18.0)),
            Align2::CENTER_CENTER,
            format!("{dist:.0} m"),
            t.small(),
            t.cyan,
        );
    }
}

fn boss(p: &Painter, t: &Theme, b: &BossBar, screen: Rect) {
    let w = t.px(if b.elite { 360.0 } else { 640.0 });
    let top = screen.top() + t.px(t.file.margin + 64.0);
    let r = Rect::from_min_size(
        pos2(screen.center().x - w * 0.5, top + t.px(20.0)),
        vec2(w, t.px(if b.elite { 6.0 } else { 9.0 })),
    );
    let colour = if b.elite { t.heat } else { t.danger };
    t.label(p, pos2(r.left(), top), &b.name, t.text);
    t.bar(p, r, b.frac, colour);
    for k in 1..b.segments.max(1) {
        let x = r.left() + r.width() * k as f32 / b.segments as f32;
        p.line_segment(
            [pos2(x, r.top()), pos2(x, r.bottom())],
            Stroke::new(t.px(2.0), t.panel),
        );
    }
}

fn crosshair(p: &Painter, t: &Theme, s: &HudState, screen: Rect) {
    let c = screen.center();
    let g = t.px(7.0);
    let l = t.px(6.0);
    let st = Stroke::new(t.px(1.5), Theme::fade(t.text, 0.85));
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0)] {
        let a = c + vec2(dx * g, dy * g);
        p.line_segment([a, a + vec2(dx * l, dy * l)], st);
    }
    p.circle_filled(c, t.px(1.5), t.text);
    for h in &s.hits {
        let k = (1.0 - h.age / 0.9).clamp(0.0, 1.0);
        if k <= 0.0 {
            continue;
        }
        let at = pos2(
            screen.left() + h.at.0 * screen.width(),
            screen.top() + h.at.1 * screen.height() - h.age * t.px(40.0),
        );
        let colour = if h.crit { t.heat } else { t.text };
        let font = if h.crit { t.title() } else { t.label_font() };
        t.text(
            p,
            at,
            Align2::CENTER_CENTER,
            h.value.to_string(),
            font,
            Theme::fade(colour, k),
        );
    }
}

/// Returns the cluster's top edge.
fn cluster(p: &Painter, t: &Theme, s: &HudState, icons: Icons<'_>, screen: Rect) -> f32 {
    let m = t.px(t.file.margin);
    let left = screen.left() + m;
    let bottom = screen.bottom() - m;
    // Weapons: one card per mount the vehicle has. The active one is large;
    // the others sit side by side below it. No mounts, no cards.
    let slot_w = t.px(300.0);
    let n = s.weapons.len();
    let active = s.active_weapon.min(n.saturating_sub(1));
    let others: Vec<usize> = (0..n).filter(|&i| i != active).collect();
    let lower = if others.is_empty() { 0.0 } else { t.px(60.0) };
    let big = Rect::from_min_size(
        pos2(left, bottom - lower - t.px(64.0)),
        vec2(slot_w, t.px(64.0)),
    );
    let small_w = if others.is_empty() {
        0.0
    } else {
        (slot_w - t.px(8.0) * (others.len() as f32 - 1.0)) / others.len() as f32
    };
    let mut cards: Vec<(usize, Rect)> = Vec::new();
    if n > 0 {
        cards.push((active, big));
    }
    for (k, &i) in others.iter().enumerate() {
        cards.push((
            i,
            Rect::from_min_size(
                pos2(left + k as f32 * (small_w + t.px(8.0)), bottom - t.px(52.0)),
                vec2(small_w, t.px(52.0)),
            ),
        ));
    }
    for (i, r) in cards {
        let wpn = &s.weapons[i];
        let is_active = i == active;
        t.panel(p, r);
        if is_active {
            p.line_segment(
                [r.left_top(), r.left_bottom()],
                Stroke::new(t.px(3.0), t.cyan),
            );
        }
        // The mount label, top-left, and the key that selects it.
        t.label(
            p,
            r.min + vec2(t.px(8.0), t.px(4.0)),
            &format!("{}  {}", i + 1, wpn.mount),
            if is_active { t.cyan } else { t.dim },
        );
        if wpn.icon.is_empty() {
            t.text(
                p,
                pos2(r.left() + t.px(10.0), r.bottom() - t.px(8.0)),
                Align2::LEFT_BOTTOM,
                "Empty mount",
                t.small(),
                t.dim,
            );
            continue;
        }
        let rarity = t.rarity(&wpn.rarity);
        p.line_segment(
            [
                pos2(r.left() + t.px(6.0), r.bottom() - t.px(1.5)),
                pos2(r.right() - t.px(6.0), r.bottom() - t.px(1.5)),
            ],
            Stroke::new(t.px(2.0), rarity),
        );
        let ih = r.height() - t.px(24.0);
        let ir = Rect::from_min_size(r.min + vec2(t.px(10.0), t.px(18.0)), vec2(ih * 2.0, ih));
        icon(
            p,
            t,
            icons,
            &wpn.icon,
            ir,
            if is_active { t.text } else { t.dim },
        );
        if is_active {
            t.text(
                p,
                pos2(r.right() - t.px(84.0), r.center().y + t.px(4.0)),
                Align2::RIGHT_CENTER,
                wpn.mag.to_string(),
                t.display(),
                t.text,
            );
            t.text(
                p,
                pos2(r.right() - t.px(12.0), r.center().y + t.px(12.0)),
                Align2::RIGHT_CENTER,
                wpn.reserve.to_string(),
                t.body(),
                t.dim,
            );
        } else {
            t.text(
                p,
                pos2(r.right() - t.px(10.0), r.center().y + t.px(6.0)),
                Align2::RIGHT_CENTER,
                wpn.reserve.to_string(),
                t.body(),
                t.dim,
            );
        }
    }
    let primary = if n > 0 {
        big
    } else {
        Rect::from_min_size(pos2(left, bottom), vec2(slot_w, 0.0))
    };
    // Super and abilities above the weapons.
    let row = primary.top() - t.px(16.0);
    let sr = t.px(34.0);
    let sc = pos2(left + sr, row - sr);
    let hex = Theme::hex_points(sc, sr * 0.82);
    p.add(egui::Shape::convex_polygon(
        hex.clone(),
        t.panel,
        Stroke::new(t.px(1.0), t.rule),
    ));
    t.ring(p, sc, sr, 1.0, t.px(3.0), Theme::fade(t.text, 0.15));
    t.ring(
        p,
        sc,
        sr,
        s.super_charge,
        t.px(3.0),
        if s.super_charge >= 1.0 {
            t.cyan
        } else {
            t.violet
        },
    );
    let ready = s.super_charge >= 1.0;
    icon(
        p,
        t,
        icons,
        "super.resonance_overload",
        Rect::from_center_size(sc, vec2(sr, sr)),
        if ready { t.cyan } else { t.dim },
    );
    for (i, a) in s.abilities.iter().enumerate() {
        let ar = t.px(22.0);
        let ac = pos2(
            sc.x + sr + t.px(18.0) + ar + i as f32 * (ar * 2.0 + t.px(10.0)),
            row - ar,
        );
        let pts = Theme::hex_points(ac, ar);
        p.add(egui::Shape::convex_polygon(
            pts.clone(),
            t.panel,
            Stroke::new(t.px(1.0), t.rule),
        ));
        // Cooldown fill rises from the bottom.
        let fill = Rect::from_min_max(
            pos2(ac.x - ar, ac.y + ar - 2.0 * ar * a.charge),
            pos2(ac.x + ar, ac.y + ar),
        );
        p.with_clip_rect(fill).add(egui::Shape::convex_polygon(
            pts,
            Theme::fade(if a.charge >= 1.0 { t.cyan } else { t.violet }, 0.35),
            Stroke::NONE,
        ));
        icon(
            p,
            t,
            icons,
            &a.icon,
            Rect::from_center_size(ac, vec2(ar * 1.1, ar * 1.1)),
            if a.charge >= 1.0 { t.text } else { t.dim },
        );
    }
    row - sr * 2.0
}

fn feed(p: &Painter, t: &Theme, s: &HudState, bottom_left: Pos2) {
    let mut y = bottom_left.y;
    for l in s.feed.iter().rev().take(5) {
        let k = (1.0 - (l.age - 4.0) / 1.0).clamp(0.0, 1.0);
        y -= t.px(20.0);
        t.text(
            p,
            pos2(bottom_left.x, y),
            Align2::LEFT_TOP,
            &l.text,
            t.small(),
            Theme::fade(t.text, k),
        );
    }
}

fn health(p: &Painter, t: &Theme, s: &HudState, screen: Rect) {
    let w = t.px(460.0);
    let m = t.px(t.file.margin);
    let x = screen.center().x - w * 0.5;
    let y = screen.bottom() - m - t.px(10.0);
    // Shield above integrity.
    t.bar(
        p,
        Rect::from_min_size(pos2(x, y - t.px(10.0)), vec2(w, t.px(4.0))),
        s.shield,
        t.cyan,
    );
    // Integrity, one segment per part, each filled by that part's health.
    let n = s.parts.len().max(1);
    let gap = t.px(3.0);
    let seg = (w - gap * (n as f32 - 1.0)) / n as f32;
    for (i, part) in s.parts.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x + i as f32 * (seg + gap), y), vec2(seg, t.px(8.0)));
        let colour = if part.frac <= 0.0 {
            Theme::fade(t.danger, 0.5)
        } else if part.frac < 0.35 {
            t.danger
        } else if part.frac < 0.7 {
            t.heat
        } else {
            t.text
        };
        t.bar(p, r, part.frac.max(0.04), colour);
    }
    if s.parts.is_empty() {
        t.bar(
            p,
            Rect::from_min_size(pos2(x, y), vec2(w, t.px(8.0))),
            s.integrity,
            t.text,
        );
    }
    t.label(p, pos2(x, y - t.px(30.0)), "Integrity", t.dim);
    t.text(
        p,
        pos2(x + w, y - t.px(24.0)),
        Align2::RIGHT_CENTER,
        format!("{:.0}%", s.integrity * 100.0),
        t.small(),
        t.text,
    );
    // The damage silhouette: a list of damaged parts while hit.
    if s.damage_flash > 0.0 {
        let k = s.damage_flash.clamp(0.0, 1.0);
        let damaged: Vec<&PartBar> = s.parts.iter().filter(|b| b.frac < 0.7).collect();
        let r = Rect::from_min_size(
            pos2(x + w + t.px(16.0), y - t.px(84.0)),
            vec2(
                t.px(180.0),
                t.px(20.0) + damaged.len().min(4) as f32 * t.px(18.0),
            ),
        );
        t.panel(p, r);
        t.label(
            p,
            r.min + vec2(t.px(8.0), t.px(4.0)),
            "Damage",
            Theme::fade(t.heat, k),
        );
        for (i, b) in damaged.iter().take(4).enumerate() {
            t.text(
                p,
                r.min + vec2(t.px(8.0), t.px(22.0) + i as f32 * t.px(18.0)),
                Align2::LEFT_TOP,
                format!("{}  {:.0}%", b.name, b.frac * 100.0),
                t.small(),
                Theme::fade(if b.frac < 0.35 { t.danger } else { t.heat }, k),
            );
        }
    }
}

/// The damage silhouette beside the readouts: the vehicle from above, each
/// part tinted by health (see `silhouette.rs`).
fn silhouette(p: &Painter, t: &Theme, screen: Rect, tex: egui::TextureId) {
    let m = t.px(t.file.margin);
    let h = t.px(140.0);
    let w = t.px(84.0);
    let r = Rect::from_min_size(
        pos2(
            screen.right() - m - t.px(300.0) - t.px(10.0) - w,
            screen.bottom() - m - h,
        ),
        vec2(w, h),
    );
    t.panel(p, r);
    let inner = r.shrink(t.px(8.0));
    // The image is 1:2; fit it in the panel.
    let ih = inner.height();
    let iw = (ih * 0.5).min(inner.width());
    let img = Rect::from_center_size(inner.center(), vec2(iw, iw * 2.0));
    p.image(
        tex,
        img,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

fn readouts(p: &Painter, t: &Theme, s: &HudState, screen: Rect) {
    let m = t.px(t.file.margin);
    let w = t.px(300.0);
    let h = t.px(140.0);
    let r = Rect::from_min_size(
        pos2(screen.right() - m - w, screen.bottom() - m - h),
        vec2(w, h),
    );
    t.panel(p, r);
    let pad = t.px(12.0);
    // Speed, big, with unit.
    t.text(
        p,
        pos2(r.left() + pad, r.top() + pad),
        Align2::LEFT_TOP,
        format!("{:.0}", s.speed_kmh.abs()),
        t.display(),
        t.text,
    );
    let num = p.layout_no_wrap(format!("{:.0}", s.speed_kmh.abs()), t.display(), t.text);
    t.label(
        p,
        pos2(
            r.left() + pad + num.size().x + t.px(8.0),
            r.top() + pad + num.size().y - t.px(24.0),
        ),
        "km/h",
        t.dim,
    );
    // Gear in a chamfered box.
    let gr = Rect::from_min_size(
        pos2(r.right() - pad - t.px(54.0), r.top() + pad),
        vec2(t.px(54.0), t.px(54.0)),
    );
    p.add(egui::Shape::closed_line(
        t.chamfer_points(gr, t.px(8.0)),
        Stroke::new(t.px(1.5), t.cyan),
    ));
    let gear = match s.gear {
        g if g < 0 => "R".to_string(),
        0 => "N".to_string(),
        g => g.to_string(),
    };
    t.text(
        p,
        gr.center(),
        Align2::CENTER_CENTER,
        gear,
        t.title(),
        t.text,
    );
    // rpm, charge and heat bars.
    let rows = [
        (
            "RPM",
            s.rpm / s.rpm_max.max(1.0),
            if s.rpm > s.rpm_max * 0.92 {
                t.danger
            } else {
                t.text
            },
        ),
        (
            if s.limp { "CELL EMPTY" } else { "CHARGE" },
            s.charge,
            if s.limp { t.danger } else { t.cyan },
        ),
        ("HEAT", s.heat, if s.heat > 0.8 { t.danger } else { t.heat }),
    ];
    for (i, (name, frac, colour)) in rows.into_iter().enumerate() {
        let y = r.top() + t.px(86.0) + i as f32 * t.px(17.0);
        t.text(
            p,
            pos2(r.left() + pad, y),
            Align2::LEFT_CENTER,
            name,
            t.small(),
            t.dim,
        );
        t.bar(
            p,
            Rect::from_min_size(
                pos2(r.left() + t.px(96.0), y - t.px(2.5)),
                vec2(w - t.px(96.0) - pad, t.px(5.0)),
            ),
            frac,
            colour,
        );
    }
}

fn prompt(p: &Painter, t: &Theme, pr: &Prompt, screen: Rect) {
    let c = pos2(
        screen.center().x,
        screen.bottom() - t.px(t.file.margin + 140.0),
    );
    let w = t.px(300.0);
    let r = Rect::from_center_size(c, vec2(w, t.px(46.0)));
    t.panel(p, r);
    let kc = pos2(r.left() + t.px(26.0), r.center().y);
    t.ring(p, kc, t.px(15.0), 1.0, t.px(2.0), Theme::fade(t.text, 0.2));
    if pr.cooldown > 0.0 {
        // Cooling down: the ring drains in heat orange.
        t.ring(p, kc, t.px(15.0), pr.cooldown_frac, t.px(2.5), t.heat);
    } else {
        t.ring(p, kc, t.px(15.0), pr.progress, t.px(2.5), t.cyan);
    }
    t.text(
        p,
        kc,
        Align2::CENTER_CENTER,
        &pr.button,
        t.label_font(),
        t.text,
    );
    let verb = if pr.cooldown > 0.0 {
        format!("{} in {:.0} s", pr.verb, pr.cooldown)
    } else {
        format!("Hold  {}", pr.verb)
    };
    t.label(
        p,
        pos2(kc.x + t.px(26.0), r.top() + t.px(7.0)),
        &verb,
        if pr.cooldown > 0.0 { t.dim } else { t.cyan },
    );
    t.text(
        p,
        pos2(kc.x + t.px(26.0), r.top() + t.px(26.0)),
        Align2::LEFT_TOP,
        &pr.target,
        t.small(),
        t.text,
    );
}

fn toasts(p: &Painter, t: &Theme, s: &HudState, screen: Rect) {
    let m = t.px(t.file.margin);
    let mut y = screen.center().y - t.px(60.0);
    for l in s.toasts.iter().rev().take(4) {
        let k = (1.0 - (l.age - 2.5) / 0.6).clamp(0.0, 1.0) * (l.age / 0.15).min(1.0);
        let r = Rect::from_min_size(
            pos2(screen.right() - m - t.px(260.0) + (1.0 - k) * t.px(30.0), y),
            vec2(t.px(260.0), t.px(30.0)),
        );
        let painter = p.clone().with_layer_id(p.layer_id());
        painter.rect_filled(r, 0.0, Theme::fade(t.panel, k));
        painter.line_segment(
            [r.left_top(), r.left_bottom()],
            Stroke::new(t.px(2.0), Theme::fade(t.heat, k)),
        );
        t.text(
            &painter,
            pos2(r.left() + t.px(12.0), r.center().y),
            Align2::LEFT_CENTER,
            &l.text,
            t.body(),
            Theme::fade(t.text, k),
        );
        y += t.px(36.0);
    }
}

/// A HUD full of representative values, for screenshots and the docs.
pub fn demo_state(t: f32) -> HudState {
    let wobble = (t * 1.7).sin() * 0.5 + 0.5;
    HudState {
        speed_kmh: 62.0 + wobble * 8.0,
        gear: 3,
        rpm: 3900.0 + wobble * 900.0,
        rpm_max: 6200.0,
        charge: 0.68,
        heat: 0.41,
        limp: false,
        heading: 0.35,
        blips: vec![
            Blip {
                dx: 40.0,
                dz: -70.0,
                kind: BlipKind::Objective,
            },
            Blip {
                dx: -55.0,
                dz: -20.0,
                kind: BlipKind::Enemy,
            },
            Blip {
                dx: -60.0,
                dz: -32.0,
                kind: BlipKind::Enemy,
            },
            Blip {
                dx: 18.0,
                dz: 25.0,
                kind: BlipKind::Ally,
            },
            Blip {
                dx: 70.0,
                dz: 10.0,
                kind: BlipKind::Salvage,
            },
        ],
        radar_range: 120.0,
        objective: Some(("First Host".into(), "Find tyres at the gas station".into())),
        waypoint: Some((0.9, 184.0)),
        integrity: 0.74,
        shield: 0.55,
        parts: [
            "Frame", "Engine", "Cell", "Hood", "Doors", "Bed", "FL", "FR", "RL", "RR",
        ]
        .iter()
        .zip([0.92, 0.48, 1.0, 0.3, 0.8, 1.0, 0.95, 0.0, 1.0, 0.86])
        .map(|(n, f)| PartBar {
            name: (*n).into(),
            frac: f,
        })
        .collect(),
        part_nodes: [
            ("panel_hood", 0.3),
            ("panel_fender_fr", 0.0),
            ("panel_door_l", 0.8),
            ("frame", 0.92),
            ("wheel_rr", 0.86),
            ("wheel_fr", 0.0),
            ("panel_roof", 0.65),
        ]
        .iter()
        .map(|(n, f)| ((*n).to_string(), *f))
        .collect(),
        damage_flash: 0.8,
        super_charge: 0.72,
        abilities: [
            AbilitySlot {
                icon: "ability.pulse".into(),
                name: "Pulse".into(),
                charge: 1.0,
            },
            AbilitySlot {
                icon: "ability.surge".into(),
                name: "Surge".into(),
                charge: 0.45,
            },
            AbilitySlot {
                icon: "ability.possession".into(),
                name: "Possession".into(),
                charge: 1.0,
            },
        ],
        weapons: vec![
            WeaponSlot {
                mount: "HOOD L".into(),
                icon: "weapon.mg_light".into(),
                name: "Light MG".into(),
                mag: 42,
                reserve: 380,
                rarity: "Uncommon".into(),
            },
            WeaponSlot {
                mount: "BED H".into(),
                icon: "weapon.rocket_pod".into(),
                name: "Rocket pod".into(),
                mag: 4,
                reserve: 8,
                rarity: "Legendary".into(),
            },
        ],
        active_weapon: 0,
        boss: Some(BossBar {
            name: "Hollow Excavator".into(),
            frac: 0.62,
            segments: 4,
            elite: false,
        }),
        hits: vec![
            HitNumber {
                at: (0.53, 0.46),
                value: 48,
                crit: false,
                age: 0.2,
            },
            HitNumber {
                at: (0.55, 0.43),
                value: 131,
                crit: true,
                age: 0.35,
            },
        ],
        feed: vec![
            Line {
                text: "Scavenged: 12 scrap steel".into(),
                age: 3.0,
            },
            Line {
                text: "Drone destroyed".into(),
                age: 1.4,
            },
            Line {
                text: "Fender (FR) broke off".into(),
                age: 0.6,
            },
        ],
        toasts: vec![
            Line {
                text: "+ 3 rubber".into(),
                age: 0.8,
            },
            Line {
                text: "+ Copper wire".into(),
                age: 0.3,
            },
        ],
        prompt: Some(Prompt {
            verb: "Possess".into(),
            target: "Abandoned forklift".into(),
            button: "F".into(),
            progress: 0.6,
            cooldown: 0.0,
            cooldown_frac: 0.0,
        }),
        scavenge: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_are_labelled_and_only_existing_slots_cycle() {
        assert_eq!(mount_label("ANCHOR_mount_bed", "mount.heavy_bed"), "BED H");
        assert_eq!(
            mount_label("ANCHOR_turret", "armoured_car.turret"),
            "TURRET"
        );
        let press = |x: crate::settings::Action| {
            let mut a = crate::input::ActionState::default();
            a.pressed.insert(x);
            a
        };
        let tap = |x: crate::settings::Action| {
            let mut a = crate::input::ActionState::default();
            a.tapped.insert(x);
            a
        };
        use crate::settings::Action;
        // Two mounts: 3 does nothing, next wraps, 2 picks the second.
        assert_eq!(cycle_weapon(0, 2, &press(Action::Weapon3)), 0);
        assert_eq!(cycle_weapon(0, 2, &press(Action::Weapon2)), 1);
        assert_eq!(cycle_weapon(1, 2, &tap(Action::WeaponNext)), 0);
        assert_eq!(cycle_weapon(0, 2, &tap(Action::WeaponPrev)), 1);
        // One mount stays put; none is always 0.
        assert_eq!(cycle_weapon(0, 1, &tap(Action::WeaponNext)), 0);
        assert_eq!(cycle_weapon(2, 0, &press(Action::Weapon1)), 0);
    }

    fn run(state: &HudState) -> usize {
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
    fn the_hud_draws_headless_with_and_without_data() {
        assert!(run(&demo_state(0.0)) > 0);
        assert!(run(&HudState::default()) > 0);
    }
}
