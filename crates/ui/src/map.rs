//! The map screen (FATE-146): an original Fate layout on the genre's
//! conventions. M, or holding View on a gamepad, opens it full screen.
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────────┐
//! │ MAP   Running Water · Bring six pipe sections…         N         │
//! │ ┌──────────────────────────────────────────────┐ ┌────────────┐  │
//! │ │                terrain from above            │ │ LEGEND     │  │
//! │ │      ◆ objective    ▲ your vehicle           │ │ ▲ vehicle  │  │
//! │ │  ⌂ camp   ⚡ grid point   ⊕ pump station      │ │ ◆ objective│  │
//! │ │                                              │ │ ⌂ camp …   │  │
//! │ │ ├── 200 m ──┤                                │ └────────────┘  │
//! │ └──────────────────────────────────────────────┘                 │
//! │ drag / arrows pan   wheel / bumpers zoom   C centre   Esc close  │
//! └──────────────────────────────────────────────────────────────────┘
//! ```
//!
//! North is up. The client fills a [`MapView`] each frame from the game;
//! nothing here reads the ECS, and the map changes nothing in the sim.
//! Positions are world metres: x east, z south (the game's −Z is north),
//! the same axes as the HUD's radar, which draws the same [`MarkerKind`]s.

use egui::{Align2, Color32, Painter, Pos2, Rect, Sense, Stroke, TextureId, pos2, vec2};

use crate::hud::{Icons, icon};
use crate::input::ActionState;
use crate::settings::Action;
use crate::theme::Theme;

/// What a map marker is. The radar draws the same kinds.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MarkerKind {
    /// The current objective.
    Objective,
    /// The settlement camp.
    Camp,
    /// A garage bay.
    Garage,
    /// A grid point (charging).
    GridPoint,
    /// The pipe depot.
    PipeDepot,
    /// A pump station.
    PumpStation,
    /// A Hollow nest.
    HollowNest,
}

impl MarkerKind {
    /// Every kind, in legend order.
    pub const ALL: [MarkerKind; 7] = [
        MarkerKind::Objective,
        MarkerKind::Camp,
        MarkerKind::Garage,
        MarkerKind::GridPoint,
        MarkerKind::PipeDepot,
        MarkerKind::PumpStation,
        MarkerKind::HollowNest,
    ];

    /// Its icon id (`assets/icons/map/…`); the objective is a drawn diamond.
    pub fn icon(self) -> Option<&'static str> {
        match self {
            MarkerKind::Objective => None,
            MarkerKind::Camp => Some("map.camp"),
            MarkerKind::Garage => Some("map.garage"),
            MarkerKind::GridPoint => Some("map.grid_point"),
            MarkerKind::PipeDepot => Some("map.pipe_depot"),
            MarkerKind::PumpStation => Some("map.pump_station"),
            MarkerKind::HollowNest => Some("map.hollow_nest"),
        }
    }

    /// Its legend label.
    pub fn label(self) -> &'static str {
        match self {
            MarkerKind::Objective => "Objective",
            MarkerKind::Camp => "Camp",
            MarkerKind::Garage => "Garage",
            MarkerKind::GridPoint => "Grid point",
            MarkerKind::PipeDepot => "Pipe depot",
            MarkerKind::PumpStation => "Pump station",
            MarkerKind::HollowNest => "Hollow nest",
        }
    }

    /// Its tint: resonance cyan for the objective, green for power, red for
    /// the Hollow, text white for the rest.
    pub fn colour(self, t: &Theme) -> Color32 {
        match self {
            MarkerKind::Objective => t.cyan,
            MarkerKind::GridPoint => t.good,
            MarkerKind::HollowNest => t.danger,
            _ => t.text,
        }
    }
}

/// One marker, in world metres.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Marker {
    /// What it is.
    pub kind: MarkerKind,
    /// World x (east), m.
    pub x: f32,
    /// World z (south), m.
    pub z: f32,
}

/// The terrain image: a north-up square of the world.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct MapTerrain {
    /// The registered image.
    pub texture: TextureId,
    /// Its north-west corner (min x, min z), m.
    pub min: (f32, f32),
    /// Its side, m.
    pub size_m: f32,
}

