//! The clients' UI glue (FATE-38), shared by both clients like `demo.rs`:
//! device events into [`InputState`] and egui, the HUD and menus each frame,
//! menu events applied, settings saved, and play-mode input handed to the
//! demo as an `InputFrame`.
//!
//! Per frame: feed events, call [`GameUi::begin`] (input, menu toggles, the
//! player's drive frame), run the demo, then [`GameUi::end`] (HUD, menus and
//! the egui draw into the frame).

use std::collections::BTreeMap;

use fate_core::InputFrame;
use fate_render::{Frame, Renderer, TextureData};
use fate_ui::hud;
use fate_ui::input::{DriveIntent, InputState};
use fate_ui::menu::{MenuData, MenuState, Screen, UiEvent};
use fate_ui::settings::{Action, Settings};
use fate_ui::silhouette::Silhouette;
use fate_ui::theme::Theme;

use super::Demo;

/// Where settings are saved: a file natively, localStorage on the web.
pub type SaveFn = Box<dyn FnMut(&str)>;

/// What the client should do after a frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct Requests {
    /// Leave the game.
    pub quit: bool,
    /// Hide and capture the cursor (playing) or release it (menus).
    pub capture_cursor: bool,
}

/// The UI state.
pub struct GameUi {
    /// egui.
    pub ctx: egui::Context,
    /// Theme at the current scale.
    pub theme: Theme,
    /// Player settings.
    pub settings: Settings,
    /// Device state and actions.
    pub input: InputState,
    /// Menus.
    pub menu: MenuState,
    /// Menu data.
    pub data: MenuData,
    /// Draw the HUD while playing.
    pub show_hud: bool,
    /// Use the representative HUD values (screenshots, `?hud=demo`).
    pub demo_hud: bool,
    icons: BTreeMap<String, egui::TextureId>,
    events: Vec<egui::Event>,
    pointer: Option<egui::Pos2>,
    /// Physical pixels per egui point.
    pub pixels_per_point: f32,
    save: SaveFn,
    time: f32,
    hud: hud::HudState,
    requests: Requests,
    damage: Option<Damage>,
}

/// The damage silhouette, its texture and the health it shows.
struct Damage {
    map: Silhouette,
    texture: egui::TextureId,
    shown: Vec<(String, f32)>,
}

impl GameUi {
    /// The UI with `saved` settings (the player's file, if any).
    pub fn new(r: &mut Renderer, saved: Option<&str>, save: SaveFn, start_in_title: bool) -> Self {
        let settings = saved
            .and_then(|s| Settings::parse(s).ok())
            .unwrap_or_default();
        let mut theme = Theme::default();
        let ctx = egui::Context::default();
        fate_ui::theme::install(&ctx, &theme);
        let mut icons = BTreeMap::new();
        for (id, png) in icon_files() {
            if let Ok(t) = TextureData::from_png(png) {
                icons.insert(id.to_string(), r.register_ui_image(&t));
            }
        }
        if let Ok(t) = TextureData::from_png(include_bytes!("../../../assets/ui/panel_grain.png")) {
            theme.grain = Some(r.register_ui_image(&t));
        }
        // The pickup's regions mask, reduced 4× to 128 × 256.
        let damage = TextureData::from_png(include_bytes!(
            "../../../assets/ui/vehicle_topdown_pickup_regions.png"
        ))
        .ok()
        .and_then(|m| {
            let s = Silhouette::new(
                &m.rgba,
                m.width,
                m.height,
                include_str!("../../../assets/ui/vehicle_topdown_pickup_regions.ron"),
                4,
            )
            .ok()?;
            let img = TextureData {
                width: s.width,
                height: s.height,
                rgba: s.tint(&theme, &[]),
                srgb: true,
            };
            let id = r.register_ui_image(&img);
            icons.insert("vehicle.damage".to_string(), id);
            Some(Damage {
                map: s,
                texture: id,
                shown: Vec::new(),
            })
        });
        r.set_preset(settings.graphics);
        Self {
            ctx,
            theme,
            settings,
            input: InputState::default(),
            menu: if start_in_title {
                MenuState::title()
            } else {
                MenuState::closed()
            },
            data: fate_ui::menu::MenuData {
                credits: fate_ui::menu::credits_from_markdown(include_str!(
                    "../../../assets/CREDITS.md"
                )),
                ..fate_ui::menu::demo_data()
            },
            show_hud: true,
            demo_hud: false,
            icons,
            events: Vec::new(),
            pointer: None,
            pixels_per_point: 1.0,
            save,
            time: 0.0,
            hud: hud::HudState::default(),
            requests: Requests::default(),
            damage,
        }
    }

