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
    /// A map site (FATE-146): the map screen's marker, drawn small.
    Site(crate::map::MarkerKind),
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

/// A weapon slot: one of the current vehicle's weapon mounts (FATE-109).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WeaponSlot {
    /// The mount's label (`HOOD L`, `BED H`, `ROOF M`).
    pub label: String,
    /// Icon id (`weapon.mg_light`, ...); empty for an empty mount.
    pub icon: String,
    /// Display name.
    pub name: String,
    /// Rounds in the magazine.
    pub mag: u32,
    /// Reserve rounds.
    pub reserve: u32,
    /// Rarity tier name.
    pub rarity: String,
    /// Magazine size (FATE-49); 0 for a weapon without one, or none fitted.
    pub capacity: u32,
    /// Heat, 0 to 1 of the gun's capacity.
    pub heat: f32,
    /// How much of the cooling delay is still to wait, 0 to 1 (1 just after
    /// a round; at 0 the gun is shedding heat). The gun cools only when it
    /// is not firing, after the delay (Tiny's heat rule, FATE-49).
    pub cool_wait: f32,
    /// Overheat lock left, 0 to 1 (0: not locked).
    pub lock: f32,
    /// Reload progress, 0 to 1, while reloading.
    pub reload: Option<f32>,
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

/// A world-space nameplate above a locked or recently damaged enemy (FATE-143).
/// Compact, constant screen size regardless of distance, kept apart from the
/// top-centre boss bar.
#[derive(Clone, Debug, PartialEq)]
pub struct EnemyNameplate {
    /// Screen position of the nameplate anchor (above the enemy), 0..1.
    pub at: (f32, f32),
    /// Display name.
    pub name: String,
    /// Health fraction 0..1.
    pub frac: f32,
    /// Threat tier / level badge number.
    pub tier: u8,
    /// Elite marker.
    pub elite: bool,
    /// Opacity 0..1 (fades out after linger or kill).
    pub alpha: f32,
    /// True while playing the empty-and-fade kill animation.
    pub killed: bool,
}

/// An objective cue on the HUD (FATE-158): a marker over the target with
/// its name and distance, or, while it is off-screen, an arrow at the
/// screen's edge pointing to it.
#[derive(Clone, Debug, PartialEq)]
pub struct CueMarker {
    /// Screen position of the marker, 0..1 (on screen), or of the arrow at
    /// the edge (off screen).
    pub at: (f32, f32),
    /// Off-screen: the arrow's direction on screen, radians (0 points
    /// right, positive turns down).
    pub off_screen: Option<f32>,
    /// The target's name.
    pub label: String,
    /// Distance, m.
    pub dist_m: f32,
    /// The player has done its part (inside the ring): the confirm colour.
    pub confirm: bool,
    /// Glyph size, px at 1080p.
    pub size_px: f32,
    /// Opacity, 0..1.
    pub alpha: f32,
    /// One of a group: its text gives way to the texts of single targets and
    /// of nearer ones, stacking up to this many lines above its place.
    pub stack_rows: Option<u8>,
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
    /// Horizontal drift offset (normalised screen units) so rapid-fire
    /// numbers fan out instead of stacking.
    pub drift_x: f32,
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
    /// A press, not a hold: the verb shows without "Hold" (the crane's
    /// magnet, FATE-125).
    pub press: bool,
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
    /// Limp mode: the cell is low, power is capped, abilities are off
    /// (FATE-97).
    pub limp: bool,
    /// The cell is empty: power at its floor.
    pub cell_empty: bool,
    /// Energy left, kWh.
    pub charge_kwh: f32,
    /// Range left at the last minute's draw and speed, km (`None` while
    /// standing).
    pub range_km: Option<f32>,
    /// Charging at a grid point now.
    pub charging: bool,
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
    /// The current vehicle's model (glb path): the client draws its
    /// silhouette.
    pub silhouette_model: Option<String>,
    /// Recent damage 0..1: shows the part silhouette while above 0.
    pub damage_flash: f32,
    /// Super charge 0..1.
    pub super_charge: f32,
    /// The three abilities: Pulse, Surge, Possession.
    pub abilities: [AbilitySlot; 3],
    /// The current vehicle's weapon mounts, in its file's order; only the
    /// mounts it has (FATE-109). The first draws large.
    pub weapons: Vec<WeaponSlot>,
    /// Selected weapon.
    pub active_weapon: usize,
    /// Boss or elite.
    pub boss: Option<BossBar>,
    /// Active weapon reticle and lock/convergence feedback (FATE-143).
    pub reticle: crate::reticle::ReticleState,
    /// World-space nameplates for locked or recently damaged enemies (FATE-143).
    pub nameplates: Vec<EnemyNameplate>,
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
    /// Objective cue markers and edge arrows (FATE-158).
    pub cue_markers: Vec<CueMarker>,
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
        icons,
        pos2(
            screen.left() + m + t.px(92.0),
            screen.top() + m + t.px(92.0),
        ),
    );
    compass(&p, t, s, icons, screen);
    if let Some(b) = &s.boss {
        boss(&p, t, b, icons, screen);
    }
    cue_markers(&p, t, s, screen);
    crosshair(&p, t, s, icons, screen);
    let cluster_top = cluster(&p, t, s, icons, screen);
    feed(&p, t, s, pos2(screen.left() + m, cluster_top - t.px(12.0)));
    health(&p, t, s, icons, screen);
    readouts(&p, t, s, icons, screen);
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
        if let Some(tex) = icons("hud.scavenge") {
            let ic = Rect::from_center_size(c, vec2(t.px(22.0), t.px(22.0)));
            p.image(
                tex,
                ic,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                t.text,
            );
        }
        t.label(
            &p,
            pos2(c.x - t.px(40.0), c.y + t.px(30.0)),
            "Scavenging",
            t.dim,
        );
    }
    toasts(&p, t, s, screen);
}