/// What the map shows this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapView {
    /// The terrain image, once it is charted (`None` on scenes without a
    /// generated world, or while it is being charted).
    pub terrain: Option<MapTerrain>,
    /// The terrain is still being charted: 0 to 1.
    pub charting: Option<f32>,
    /// Markers, objective first.
    pub markers: Vec<Marker>,
    /// The player's vehicle: x, z (m) and heading (radians; 0 faces north,
    /// positive turns right, as the HUD's).
    pub player: Option<(f32, f32, f32)>,
    /// Mission name and current step.
    pub objective: Option<(String, String)>,
}

/// What the map asks of the client.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MapEvent {
    /// Close the map.
    Close,
}

/// The map screen's own state: where it looks and how close.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct MapScreen {
    /// The world point at the centre of the map frame, m.
    pub centre: (f32, f32),
    /// 1080p points per metre.
    pub zoom: f32,
    /// Opened this frame: the key that opened it does not close it.
    fresh: bool,
}

/// Points per metre on open: about 1.7 km across the frame.
pub const ZOOM_OPEN: f32 = 0.9;
/// The farthest out: the whole charted world.
pub const ZOOM_MIN: f32 = 0.2;
/// The closest in: about 400 m across the frame (the chart's texels are
/// 3.4 m).
pub const ZOOM_MAX: f32 = 3.0;

impl MapScreen {
    /// Opens on the player's vehicle (or the first marker, or the origin).
    pub fn open(view: &MapView) -> Self {
        let centre = view
            .player
            .map(|(x, z, _)| (x, z))
            .or_else(|| view.markers.first().map(|m| (m.x, m.z)))
            .unwrap_or((0.0, 0.0));
        Self {
            centre,
            zoom: ZOOM_OPEN,
            fresh: true,
        }
    }