    /// The pointer moved to `(x, y)` physical pixels.
    pub fn pointer_moved(&mut self, x: f32, y: f32) {
        let p = egui::pos2(x / self.pixels_per_point, y / self.pixels_per_point);
        self.pointer = Some(p);
        self.events.push(egui::Event::PointerMoved(p));
    }

    /// A pointer button changed (0 left, 1 right, 2 middle).
    pub fn pointer_button(&mut self, button: u8, down: bool) {
        let b = match button {
            1 => fate_ui::settings::MouseButton::Right,
            2 => fate_ui::settings::MouseButton::Middle,
            _ => fate_ui::settings::MouseButton::Left,
        };
        self.input.mouse(b, down);
        if let Some(pos) = self.pointer {
            self.events.push(egui::Event::PointerButton {
                pos,
                button: match button {
                    1 => egui::PointerButton::Secondary,
                    2 => egui::PointerButton::Middle,
                    _ => egui::PointerButton::Primary,
                },
                pressed: down,
                modifiers: Default::default(),
            });
        }
    }

    /// Opens the menu screen called `name` (`title`, `pause`, `graphics`,
    /// `audio`, `controls`, `inventory`, `workbench`, `garage`, `credits`)
    /// with its parents underneath, so Back walks out of it. Used by
    /// `--menu-screen` natively and `?menu=` on the web, for screenshots.
    pub fn open_screen(&mut self, name: &str) -> Result<(), String> {
        let screen = match name {
            "title" => Screen::Title,
            "pause" => Screen::Pause,
            "graphics" => Screen::Graphics,
            "audio" => Screen::Audio,
            "controls" => Screen::Controls,
            "inventory" => Screen::Inventory,
            "workbench" => Screen::Workbench,
            "garage" => Screen::Garage,
            "credits" => Screen::Credits,
            other => return Err(format!("unknown menu screen {other:?}")),
        };
        self.menu = MenuState::closed();
        if screen != Screen::Title && screen != Screen::Pause {
            self.menu.open(Screen::Pause);
        }
        self.menu.open(screen);
        if screen == Screen::Garage {
            // Show a slot's options and the stat deltas of the first one.
            self.menu.open_slot = Some(0);
            self.menu.focus = 1;
        }
        Ok(())
    }

    /// Opens the pause menu if playing (the web loses pointer lock on Esc).
    pub fn pause(&mut self) {
        if !self.menu.is_open() {
            self.menu.open(Screen::Pause);
        }
    }

    /// Whether gameplay owns the mouse (menus closed, playing).
    pub fn playing(&self) -> bool {
        !self.menu.is_open()
    }

    /// Starts a frame `dt` seconds long: derives actions, opens and closes
    /// menus, and returns the player's input for the demo (if playing).
    pub fn begin(&mut self, dt: f32, forward_mps: f32) -> Option<InputFrame> {
        self.time += dt;
        self.input.update(&self.settings, dt);
        if let Some(captured) = self.input.take_captured() {
            if captured == fate_ui::settings::Input::Key("Escape".into()) {
                self.menu.cancel_rebind();
            } else if let Some(UiEvent::Settings(s)) =
                self.menu.finish_rebind(&mut self.settings, captured)
            {
                self.apply_settings(s);
            }
        }
        let a = self.input.actions().clone();
        if !self.menu.is_open() {
            if a.pressed.contains(&Action::Pause) {
                self.menu.open(Screen::Pause);
            } else if a.tapped.contains(&Action::Inventory) {
                // A tap: View is Inventory on a tap and Map on a hold.
                self.menu.open(Screen::Inventory);
            }
        }
        if self.menu.is_open() {
            return Some(InputFrame::default());
        }
        let d = DriveIntent::from_actions(&a, forward_mps);
        let mut f = drive_frame(&d);
        // Possession (FATE-36): Possess is held to jump; Weapon 1 and 2 are a
        // possessed machine's two verbs (lift / lower, pump on / off).
        let held = |x: Action| a.value.get(&x).copied().unwrap_or(0.0) > 0.5;
        if held(Action::Possess) {
            f.buttons |= fate_game::possess::BUTTON_POSSESS;
        }
        if held(Action::Weapon1) {
            f.buttons |= fate_game::possess::BUTTON_VERB_A;
        }
        if held(Action::Weapon2) {
            f.buttons |= fate_game::possess::BUTTON_VERB_B;
        }
        Some(f)
    }