/// Where a cue marker's text goes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CueText {
    /// Its own place.
    Own,
    /// One line, this many lines above its own place.
    Up(u8),
    /// No room: the glyph alone.
    Hidden,
}

/// The order cue markers claim room for their text: single targets first,
/// then the nearest of a group.
fn cue_order(all: &[CueMarker]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by(|a, b| {
        let key = |i: &usize| (all[*i].stack_rows.is_some(), all[*i].dist_m);
        let (a, b) = (key(a), key(b));
        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    order
}

/// Finds room for one marker's text among `taken` and claims it. `own` are
/// the rects of its text in place, `line` its text as one line in the place
/// of its label, and `row` a line's height.
fn place_cue_text(
    taken: &mut Vec<Rect>,
    own: &[Rect],
    line: Option<Rect>,
    row: f32,
    stack_rows: Option<u8>,
) -> CueText {
    let free = |taken: &[Rect], r: &Rect| !taken.iter().any(|x| x.intersects(*r));
    // A single target always shows its text.
    if stack_rows.is_none() || own.iter().all(|r| free(taken, r)) {
        taken.extend_from_slice(own);
        return CueText::Own;
    }
    if let Some(line) = line {
        for k in 1..=stack_rows.unwrap_or(0) {
            let r = line.translate(vec2(0.0, -row * f32::from(k)));
            if free(taken, &r) {
                taken.push(r);
                return CueText::Up(k);
            }
        }
    }
    CueText::Hidden
}

/// The objective cue markers (FATE-158): on screen, a diamond over the
/// target with its name and distance; off screen, an arrow at the edge
/// pointing to it with the distance. Texts of a group do not overlap.
fn cue_markers(p: &Painter, t: &Theme, s: &HudState, screen: Rect) {
    let order = cue_order(&s.cue_markers);
    let mut taken = Vec::new();
    let mut placed = vec![CueText::Own; s.cue_markers.len()];
    // A text's room, with a gap to the next one along the line.
    let size = |text: &str| {
        p.layout_no_wrap(text.to_owned(), t.small(), Color32::WHITE)
            .size()
            + vec2(t.px(8.0), 0.0)
    };
    let row = size("0").y + t.px(1.0);
    // Where things are: the glyph's centre and half size, and the anchors
    // of the label and the distance.
    let spots = |m: &CueMarker| {
        let c = pos2(
            screen.left() + m.at.0 * screen.width(),
            screen.top() + m.at.1 * screen.height(),
        );
        let r = t.px(m.size_px) * 0.5;
        let (label, dist) = match m.off_screen {
            None => (
                pos2(c.x, c.y - r - t.px(14.0)),
                pos2(c.x, c.y + r * 2.2 + t.px(10.0)),
            ),
            Some(a) => (c, c - vec2(a.cos(), a.sin()) * r * 1.9),
        };
        (c, r, label, dist)
    };
    let metres = |m: &CueMarker| format!("{:.0} m", m.dist_m);
    let one_line = |m: &CueMarker| format!("{} {}", m.label, metres(m));
    for i in &order {
        let m = &s.cue_markers[*i];
        let (_, _, label, dist) = spots(m);
        let far = Rect::from_center_size(dist, size(&metres(m)));
        placed[*i] = if m.off_screen.is_some() {
            place_cue_text(&mut taken, &[far], None, row, m.stack_rows)
        } else {
            place_cue_text(
                &mut taken,
                &[Rect::from_center_size(label, size(&m.label)), far],
                Some(Rect::from_center_size(label, size(&one_line(m)))),
                row,
                m.stack_rows,
            )
        };
    }
    // The nearest on top.
    for i in order.iter().rev() {
        let m = &s.cue_markers[*i];
        let (c, r, label, dist) = spots(m);
        let col = Theme::fade(if m.confirm { t.good } else { t.cyan }, m.alpha);
        let white = Theme::fade(t.text, m.alpha);
        let write = |at: Pos2, text: String, colour: Color32| {
            t.text(p, at, Align2::CENTER_CENTER, text, t.small(), colour);
        };
        match m.off_screen {
            None => {
                // A diamond with a drop line to the target.
                let pts = vec![
                    pos2(c.x, c.y - r),
                    pos2(c.x + r, c.y),
                    pos2(c.x, c.y + r),
                    pos2(c.x - r, c.y),
                ];
                p.add(egui::Shape::convex_polygon(
                    pts.clone(),
                    Theme::fade(t.panel, 0.6 * m.alpha),
                    Stroke::NONE,
                ));
                p.add(egui::Shape::closed_line(pts, Stroke::new(t.px(2.0), col)));
                p.circle_filled(c, r * 0.3, col);
                p.line_segment(
                    [pos2(c.x, c.y + r), pos2(c.x, c.y + r * 2.2)],
                    Stroke::new(t.px(1.5), Theme::fade(col, 0.7)),
                );
                match placed[*i] {
                    CueText::Own => {
                        write(label, m.label.clone(), col);
                        write(dist, metres(m), white);
                    }
                    CueText::Up(k) => {
                        write(label - vec2(0.0, row * f32::from(k)), one_line(m), col);
                    }
                    CueText::Hidden => {}
                }
            }
            Some(a) => {
                // An arrow pointing off the edge, with the distance inside.
                let d = vec2(a.cos(), a.sin());
                let n = vec2(-d.y, d.x);
                let tip = c + d * r * 1.4;
                let pts = vec![tip, c - d * r * 0.6 + n * r, c - d * r * 0.6 - n * r];
                p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
                if placed[*i] == CueText::Own {
                    write(dist, metres(m), white);
                }
            }
        }
    }
}

fn radar(p: &Painter, t: &Theme, s: &HudState, icons: Icons<'_>, c: Pos2) {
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
            // Their glyphs (FATE-112 batch 01), a dot until they load.
            BlipKind::Ally | BlipKind::Enemy => {
                let (id, colour) = if b.kind == BlipKind::Ally {
                    ("hud.ally", t.cyan)
                } else {
                    ("hud.enemy", t.danger)
                };
                match icons(id) {
                    Some(tex) => {
                        p.image(
                            tex,
                            Rect::from_center_size(q, vec2(t.px(11.0), t.px(11.0))),
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            colour,
                        );
                    }
                    None => {
                        p.circle_filled(q, t.px(3.5), colour);
                    }
                }
            }
            BlipKind::Salvage => {
                p.rect_filled(
                    Rect::from_center_size(q, vec2(t.px(5.0), t.px(5.0))),
                    0.0,
                    t.heat,
                );
            }
            BlipKind::Site(kind) => crate::map::marker(p, t, icons, kind, q, t.px(18.0), 0.0),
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
        // On a panel of its own, so it reads over bright sky (playtest
        // finding 14): the mission in cyan, the step larger and semibold.
        let x = c.x - r;
        let y = c.y + r + t.px(16.0);
        let pad = t.px(10.0);
        let step_g = p.layout_no_wrap(step.clone(), t.objective(), t.text);
        let label_h = t.px(t.file.text_label + 5.0);
        let w = step_g.size().x.max(t.px(120.0)) + pad * 2.0 + t.px(6.0);
        let h = label_h + step_g.size().y + pad * 2.0;
        let panel = Rect::from_min_size(pos2(x - pad, y - pad), vec2(w, h));
        t.panel(p, panel);
        p.line_segment(
            [
                pos2(panel.left() + t.px(3.0), panel.top() + pad * 0.6),
                pos2(panel.left() + t.px(3.0), panel.bottom() - pad * 0.6),
            ],
            Stroke::new(t.px(3.0), t.cyan),
        );
        t.label(p, pos2(x + t.px(6.0), y), mission, t.cyan);
        t.text(
            p,
            pos2(x + t.px(6.0), y + label_h),
            Align2::LEFT_TOP,
            step,
            t.objective(),
            t.text,
        );
    }
}

fn compass(p: &Painter, t: &Theme, s: &HudState, icons: Icons<'_>, screen: Rect) {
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
        // The objective's glyph (FATE-112 round 5), else the waypoint's.
        match icons("hud.objective").or_else(|| icons("hud.waypoint")) {
            Some(tex) => {
                let r =
                    Rect::from_center_size(pos2(x, y + t.px(3.0)), vec2(t.px(16.0), t.px(16.0)));
                p.image(
                    tex,
                    r,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    t.cyan,
                );
            }
            None => {
                p.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(x, y + t.px(8.0)),
                        pos2(x - t.px(6.0), y),
                        pos2(x + t.px(6.0), y),
                    ],
                    t.cyan,
                    Stroke::NONE,
                ));
            }
        }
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