    /// Zooms by `factor` keeping the world point under `at` (screen) still.
    fn zoom_about(&mut self, factor: f32, at: Pos2, frame: Rect, t: &Theme) {
        let before = self.to_world(frame, t, at);
        self.zoom = (self.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        let after = self.to_world(frame, t, at);
        self.centre.0 += before.0 - after.0;
        self.centre.1 += before.1 - after.1;
    }

    /// Screen points per metre.
    fn k(&self, t: &Theme) -> f32 {
        t.px(self.zoom)
    }

    /// The screen position of world `(x, z)` in `frame`.
    pub fn to_screen(&self, frame: Rect, t: &Theme, x: f32, z: f32) -> Pos2 {
        let k = self.k(t);
        frame.center() + vec2((x - self.centre.0) * k, (z - self.centre.1) * k)
    }

    /// The world position under screen point `p` in `frame`.
    pub fn to_world(&self, frame: Rect, t: &Theme, p: Pos2) -> (f32, f32) {
        let k = self.k(t);
        let d = p - frame.center();
        (self.centre.0 + d.x / k, self.centre.1 + d.y / k)
    }

    /// The keyboard and gamepad controls for one frame `dt` s long: pan,
    /// zoom, centre and close. `pad` is set while the player is on a
    /// gamepad (WASD pans only on the keyboard: on a pad W and S are the
    /// triggers).
    pub fn handle(
        &mut self,
        a: &ActionState,
        pad: bool,
        dt: f32,
        view: &MapView,
        frame: Rect,
        t: &Theme,
    ) -> Vec<MapEvent> {
        let mut out = Vec::new();
        let fresh = std::mem::take(&mut self.fresh);
        if !fresh
            && (a.pressed.contains(&Action::Map)
                || a.pressed.contains(&Action::MenuBack)
                || a.pressed.contains(&Action::Pause))
        {
            out.push(MapEvent::Close);
            return out;
        }
        let v = |x: Action| a.value.get(&x).copied().unwrap_or(0.0);
        let mut dx = v(Action::MenuRight) - v(Action::MenuLeft);
        let mut dy = v(Action::MenuDown) - v(Action::MenuUp);
        if !pad {
            // WASD (the arrows are already the menu keys).
            dx = (dx + v(Action::SteerRight) - v(Action::SteerLeft)).clamp(-1.0, 1.0);
            dy = (dy + v(Action::Brake) - v(Action::Throttle)).clamp(-1.0, 1.0);
        }
        if dx != 0.0 || dy != 0.0 {
            // Half the frame's width a second, at any zoom.
            let speed = frame.width() * 0.5 / self.k(t);
            self.centre.0 += dx * speed * dt;
            self.centre.1 += dy * speed * dt;
        }
        // Zoom: Shift / Ctrl, the bumpers, or the right stick (up is in).
        let z = v(Action::ShiftUp) - v(Action::ShiftDown) + v(Action::LookUp) - v(Action::LookDown);
        if z != 0.0 {
            // e² a second at full deflection.
            self.zoom_about(
                (z.clamp(-1.0, 1.0) * 2.0 * dt).exp(),
                frame.center(),
                frame,
                t,
            );
        }
        if a.pressed.contains(&Action::Camera)
            && let Some((x, z, _)) = view.player
        {
            self.centre = (x, z);
        }
        out
    }

    /// Handles input and draws the screen over everything; returns the
    /// events. `dt` is the frame time, s; `time` the clock, for the
    /// objective's pulse.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        a: &ActionState,
        pad: bool,
        dt: f32,
        time: f32,
        view: &MapView,
        t: &Theme,
        icons: Icons<'_>,
    ) -> Vec<MapEvent> {
        let screen = ctx.content_rect();
        let m = t.px(t.file.margin * 1.5);
        let legend_w = t.px(LEGEND_W);
        let frame = frame_rect(screen, t);
        let out = self.handle(a, pad, dt, view, frame, t);
        // Mouse: drag to pan, wheel to zoom about the pointer.
        let resp = egui::Area::new(egui::Id::unique("fate-map-frame"))
            .order(egui::Order::Foreground)
            .fixed_pos(frame.min)
            .show(ctx, |ui| ui.allocate_rect(frame, Sense::click_and_drag()))
            .inner;
        if resp.dragged() {
            let d = resp.drag_delta() / self.k(t);
            self.centre.0 -= d.x;
            self.centre.1 -= d.y;
        }
        // The wheel reaches the game as Weapon Prev and Next (up and down):
        // a notch zooms 1.25× about the pointer.
        if !pad {
            let at = resp.hover_pos().unwrap_or(frame.center());
            if a.pressed.contains(&Action::WeaponPrev) {
                self.zoom_about(1.25, at, frame, t);
            }
            if a.pressed.contains(&Action::WeaponNext) {
                self.zoom_about(1.0 / 1.25, at, frame, t);
            }
        }
        let hover = resp.hover_pos();

        let p = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("fate-map"),
        ));
        // An opaque backdrop: the map replaces the view.
        p.rect_filled(screen, 0.0, crate::theme::hex(&t.file.panel));
        self.header(&p, t, view, screen, m);
        let clip = p.with_clip_rect(frame);
        // The world's ground where there is no chart: a dark field.
        clip.rect_filled(frame, 0.0, Color32::from_rgb(14, 18, 22));
        if let Some(tr) = view.terrain {
            let a0 = self.to_screen(frame, t, tr.min.0, tr.min.1);
            let a1 = self.to_screen(frame, t, tr.min.0 + tr.size_m, tr.min.1 + tr.size_m);
            clip.image(
                tr.texture,
                Rect::from_min_max(a0, a1),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        self.grid(&clip, t, frame);
        for mk in view
            .markers
            .iter()
            .filter(|m| m.kind != MarkerKind::Objective)
        {
            let q = self.to_screen(frame, t, mk.x, mk.z);
            if frame.expand(t.px(20.0)).contains(q) {
                marker(&clip, t, icons, mk.kind, q, t.px(30.0), time);
            }
        }
        // The objective last, on top; off the frame it rides the edge.
        for mk in view
            .markers
            .iter()
            .filter(|m| m.kind == MarkerKind::Objective)
        {
            let q = self.to_screen(frame, t, mk.x, mk.z);
            let inner = frame.shrink(t.px(18.0));
            let on = inner.clamp(q);
            marker(&clip, t, icons, mk.kind, on, t.px(30.0), time);
            if on != q {
                let d = (q - on).normalized();
                let tip = on + d * t.px(16.0);
                let side = vec2(-d.y, d.x) * t.px(5.0);
                clip.add(egui::Shape::convex_polygon(
                    vec![tip, on + d * t.px(9.0) + side, on + d * t.px(9.0) - side],
                    t.cyan,
                    Stroke::NONE,
                ));
            }
        }
        // The vehicle on top of everything.
        if let Some((x, z, h)) = view.player {
            let q = self.to_screen(frame, t, x, z);
            vehicle_arrow(&clip, t, q, h, t.px(13.0));
        }
        if let Some(c) = view.charting {
            t.text(
                &p,
                frame.center() + vec2(0.0, -frame.height() * 0.3),
                Align2::CENTER_CENTER,
                format!("Charting the terrain… {:.0} %", c * 100.0),
                t.body(),
                t.dim,
            );
        }
        p.rect_stroke(
            frame,
            0.0,
            Stroke::new(t.px(1.0).max(1.0), t.rule),
            egui::StrokeKind::Outside,
        );
        self.scale_bar(&p, t, frame);
        // The hovered marker's name.
        if let Some(h) = hover
            && let Some(mk) = view
                .markers
                .iter()
                .find(|mk| (self.to_screen(frame, t, mk.x, mk.z) - h).length() < t.px(16.0))
        {
            let q = self.to_screen(frame, t, mk.x, mk.z);
            let d = self.player_distance(view, mk);
            let text = match d {
                Some(d) => format!("{}  {}", mk.kind.label(), distance(d)),
                None => mk.kind.label().to_string(),
            };
            t.text(
                &p,
                q + vec2(0.0, -t.px(24.0)),
                Align2::CENTER_BOTTOM,
                text,
                t.body(),
                t.text,
            );
        }
        legend(
            &p,
            t,
            view,
            icons,
            Rect::from_min_size(
                pos2(frame.right() + m, frame.top()),
                vec2(legend_w, frame.height()),
            ),
            time,
        );
        t.text(
            &p,
            pos2(screen.center().x, screen.bottom() - m - t.px(10.0)),
            Align2::CENTER_CENTER,
            if pad {
                "left stick pan   right stick or bumpers zoom   L3 centre   Ⓑ close"
            } else {
                "drag or WASD pan   wheel or Shift / Ctrl zoom   C centre   M or Esc close"
            },
            t.small(),
            t.dim,
        );
        out
    }

    fn player_distance(&self, view: &MapView, mk: &Marker) -> Option<f32> {
        view.player
            .map(|(x, z, _)| ((mk.x - x).powi(2) + (mk.z - z).powi(2)).sqrt())
    }

    fn header(&self, p: &Painter, t: &Theme, view: &MapView, screen: Rect, m: f32) {
        let top = screen.top() + m;
        let r = t.text(
            p,
            pos2(screen.left() + m, top),
            Align2::LEFT_TOP,
            "MAP",
            t.title(),
            t.text,
        );
        if let Some((name, step)) = &view.objective {
            let x = r.right() + t.px(24.0);
            t.label(p, pos2(x, top + t.px(2.0)), name, t.cyan);
            t.text(
                p,
                pos2(x, top + t.px(22.0)),
                Align2::LEFT_TOP,
                step,
                t.body(),
                t.text,
            );
        }
    }

    /// Faint grid lines every 100 m (or 500 m zoomed out), with a north
    /// mark in the frame's top-right corner.
    fn grid(&self, p: &Painter, t: &Theme, frame: Rect) {
        let step = if self.zoom < 0.5 { 500.0 } else { 100.0 };
        let (x0, z0) = self.to_world(frame, t, frame.min);
        let (x1, z1) = self.to_world(frame, t, frame.max);
        let colour = Theme::fade(Color32::WHITE, 0.06);
        let s = Stroke::new(t.px(1.0).max(1.0), colour);
        let mut x = (x0 / step).ceil() * step;
        while x < x1 {
            let q = self.to_screen(frame, t, x, 0.0);
            p.line_segment([pos2(q.x, frame.top()), pos2(q.x, frame.bottom())], s);
            x += step;
        }
        let mut z = (z0 / step).ceil() * step;
        while z < z1 {
            let q = self.to_screen(frame, t, 0.0, z);
            p.line_segment([pos2(frame.left(), q.y), pos2(frame.right(), q.y)], s);
            z += step;
        }
        let n = pos2(frame.right() - t.px(28.0), frame.top() + t.px(30.0));
        p.add(egui::Shape::convex_polygon(
            vec![
                n + vec2(0.0, -t.px(12.0)),
                n + vec2(t.px(6.0), t.px(4.0)),
                n + vec2(-t.px(6.0), t.px(4.0)),
            ],
            Theme::fade(t.text, 0.8),
            Stroke::NONE,
        ));
        t.text(
            p,
            n + vec2(0.0, t.px(14.0)),
            Align2::CENTER_TOP,
            "N",
            t.label_font(),
            t.dim,
        );
    }

    /// A scale bar in the frame's bottom-left corner: the round length
    /// closest to 160 points.
    fn scale_bar(&self, p: &Painter, t: &Theme, frame: Rect) {
        let k = self.k(t);
        let want = t.px(160.0) / k;
        let len = [10.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1000.0, 2000.0]
            .into_iter()
            .min_by(|a: &f32, b: &f32| (a - want).abs().total_cmp(&(b - want).abs()))
            .unwrap_or(100.0);
        let a = pos2(frame.left() + t.px(20.0), frame.bottom() - t.px(22.0));
        let b = a + vec2(len * k, 0.0);
        let s = Stroke::new(t.px(2.0), t.text);
        p.line_segment([a, b], s);
        p.line_segment([a, a - vec2(0.0, t.px(6.0))], s);
        p.line_segment([b, b - vec2(0.0, t.px(6.0))], s);
        t.text(
            p,
            pos2((a.x + b.x) * 0.5, a.y - t.px(6.0)),
            Align2::CENTER_BOTTOM,
            distance(len),
            t.small(),
            t.text,
        );
    }
}