    fn apply_settings(&mut self, s: Settings) {
        self.settings = s;
        (self.save)(&self.settings.to_ron());
    }

    /// Ends the frame: builds the HUD from `demo`, draws HUD and menus into
    /// `f`, and applies menu events.
    pub fn end(&mut self, r: &mut Renderer, f: &mut Frame, demo: &Demo) -> Requests {
        let (w, h) = r.size();
        let ppp = self.pixels_per_point.max(0.5);
        self.theme.scale = (h as f32 / ppp) / 1080.0;
        self.hud = if self.demo_hud {
            hud::demo_state(self.time)
        } else {
            demo.hud(self.theme.file.heat_full)
        };
        if !self.demo_hud {
            // The possession prompt while the Possess action is held.
            let a = self.input.actions();
            let held = a.hold_progress(Action::Possess, self.settings.hold_time);
            if held > 0.0 {
                let (target, cooldown) = demo.possession_target();
                self.hud.prompt = Some(hud::Prompt {
                    verb: "Possess".into(),
                    target: target.unwrap_or_else(|| "No machine in range".into()),
                    button: if self.input.using_pad {
                        "Y".into()
                    } else {
                        "F".into()
                    },
                    progress: held,
                    cooldown,
                });
            }
        }
        let mut viewports = egui::ViewportIdMap::default();
        viewports.insert(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                native_pixels_per_point: Some(ppp),
                ..Default::default()
            },
        );
        // Repaint the damage silhouette when part health changed.
        if let Some(Damage {
            map: s,
            texture: id,
            shown,
        }) = &mut self.damage
            && *shown != self.hud.part_nodes
        {
            let img = TextureData {
                width: s.width,
                height: s.height,
                rgba: s.tint(&self.theme, &self.hud.part_nodes),
                srgb: true,
            };
            r.update_ui_image(*id, &img);
            shown.clone_from(&self.hud.part_nodes);
        }
        let raw = egui::RawInput {
            viewports,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(w as f32 / ppp, h as f32 / ppp),
            )),
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        let mut menu_events = Vec::new();
        let actions = self.input.actions().clone();
        let ctx = self.ctx.clone();
        let show_hud = self.show_hud && self.playing();
        let out = ctx.run_pass(raw, |ctx| {
            if show_hud {
                let icons = &self.icons;
                // No silhouette without part health (no vehicle).
                let no_parts = self.hud.part_nodes.is_empty();
                hud::draw(ctx, &self.hud, &self.theme, &|id| {
                    if no_parts && id == "vehicle.damage" {
                        None
                    } else {
                        icons.get(id).copied()
                    }
                });
            }
            menu_events =
                self.menu
                    .draw(ctx, &actions, &mut self.settings, &self.data, &self.theme);
        });
        for e in menu_events {
            match e {
                UiEvent::Settings(s) => {
                    if s.graphics != r.preset() {
                        r.set_preset(s.graphics);
                    }
                    self.apply_settings(s);
                }
                UiEvent::BeginRebind(_) => self.input.begin_capture(),
                UiEvent::Quit => self.requests.quit = true,
                UiEvent::Play
                | UiEvent::Resume
                | UiEvent::QuitToTitle
                | UiEvent::Craft(_)
                | UiEvent::Fit { .. } => {}
            }
        }
        r.update_ui_textures(&out.textures_delta);
        let prims = self.ctx.tessellate(out.shapes, ppp);
        f.ui(prims, ppp);
        self.input.end_frame();
        self.requests.capture_cursor = self.playing() && demo.playing();
        self.requests
    }
}

/// The player's drive intent as an `InputFrame`, with the game's button bits.
pub fn drive_frame(d: &DriveIntent) -> InputFrame {
    use fate_game::vehicle::{BUTTON_HANDBRAKE, BUTTON_SHIFT_DOWN, BUTTON_SHIFT_UP};
    let mut buttons = 0;
    if d.handbrake {
        buttons |= BUTTON_HANDBRAKE;
    }
    if d.shift_up {
        buttons |= BUTTON_SHIFT_UP;
    }
    if d.shift_down {
        buttons |= BUTTON_SHIFT_DOWN;
    }
    InputFrame {
        throttle: InputFrame::axis(d.throttle),
        brake: (d.brake.clamp(0.0, 1.0) * 255.0).round() as u8,
        steer: InputFrame::axis(d.steer),
        buttons,
        ..Default::default()
    }
}

/// The icon PNGs compiled in, by id.
pub fn icon_files() -> &'static [(&'static str, &'static [u8])] {
    icons::ALL
}

#[path = "icons.rs"]
pub mod icons;