fn boss(p: &Painter, t: &Theme, b: &BossBar, icons: Icons<'_>, screen: Rect) {
    let w = t.px(if b.elite { 360.0 } else { 640.0 });
    let top = screen.top() + t.px(t.file.margin + 64.0);
    let r = Rect::from_min_size(
        pos2(screen.center().x - w * 0.5, top + t.px(20.0)),
        vec2(w, t.px(if b.elite { 6.0 } else { 9.0 })),
    );
    let colour = if b.elite { t.heat } else { t.danger };
    // The elite or boss sigil before the name, when it has arrived.
    let sigil = if b.elite { "hud.elite" } else { "hud.boss" };
    let mut name_x = r.left();
    if let Some(tex) = icons(sigil).or_else(|| icons("hud.elite")) {
        let s = t.px(18.0);
        p.image(
            tex,
            Rect::from_min_size(pos2(r.left(), top - t.px(3.0)), vec2(s, s)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            colour,
        );
        name_x += s + t.px(6.0);
    }
    t.label(p, pos2(name_x, top), &b.name, t.text);
    t.bar(p, r, b.frac, colour);
    for k in 1..b.segments.max(1) {
        let x = r.left() + r.width() * k as f32 / b.segments as f32;
        p.line_segment(
            [pos2(x, r.top()), pos2(x, r.bottom())],
            Stroke::new(t.px(2.0), t.panel),
        );
    }
}

fn outlined_text(
    p: &Painter,
    t: &Theme,
    at: Pos2,
    text: &str,
    font: egui::FontId,
    colour: Color32,
) {
    let alpha = colour.a() as f32 / 255.0;
    let outline = Theme::fade(t.panel, 0.92 * alpha);
    let r = t.px(1.3).max(1.1);
    for (dx, dy) in [
        (-r, 0.0),
        (r, 0.0),
        (0.0, -r),
        (0.0, r),
        (-r * 0.75, -r * 0.75),
        (r * 0.75, -r * 0.75),
        (-r * 0.75, r * 0.75),
        (r * 0.75, r * 0.75),
    ] {
        p.text(
            at + vec2(dx, dy),
            Align2::CENTER_CENTER,
            text,
            font.clone(),
            outline,
        );
    }
    p.text(at, Align2::CENTER_CENTER, text, font, colour);
}

fn enemy_nameplate(p: &Painter, t: &Theme, np: &EnemyNameplate, screen: Rect) {
    let a = np.alpha.clamp(0.0, 1.0);
    if a <= 0.01 {
        return;
    }
    let anchor = pos2(
        screen.left() + np.at.0 * screen.width(),
        screen.top() + np.at.1 * screen.height(),
    );
    // Legible minimum sizes at 1080p (and scaled down gracefully):
    // badge ~14-16 px, name >= 12 px, bar >= 3 px tall, with dark backing plate.
    let badge_s = t.px(18.0).max(14.0);
    let name_px = t.px(13.0).max(12.0);
    let bar_w = t.px(128.0).max(112.0);
    let bar_h = t.px(5.0).max(3.5);
    let gap = t.px(6.0).max(4.5);
    let pad_x = t.px(6.0).max(5.0);
    let pad_y = t.px(4.5).max(3.5);
    let inner_w = badge_s + gap + bar_w;
    let inner_h = (name_px + t.px(3.5).max(2.5) + bar_h).max(badge_s);
    let plate_w = inner_w + pad_x * 2.0;
    let plate_h = inner_h + pad_y * 2.0;

    let left = (anchor.x - plate_w * 0.5).clamp(
        screen.left() + t.px(8.0),
        screen.right() - plate_w - t.px(8.0),
    );
    let top = (anchor.y - plate_h - t.px(10.0)).clamp(
        screen.top() + t.px(92.0),
        screen.bottom() - plate_h - t.px(48.0),
    );
    let badge_col = if np.elite { t.heat } else { t.danger };

    // Chamfered dark backing plate behind the entire nameplate for >= 10:1
    // contrast over bright sky, pale ground, and dark terrain.
    let plate_r = Rect::from_min_size(pos2(left, top), vec2(plate_w, plate_h));
    p.add(egui::Shape::convex_polygon(
        t.chamfer_points(plate_r, t.px(4.5).max(3.5)),
        Theme::fade(t.panel, 0.88 * a),
        Stroke::new(t.px(1.0).max(1.0), Theme::fade(badge_col, 0.65 * a)),
    ));

    // Chamfered threat/tier badge on the left (original Fate angular tile).
    let badge_r = Rect::from_min_size(
        pos2(left + pad_x, top + (plate_h - badge_s) * 0.5),
        vec2(badge_s, badge_s),
    );
    p.add(egui::Shape::convex_polygon(
        t.chamfer_points(badge_r, t.px(3.5).max(2.5)),
        Theme::fade(badge_col, 0.22 * a),
        Stroke::new(t.px(1.3).max(1.1), Theme::fade(badge_col, a)),
    ));
    let badge_txt = if np.elite {
        "!".to_string()
    } else {
        np.tier.to_string()
    };
    p.text(
        badge_r.center(),
        Align2::CENTER_CENTER,
        badge_txt,
        egui::FontId::proportional(t.px(11.5).max(10.5)),
        Theme::fade(t.text, a),
    );

    // Enemy name in crisp >= 12 px text next to the badge.
    let text_x = badge_r.right() + gap;
    p.text(
        pos2(text_x, top + pad_y),
        Align2::LEFT_TOP,
        &np.name,
        egui::FontId::proportional(name_px),
        Theme::fade(t.text, a),
    );

    // Danger-red health bar underneath (>= 3 px tall), lost part dimmed.
    let bar_y = top + pad_y + name_px + t.px(3.0).max(2.5);
    let bar_r = Rect::from_min_size(pos2(text_x, bar_y), vec2(bar_w, bar_h));
    p.rect_filled(bar_r, 0.0, Theme::fade(t.dim, 0.28 * a));
    let fill = if np.killed {
        0.0
    } else {
        np.frac.clamp(0.0, 1.0)
    };
    if fill > 0.0 {
        let fill_r = Rect::from_min_size(bar_r.min, vec2(bar_r.width() * fill, bar_r.height()));
        p.rect_filled(fill_r, 0.0, Theme::fade(t.danger, a));
    }
    p.rect_stroke(
        bar_r,
        0.0,
        Stroke::new(t.px(0.9).max(0.8), Theme::fade(t.dim, 0.55 * a)),
        egui::StrokeKind::Inside,
    );
}

fn crosshair(p: &Painter, t: &Theme, s: &HudState, icons: Icons<'_>, screen: Rect) {
    crate::reticle::draw_reticle(p, t, icons, screen, &s.reticle);
    for np in &s.nameplates {
        enemy_nameplate(p, t, np, screen);
    }
    for h in &s.hits {
        let k = (1.0 - h.age / 0.85).clamp(0.0, 1.0);
        if k <= 0.0 {
            continue;
        }
        let drift_y = h.age * t.px(44.0);
        let drift_x = h.drift_x * screen.width() * (0.35 + h.age);
        let at = pos2(
            screen.left() + h.at.0 * screen.width() + drift_x,
            screen.top() + h.at.1 * screen.height() - drift_y,
        );
        let colour = if h.crit { t.heat } else { t.text };
        let font = egui::FontId::proportional(if h.crit {
            t.px(21.0).max(18.0)
        } else {
            t.px(15.0).max(13.5)
        });
        outlined_text(p, t, at, &h.value.to_string(), font, Theme::fade(colour, k));
    }
}

/// Returns the cluster's top edge.
/// A filled weapon slot's live state (FATE-49): the rounds (the first, large
/// slot shows them big), then a heat bar along the bottom. Overheated, the
/// bar turns to the danger colour and drains with the lock; while the gun
/// waits out its cooling delay a thin bar above the heat shrinks to nothing;
/// reloading replaces the rounds with the reload's progress.
#[allow(clippy::too_many_arguments)]
fn weapon_state(
    p: &Painter,
    t: &Theme,
    icons: Icons<'_>,
    wpn: &WeaponSlot,
    r: Rect,
    large: bool,
    active: bool,
) {
    let ink = if active { t.text } else { t.dim };
    let right = r.right() - t.px(if large { 12.0 } else { 10.0 });
    let mid = r.center().y + t.px(if large { 0.0 } else { 4.0 });
    if let Some(prog) = wpn.reload {
        t.text(
            p,
            pos2(right, mid - t.px(4.0)),
            Align2::RIGHT_CENTER,
            "RELOAD",
            t.label_font(),
            t.cyan,
        );
        let bar = Rect::from_min_max(
            pos2(r.center().x, mid + t.px(6.0)),
            pos2(right, mid + t.px(9.0)),
        );
        t.bar(p, bar, prog, t.cyan);
    } else if wpn.lock > 0.0 {
        let label = t.text(
            p,
            pos2(right, mid),
            Align2::RIGHT_CENTER,
            "OVERHEAT",
            t.label_font(),
            t.danger,
        );
        // The overheat lock badge (FATE-112 batch 02), left of the label.
        if let Some(tex) = icons("status.overheat_lock") {
            p.image(
                tex,
                Rect::from_center_size(
                    pos2(label.left() - t.px(10.0), label.center().y),
                    vec2(t.px(14.0), t.px(14.0)),
                ),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                t.danger,
            );
        }
    } else if wpn.capacity > 0 {
        if large {
            t.text(
                p,
                pos2(right - t.px(48.0), mid),
                Align2::RIGHT_CENTER,
                wpn.mag.to_string(),
                t.display(),
                ink,
            );
            t.text(
                p,
                pos2(right, mid + t.px(8.0)),
                Align2::RIGHT_CENTER,
                format!("/ {}", wpn.capacity),
                t.body(),
                t.dim,
            );
        } else {
            t.text(
                p,
                pos2(right, mid),
                Align2::RIGHT_CENTER,
                wpn.mag.to_string(),
                t.body(),
                ink,
            );
        }
    } else if wpn.reserve > 0 {
        // Weapons without a magazine keep the reserve count.
        t.text(
            p,
            pos2(right, mid),
            Align2::RIGHT_CENTER,
            wpn.reserve.to_string(),
            t.body(),
            ink,
        );
    }
    // Heat along the bottom, above the rarity line.
    let x0 = r.left() + t.px(10.0);
    let x1 = r.right() - t.px(10.0);
    let y = r.bottom() - t.px(7.0);
    let heat = Rect::from_min_max(pos2(x0, y - t.px(3.0)), pos2(x1, y));
    if wpn.lock > 0.0 {
        t.bar(p, heat, wpn.lock, t.danger);
    } else {
        t.bar(p, heat, wpn.heat.clamp(0.0, 1.0), t.heat);
        if wpn.heat > 0.0 && wpn.cool_wait > 0.0 {
            let wait = Rect::from_min_max(pos2(x0, y - t.px(6.0)), pos2(x1, y - t.px(4.5)));
            t.bar(
                p,
                wait,
                wpn.cool_wait.clamp(0.0, 1.0),
                Theme::fade(t.text, 0.6),
            );
        }
    }
}

fn cluster(p: &Painter, t: &Theme, s: &HudState, icons: Icons<'_>, screen: Rect) -> f32 {
    let m = t.px(t.file.margin);
    let left = screen.left() + m;
    let bottom = screen.bottom() - m;
    // Weapons: the vehicle's mounts. The first large, the rest side by side
    // below it; a vehicle with no mounts shows none.
    let slot_w = t.px(300.0);
    let n = s.weapons.len();
    let gap = t.px(8.0);
    let mut rects = Vec::with_capacity(n);
    if n == 1 {
        rects.push(Rect::from_min_size(
            pos2(left, bottom - t.px(64.0)),
            vec2(slot_w, t.px(64.0)),
        ));
    } else if n > 1 {
        rects.push(Rect::from_min_size(
            pos2(left, bottom - t.px(124.0)),
            vec2(slot_w, t.px(64.0)),
        ));
        let k = (n - 1) as f32;
        let small_w = (slot_w - gap * (k - 1.0)) / k;
        for j in 0..n - 1 {
            rects.push(Rect::from_min_size(
                pos2(left + j as f32 * (small_w + gap), bottom - t.px(52.0)),
                vec2(small_w, t.px(52.0)),
            ));
        }
    }
    let top = rects.first().map_or(bottom, |r| r.top());
    // The active weapon takes the large slot; the rest follow in mount order.
    let active_i = s.active_weapon.min(n.saturating_sub(1));
    let order: Vec<usize> = std::iter::once(active_i)
        .chain((0..n).filter(|&i| i != active_i))
        .collect();
    for (slot, r) in rects.into_iter().enumerate() {
        let i = order[slot];
        let wpn = &s.weapons[i];
        t.panel(p, r);
        let active = s.active_weapon == i;
        if active {
            p.line_segment(
                [r.left_top(), r.left_bottom()],
                Stroke::new(t.px(3.0), t.cyan),
            );
        }
        let rarity = t.rarity(&wpn.rarity);
        p.line_segment(
            [
                pos2(r.left() + t.px(6.0), r.bottom() - t.px(1.5)),
                pos2(r.right() - t.px(6.0), r.bottom() - t.px(1.5)),
            ],
            Stroke::new(t.px(2.0), rarity),
        );
        let ih = r.height() - t.px(12.0);
        let ir = Rect::from_min_size(r.min + vec2(t.px(10.0), t.px(6.0)), vec2(ih * 2.0, ih));
        if !wpn.icon.is_empty() {
            icon(
                p,
                t,
                icons,
                &wpn.icon,
                ir,
                if active { t.text } else { t.dim },
            );
        }
        t.text(
            p,
            pos2(r.right() - t.px(8.0), r.top() + t.px(4.0)),
            Align2::RIGHT_TOP,
            wpn.label.to_uppercase(),
            t.label_font(),
            t.dim,
        );
        if wpn.icon.is_empty() {
            t.text(
                p,
                pos2(r.right() - t.px(10.0), r.center().y + t.px(6.0)),
                Align2::RIGHT_CENTER,
                "EMPTY",
                t.body(),
                t.dim,
            );
        } else {
            weapon_state(p, t, icons, wpn, r, slot == 0, active);
        }
    }
    // Super and abilities above the weapons.
    let row = top - t.px(16.0);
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

fn health(p: &Painter, t: &Theme, s: &HudState, icons: Icons<'_>, screen: Rect) {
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
        let mut lx = r.left() + t.px(8.0);
        if let Some(tex) = icons("hud.warning") {
            let s = t.px(14.0);
            p.image(
                tex,
                Rect::from_min_size(pos2(lx, r.top() + t.px(4.0)), vec2(s, s)),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Theme::fade(t.heat, k),
            );
            lx += s + t.px(5.0);
        }
        t.label(
            p,
            pos2(lx, r.top() + t.px(4.0)),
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

fn readouts(p: &Painter, t: &Theme, s: &HudState, icons: Icons<'_>, screen: Rect) {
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
    // The cell: energy left and the range at the last minute's draw
    // (FATE-97), under the gear.
    if s.charge_kwh > 0.0 || s.cell_empty {
        let range = s
            .range_km
            .map_or("".to_string(), |km| format!("  ·  {km:.0} km"));
        t.text(
            p,
            pos2(r.right() - pad, r.top() + t.px(74.0)),
            Align2::RIGHT_CENTER,
            format!("{:.1} kWh{range}", s.charge_kwh),
            t.small(),
            if s.limp { t.danger } else { t.dim },
        );
    }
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
            if s.cell_empty {
                "CELL EMPTY"
            } else if s.limp {
                "LIMP MODE"
            } else if s.charging {
                "CHARGING"
            } else {
                "CHARGE"
            },
            s.charge,
            if s.limp {
                t.danger
            } else if s.charging {
                t.good
            } else {
                t.cyan
            },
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
        // The charge and heat rows' glyphs (FATE-112 batch 01), just
        // before their bars.
        let glyph = match i {
            1 => Some("hud.charge"),
            2 => Some("hud.heat"),
            _ => None,
        };
        if let Some(tex) = glyph.and_then(icons) {
            let ic = Rect::from_center_size(
                pos2(r.left() + t.px(86.0), y),
                vec2(t.px(12.0), t.px(12.0)),
            );
            p.image(
                tex,
                ic,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                colour,
            );
        }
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
        format!("{} in {:.0} s", pr.verb, pr.cooldown.ceil())
    } else if pr.press {
        format!("Press  {}", pr.verb)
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
        cell_empty: false,
        charge_kwh: 13.6,
        range_km: Some(41.0),
        charging: false,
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
        silhouette_model: Some("assets/vehicles/pickup/pickup.glb".into()),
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
                label: "HOOD L".into(),
                icon: "weapon.mg_light".into(),
                name: "Light MG".into(),
                mag: 42,
                reserve: 380,
                rarity: "Uncommon".into(),
                capacity: 120,
                heat: 0.55,
                cool_wait: 0.6,
                ..Default::default()
            },
            WeaponSlot {
                label: "ROOF M".into(),
                icon: "weapon.autocannon".into(),
                name: "Autocannon".into(),
                mag: 6,
                reserve: 24,
                rarity: "Rare".into(),
                lock: 0.4,
                heat: 1.0,
                ..Default::default()
            },
            WeaponSlot {
                label: "BED H".into(),
                icon: "weapon.rocket_pod".into(),
                name: "Rocket pod".into(),
                mag: 4,
                reserve: 8,
                rarity: "Legendary".into(),
                reload: Some(0.35),
                ..Default::default()
            },
        ],
        active_weapon: 0,
        boss: Some(BossBar {
            name: "Hollow Excavator".into(),
            frac: 0.62,
            segments: 4,
            elite: false,
        }),
        reticle: crate::reticle::ReticleState::default(),
        nameplates: Vec::new(),
        hits: vec![
            HitNumber {
                at: (0.53, 0.46),
                value: 48,
                crit: false,
                age: 0.2,
                drift_x: -0.012,
            },
            HitNumber {
                at: (0.55, 0.43),
                value: 131,
                crit: true,
                age: 0.35,
                drift_x: 0.014,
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
            press: false,
        }),
        scavenge: None,
        cue_markers: vec![
            CueMarker {
                at: (0.62, 0.46),
                off_screen: None,
                label: "Loading bay".into(),
                dist_m: 42.0,
                confirm: false,
                size_px: 16.0,
                alpha: 1.0,
                stack_rows: None,
            },
            CueMarker {
                at: (0.97, 0.55),
                off_screen: Some(0.1),
                label: "Depot".into(),
                dist_m: 180.0,
                confirm: false,
                size_px: 20.0,
                alpha: 1.0,
                stack_rows: None,
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_groups_texts_do_not_overlap() {
        let at = |x: f32, y: f32, w: f32| Rect::from_center_size(pos2(x, y), vec2(w, 14.0));
        let mut taken = Vec::new();
        // Four of a group in one spot, two lines allowed: one in place, two
        // stacked, one without text.
        let got: Vec<CueText> = (0..4)
            .map(|i| {
                let x = 500.0 + i as f32 * 4.0;
                place_cue_text(
                    &mut taken,
                    &[at(x, 300.0, 40.0), at(x, 340.0, 34.0)],
                    Some(at(x, 300.0, 80.0)),
                    15.0,
                    Some(2),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                CueText::Own,
                CueText::Up(1),
                CueText::Up(2),
                CueText::Hidden
            ]
        );
        for (i, a) in taken.iter().enumerate() {
            assert!(taken[i + 1..].iter().all(|b| !a.intersects(*b)));
        }
        // One further along has room; a single target always shows.
        let far = [at(700.0, 300.0, 40.0)];
        assert_eq!(
            place_cue_text(&mut taken, &far, None, 15.0, Some(2)),
            CueText::Own
        );
        let single = [at(500.0, 300.0, 40.0)];
        assert_eq!(
            place_cue_text(&mut taken, &single, None, 15.0, None),
            CueText::Own
        );
    }

    #[test]
    fn single_targets_then_the_nearest_claim_room_first() {
        let m = |dist_m, stack_rows| CueMarker {
            at: (0.5, 0.5),
            off_screen: None,
            label: "Enemy".into(),
            dist_m,
            confirm: false,
            size_px: 16.0,
            alpha: 1.0,
            stack_rows,
        };
        let all = [m(90.0, Some(2)), m(30.0, Some(2)), m(120.0, None)];
        assert_eq!(cue_order(&all), [2, 1, 0]);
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