/// Whether these actions open the map: M at once, View only on a hold.
/// View is bound to both Map and Inventory, so a press that is also an
/// Inventory press waits for the hold; a tap of View stays the inventory.
pub fn opens(a: &ActionState) -> bool {
    a.held_long.contains(&Action::Map)
        || (a.pressed.contains(&Action::Map) && !a.pressed.contains(&Action::Inventory))
}

/// The legend's width, 1080p points.
const LEGEND_W: f32 = 250.0;

/// The map frame on `screen`: left of the legend, under the header.
pub fn frame_rect(screen: Rect, t: &Theme) -> Rect {
    let m = t.px(t.file.margin * 1.5);
    Rect::from_min_max(
        pos2(screen.left() + m, screen.top() + m + t.px(56.0)),
        pos2(
            screen.right() - m * 2.0 - t.px(LEGEND_W),
            screen.bottom() - m - t.px(36.0),
        ),
    )
}

/// `m` metres for a label: "250 m", "1.2 km".
pub fn distance(m: f32) -> String {
    if m >= 1000.0 {
        format!("{:.1} km", m / 1000.0)
    } else {
        format!("{:.0} m", m)
    }
}

/// Draws one marker of `kind` at `q`, `size` points across: its icon on a
/// dark disc, or the objective's pulsing diamond.
pub fn marker(
    p: &Painter,
    t: &Theme,
    icons: Icons<'_>,
    kind: MarkerKind,
    q: Pos2,
    size: f32,
    time: f32,
) {
    let colour = kind.colour(t);
    match kind.icon() {
        Some(id) => {
            p.circle_filled(q, size * 0.55, Color32::from_black_alpha(170));
            p.circle_stroke(
                q,
                size * 0.55,
                Stroke::new(t.px(1.0).max(1.0), Theme::fade(colour, 0.7)),
            );
            icon(
                p,
                t,
                icons,
                id,
                Rect::from_center_size(q, vec2(size * 0.8, size * 0.8)),
                colour,
            );
        }
        None => {
            let r = size * 0.32;
            let pulse = 0.5 + 0.5 * (time * 4.0).sin();
            p.circle_stroke(
                q,
                r * (1.4 + 0.5 * pulse),
                Stroke::new(t.px(1.5), Theme::fade(colour, 0.6 * (1.0 - pulse) + 0.2)),
            );
            p.add(egui::Shape::convex_polygon(
                vec![
                    q + vec2(0.0, -r),
                    q + vec2(r, 0.0),
                    q + vec2(0.0, r),
                    q + vec2(-r, 0.0),
                ],
                colour,
                Stroke::new(t.px(1.0), Color32::from_black_alpha(200)),
            ));
        }
    }
}

/// The player's vehicle: an arrow along `heading` (0 is north, screen up).
pub fn vehicle_arrow(p: &Painter, t: &Theme, q: Pos2, heading: f32, r: f32) {
    let f = vec2(heading.sin(), -heading.cos());
    let s = vec2(-f.y, f.x);
    p.circle_filled(q, r * 1.25, Theme::fade(t.cyan, 0.18));
    p.add(egui::Shape::convex_polygon(
        vec![
            q + f * r,
            q - f * r * 0.6 + s * r * 0.75,
            q - f * r * 0.25,
            q - f * r * 0.6 - s * r * 0.75,
        ],
        t.cyan,
        Stroke::new(t.px(1.5), Color32::from_black_alpha(220)),
    ));
}

/// The legend: every kind on the map this frame, and the vehicle.
fn legend(p: &Painter, t: &Theme, view: &MapView, icons: Icons<'_>, r: Rect, time: f32) {
    let rows: Vec<MarkerKind> = MarkerKind::ALL
        .into_iter()
        .filter(|k| view.markers.iter().any(|m| m.kind == *k))
        .collect();
    let row_h = t.px(40.0);
    let n = rows.len() + usize::from(view.player.is_some());
    let h = t.px(56.0) + row_h * n as f32 + t.px(10.0);
    let r = Rect::from_min_size(r.min, vec2(r.width(), h.min(r.height())));
    t.panel(p, r);
    t.label(p, r.min + vec2(t.px(18.0), t.px(18.0)), "Legend", t.dim);
    let mut y = r.top() + t.px(56.0) + row_h * 0.5;
    let x = r.left() + t.px(34.0);
    if let Some((_, _, _)) = view.player {
        vehicle_arrow(p, t, pos2(x, y), 0.0, t.px(11.0));
        t.text(
            p,
            pos2(x + t.px(28.0), y),
            Align2::LEFT_CENTER,
            "Your vehicle",
            t.body(),
            t.text,
        );
        y += row_h;
    }
    for k in rows {
        marker(p, t, icons, k, pos2(x, y), t.px(28.0), time);
        let count = view.markers.iter().filter(|m| m.kind == k).count();
        let label = if count > 1 {
            format!("{}  ×{count}", k.label())
        } else {
            k.label().to_string()
        };
        t.text(
            p,
            pos2(x + t.px(28.0), y),
            Align2::LEFT_CENTER,
            label,
            t.body(),
            t.text,
        );
        y += row_h;
    }
}

/// A representative view for captures and tests: markers around the
/// origin, no terrain.
pub fn demo_view() -> MapView {
    MapView {
        terrain: None,
        charting: None,
        markers: vec![
            Marker {
                kind: MarkerKind::Objective,
                x: 260.0,
                z: -180.0,
            },
            Marker {
                kind: MarkerKind::Camp,
                x: 0.0,
                z: 0.0,
            },
            Marker {
                kind: MarkerKind::Garage,
                x: 12.0,
                z: 18.0,
            },
            Marker {
                kind: MarkerKind::GridPoint,
                x: -20.0,
                z: 10.0,
            },
            Marker {
                kind: MarkerKind::PipeDepot,
                x: 180.0,
                z: 90.0,
            },
            Marker {
                kind: MarkerKind::PumpStation,
                x: 230.0,
                z: 140.0,
            },
            Marker {
                kind: MarkerKind::PumpStation,
                x: 240.0,
                z: 150.0,
            },
            Marker {
                kind: MarkerKind::HollowNest,
                x: -260.0,
                z: -220.0,
            },
        ],
        player: Some((60.0, 40.0, 0.7)),
        objective: Some((
            "Running Water".into(),
            "Bring six pipe sections to the pump yard".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0))
    }

    #[test]
    fn opens_centred_on_the_vehicle() {
        let v = demo_view();
        let s = MapScreen::open(&v);
        assert_eq!(s.centre, (60.0, 40.0));
        let t = Theme::new(1.0);
        let q = s.to_screen(frame(), &t, 60.0, 40.0);
        assert_eq!(q, frame().center());
    }

    #[test]
    fn north_is_up_and_east_is_right() {
        let t = Theme::new(1.0);
        let s = MapScreen::open(&MapView::default());
        let c = frame().center();
        assert!(
            s.to_screen(frame(), &t, 0.0, -100.0).y < c.y,
            "north (−z) is up"
        );
        assert!(
            s.to_screen(frame(), &t, 100.0, 0.0).x > c.x,
            "east is right"
        );
        let (x, z) = s.to_world(frame(), &t, s.to_screen(frame(), &t, 37.0, -12.0));
        assert!((x - 37.0).abs() < 1e-3 && (z + 12.0).abs() < 1e-3);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let t = Theme::new(1.0);
        let mut s = MapScreen::open(&MapView::default());
        let at = pos2(700.0, 200.0);
        let before = s.to_world(frame(), &t, at);
        s.zoom_about(2.0, at, frame(), &t);
        let after = s.to_world(frame(), &t, at);
        assert!((before.0 - after.0).abs() < 1e-3 && (before.1 - after.1).abs() < 1e-3);
        assert!((s.zoom - ZOOM_OPEN * 2.0).abs() < 1e-6);
        s.zoom_about(1000.0, at, frame(), &t);
        assert_eq!(s.zoom, ZOOM_MAX);
    }

    #[test]
    fn the_opening_key_does_not_close_it_but_the_next_press_does() {
        let t = Theme::new(1.0);
        let v = demo_view();
        let mut s = MapScreen::open(&v);
        let mut a = ActionState::default();
        a.pressed.insert(Action::Map);
        assert!(s.handle(&a, false, 0.016, &v, frame(), &t).is_empty());
        assert_eq!(
            s.handle(&a, false, 0.016, &v, frame(), &t),
            vec![MapEvent::Close]
        );
        let mut back = ActionState::default();
        back.pressed.insert(Action::MenuBack);
        assert_eq!(
            s.handle(&back, true, 0.016, &v, frame(), &t),
            vec![MapEvent::Close]
        );
    }

    #[test]
    fn arrows_pan_and_wasd_pans_only_on_the_keyboard() {
        let t = Theme::new(1.0);
        let v = demo_view();
        let mut s = MapScreen::open(&v);
        s.fresh = false;
        let mut a = ActionState::default();
        a.value.insert(Action::Throttle, 1.0);
        s.handle(&a, true, 0.5, &v, frame(), &t);
        assert_eq!(s.centre, (60.0, 40.0), "the right trigger does not pan");
        s.handle(&a, false, 0.5, &v, frame(), &t);
        assert!(s.centre.1 < 40.0, "W pans north");
        a.value.clear();
        a.value.insert(Action::MenuRight, 1.0);
        let x = s.centre.0;
        s.handle(&a, true, 0.5, &v, frame(), &t);
        assert!(s.centre.0 > x, "the stick pans east");
        let mut c = ActionState::default();
        c.pressed.insert(Action::Camera);
        s.handle(&c, false, 0.016, &v, frame(), &t);
        assert_eq!(s.centre, (60.0, 40.0), "C centres on the vehicle");
    }

    #[test]
    fn m_opens_at_once_and_view_only_on_a_hold() {
        let mut m = ActionState::default();
        m.pressed.insert(Action::Map);
        assert!(opens(&m), "M");
        let mut view = ActionState::default();
        view.pressed.insert(Action::Map);
        view.pressed.insert(Action::Inventory);
        assert!(!opens(&view), "a press of View waits");
        let mut held = ActionState::default();
        held.held_long.insert(Action::Map);
        held.held_long.insert(Action::Inventory);
        assert!(opens(&held), "a hold of View");
        let mut tap = ActionState::default();
        tap.tapped.insert(Action::Map);
        tap.tapped.insert(Action::Inventory);
        assert!(!opens(&tap), "a tap of View is the inventory");
    }

    /// The bindings this relies on: M is Map only, View is both.
    #[test]
    fn m_is_map_only_and_view_is_map_and_inventory() {
        use crate::settings::{Input, PadButton, Settings};
        let s = Settings::default();
        let bound = |a: Action, i: &Input| {
            s.bindings
                .iter()
                .any(|b| b.action == a && b.inputs.contains(i))
        };
        let m = Input::Key("M".into());
        let v = Input::Pad(PadButton::View);
        assert!(bound(Action::Map, &m) && !bound(Action::Inventory, &m));
        assert!(bound(Action::Map, &v) && bound(Action::Inventory, &v));
    }

    #[test]
    fn every_site_kind_has_a_map_icon_and_a_label() {
        for k in MarkerKind::ALL {
            assert!(!k.label().is_empty());
            if k != MarkerKind::Objective {
                assert!(k.icon().is_some_and(|i| i.starts_with("map.")), "{k:?}");
            }
        }
        assert_eq!(distance(250.0), "250 m");
        assert_eq!(distance(1240.0), "1.2 km");
    }
}
