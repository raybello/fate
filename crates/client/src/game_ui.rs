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
use fate_ui::garage::{GarageEvent, GarageScreen, Tab as GarageTab};
use fate_ui::hud;
use fate_ui::input::{DriveIntent, InputState};
use fate_ui::menu::{MenuData, MenuState, Screen, UiEvent};
use fate_ui::roster::{RosterEvent, RosterMode, RosterScreen};
use fate_ui::settings::{Action, Settings};
use fate_ui::silhouette::Silhouette;
use fate_ui::theme::Theme;
use fate_ui::workbench::{WorkbenchEvent, WorkbenchScreen};

use super::Demo;
#[path = "damage_silhouette.rs"]
mod damage_silhouette;
use damage_silhouette::{DEFAULT_SILHOUETTE, Load, silhouette_for};

/// Where settings are saved: a file natively, localStorage on the web.
pub type SaveFn = Box<dyn FnMut(&str)>;

/// What the client should do after a frame.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Requests {
    /// Leave the game.
    pub quit: bool,
    /// Hide and capture the cursor (playing) or release it (menus).
    pub capture_cursor: bool,
    /// A playtest feedback note to save with a screenshot of this frame and
    /// the session's input log (FATE-116). This frame has no note box on it.
    pub feedback: Option<String>,
    /// Switch to this scene (FATE-53): a title mission row, or the next
    /// mission once one is finished. The client saves, then rebuilds.
    pub scene: Option<String>,
    /// Join this activity server (`host:port`, FATE-57): the title's Join
    /// server row.
    pub join: Option<String>,
    /// Join this match's server (`host:port`) with this signed token
    /// (FATE-60): the queue found a match.
    pub connect: Option<(String, Vec<u8>)>,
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
    /// The replay viewer's panel, drawn when set (FATE-64); the client
    /// fills it each frame.
    pub replay: Option<fate_ui::replay::ReplayView>,
    /// What the replay panel asked for in the last [`GameUi::end`].
    pub replay_events: Vec<fate_ui::replay::ReplayEvent>,
    /// Optional reticle/nameplate preview state (for 1:1 readability captures,
    /// `?hud=reticle_<state>[_sky|_ground]`).
    pub reticle_preview: Option<String>,
    /// A representative activity HUD instead of the match's (`quarry` or
    /// `brawl`; screenshots, the HUD cost capture, `?activity_hud=`).
    pub activity_preview: Option<String>,
    /// The activity HUD this frame, in a match (FATE-62, FATE-63).
    activity: Option<fate_ui::activity::ActivityHud>,
    icons: BTreeMap<String, egui::TextureId>,
    /// UI images still on their way (FATE-119, `icons::STREAMED`).
    streamed: Vec<(&'static str, &'static str)>,
    /// The one being decoded: id, path and the rows so far.
    #[cfg(target_arch = "wasm32")]
    decoding: Option<(&'static str, &'static str, fate_render::textures::PngRows)>,
    events: Vec<egui::Event>,
    pointer: Option<egui::Pos2>,
    /// Physical pixels per egui point.
    pub pixels_per_point: f32,
    save: SaveFn,
    time: f32,
    hud: hud::HudState,
    requests: Requests,
    damage: Damage,
    /// The inventory and garage screen, while open (FATE-111).
    pub garage: Option<GarageScreen>,
    /// The garage roster, while open, and what it is for (FATE-98).
    pub roster: Option<(RosterScreen, RosterMode)>,
    /// The last roster action's result.
    roster_message: Option<String>,
    /// The workbench screen, while open (FATE-136), and its state.
    pub workbench: Option<(WorkbenchScreen, crate::demo::workbench_view::WorkbenchState)>,
    /// The last equip's result, shown on the garage screen.
    garage_message: Option<String>,
    /// Show the representative garage view instead of the game's (docs).
    pub garage_demo: bool,
    /// The feedback note being typed (F8), while its box is open.
    feedback: Option<String>,
    /// A finished note, handed to the client at the end of the frame.
    pending_feedback: Option<String>,
    /// "Saved to …" and when it was shown ([`Self::time`], s).
    feedback_toast: Option<(String, f32)>,
    /// The playtest missions in story order, (label, scene id) (FATE-53).
    missions: Vec<(String, String)>,
    /// For captures: focus this slot key, option and detail view once the
    /// garage screen has its view.
    pub garage_focus: Option<(String, Option<usize>, bool)>,
    /// The map screen, while open (FATE-146).
    pub map: Option<fate_ui::map::MapScreen>,
    /// The map was asked for this frame; it opens in [`Self::end`], where
    /// the demo is, centred on the vehicle.
    map_pending: bool,
    /// The map just closed: it does not reopen until Map is let go (a held
    /// M or View would fire its hold again).
    map_block: bool,
    /// The terrain chart of the scene's world, drawn a few rows a frame.
    chart: Option<super::map_view::Chart>,
    /// The chart's image, once it is finished: (seed, texture).
    chart_tex: Option<(u64, egui::TextureId)>,
    /// The last frame's time, s.
    dt: f32,
    /// Online play (FATE-60), when the client has a lobby.
    pub online: Option<super::online::Online>,
    /// The roster is open as the online vehicle picker.
    online_pick: bool,
    /// Fingerprint of the last HUD-only egui pass; when unchanged and no
    /// interactive screen or animation is open, egui layout/tessellation and
    /// GPU vertex uploads are skipped.
    hud_cache_key: Option<u64>,
}

/// The damage silhouette, its texture and the health it shows.
struct Damage {
    /// The vehicle model (glb path) the map is of.
    model: String,
    /// The model's map, once its mask is in (`None` while it is on its way,
    /// or for a model without one).
    map: Option<Silhouette>,
    /// Still waiting for the model's mask.
    waiting: bool,
    /// Registered with the first mask; every mask is 128 × 256, so the
    /// texture is reused when the model changes.
    texture: Option<egui::TextureId>,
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
        theme.grain = Some(r.register_ui_image(&panel_grain()));
        // The damage silhouette starts as the pickup's; the HUD swaps it
        // for the current vehicle's model. Its mask loads on the first frame.
        let damage = Damage {
            model: DEFAULT_SILHOUETTE.to_string(),
            map: None,
            waiting: true,
            texture: None,
            shown: Vec::new(),
        };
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
                credits: fate_ui::menu::credits_from_markdown(include_str!(concat!(
                    env!("OUT_DIR"),
                    "/CREDITS.md"
                ))),
                logo: icons.get("ui.logo_fate").copied(),
                backdrop: icons.get("ui.title_bg").copied(),
                ..fate_ui::menu::demo_data()
            },
            show_hud: true,
            demo_hud: false,
            replay: None,
            replay_events: Vec::new(),
            reticle_preview: None,
            activity_preview: None,
            activity: None,
            icons,
            streamed: icons::STREAMED.to_vec(),
            #[cfg(target_arch = "wasm32")]
            decoding: None,
            events: Vec::new(),
            pointer: None,
            pixels_per_point: 1.0,
            save,
            time: 0.0,
            hud: hud::HudState::default(),
            requests: Requests::default(),
            damage,
            garage: None,
            roster: None,
            roster_message: None,
            workbench: None,
            garage_message: None,
            garage_focus: None,
            garage_demo: false,
            feedback: None,
            pending_feedback: None,
            feedback_toast: None,
            missions: Vec::new(),
            map: None,
            map_pending: false,
            map_block: false,
            chart: None,
            chart_tex: None,
            dt: 0.0,
            online: None,
            online_pick: false,
            hud_cache_key: None,
        }
    }

    /// Opens the inventory and garage screen on `tab`.
    pub fn open_garage(&mut self, tab: GarageTab) {
        self.menu = MenuState::closed();
        self.garage = Some(GarageScreen {
            tab,
            ..Default::default()
        });
        self.garage_message = None;
    }

    /// Opens the workbench screen (FATE-136).
    pub fn open_workbench(&mut self) {
        self.menu = MenuState::closed();
        self.garage = None;
        self.roster = None;
        self.workbench = Some(Default::default());
    }

    /// Opens the garage roster (FATE-98) for `mode`.
    pub fn open_roster(&mut self, mode: RosterMode) {
        self.menu = MenuState::closed();
        self.garage = None;
        self.roster = Some((RosterScreen::default(), mode));
        self.roster_message = None;
        self.online_pick = false;
    }

    /// Keeps the menu on the online flow's screen (the queue, the connecting
    /// screen, the results), and asks to connect when a match is ready.
    fn follow_online(&mut self) {
        let Some(online) = self.online.as_mut() else {
            return;
        };
        let now = super::clock_ms();
        if let Some(fate_net::lobby::Action::Connect { addr, token, .. }) = online.poll(now) {
            self.requests.connect = Some((addr, token));
        }
        self.data.online = Some(online.menu(now));
        if self.roster.is_some() {
            return;
        }
        let flow_screens = [Screen::Queue, Screen::Connecting, Screen::Results];
        match online.screen() {
            Some(s) if self.menu.screen() != Some(s) => {
                self.menu = MenuState::title();
                self.menu.open(s);
            }
            None if self
                .menu
                .screen()
                .is_some_and(|now| flow_screens.contains(&now)) =>
            {
                self.menu = MenuState::title();
            }
            _ => {}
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

    /// Whether the title's first row reads Continue (a save was loaded) or
    /// New game (a new profile): QA finding 1 (FATE-53). Captures, which
    /// never load a save, keep the default, Continue.
    pub fn set_can_continue(&mut self, loaded: bool) {
        self.data.can_continue = loaded;
    }

    /// The playtest missions, (label, scene id) in story order (FATE-53):
    /// the title lists them under Continue, and finishing one continues
    /// into the next.
    pub fn set_missions(&mut self, rows: Vec<(String, String)>) {
        self.data.missions = rows.iter().map(|(l, _)| l.clone()).collect();
        self.missions = rows;
    }

    /// The mission after the scene `scene`, if it is one of the missions.
    fn next_mission(&self, scene: &str) -> Option<String> {
        let i = self.missions.iter().position(|(_, s)| s == scene)?;
        self.missions.get(i + 1).map(|(_, s)| s.clone())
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
            // FATE-111: the inventory and the garage are one full screen.
            "inventory" => {
                self.open_garage(GarageTab::Inventory);
                return Ok(());
            }
            "garage" => {
                self.open_garage(GarageTab::Vehicle);
                return Ok(());
            }
            // FATE-98: the vehicle roster at the garage pad, and the pick
            // before a run.
            "roster" => {
                self.open_roster(RosterMode::Manage);
                return Ok(());
            }
            "pick" => {
                self.open_roster(RosterMode::Pick {
                    activity: "this run".into(),
                });
                return Ok(());
            }
            // FATE-146: the map, centred on the vehicle.
            "map" => {
                self.menu = MenuState::closed();
                self.map_pending = true;
                return Ok(());
            }
            // FATE-136: the workbench is its own full screen.
            "workbench" => {
                self.open_workbench();
                return Ok(());
            }
            "credits" => Screen::Credits,
            other => return Err(format!("unknown menu screen {other:?}")),
        };
        self.menu = MenuState::closed();
        if screen != Screen::Title && screen != Screen::Pause {
            self.menu.open(Screen::Pause);
        }
        self.menu.open(screen);
        Ok(())
    }

    /// Opens the pause menu if playing (the web loses pointer lock on Esc).
    pub fn pause(&mut self) {
        if !self.menu.is_open()
            && self.garage.is_none()
            && self.roster.is_none()
            && self.workbench.is_none()
        {
            self.menu.open(Screen::Pause);
        }
    }

    /// Whether gameplay owns the mouse (no menu, garage screen or feedback
    /// note open).
    pub fn playing(&self) -> bool {
        !self.menu.is_open()
            && self.map.is_none()
            && !self.map_pending
            && self.garage.is_none()
            && self.roster.is_none()
            && self.workbench.is_none()
            && self.feedback.is_none()
    }

    /// A key changed (`name` as for [`InputState::key`]). While the feedback
    /// note is open, keys edit it instead of playing: Enter saves, Esc
    /// cancels, Backspace deletes.
    pub fn key(&mut self, name: &str, down: bool) {
        // Renaming a garage vehicle: keys type the name; Enter and Esc still
        // reach the roster as Accept and Back.
        if let Some((r, _)) = self.roster.as_mut()
            && r.renaming.is_some()
            && self.feedback.is_none()
        {
            match name {
                "Backspace" if down => r.backspace(),
                "Enter" | "Return" | "Escape" | "Esc" => self.input.key(name, down),
                _ => {}
            }
            return;
        }
        let Some(note) = self.feedback.as_mut() else {
            self.input.key(name, down);
            return;
        };
        if !down {
            return;
        }
        match name {
            "Enter" | "Return" => {
                self.pending_feedback = self.feedback.take();
                self.input.release_all();
            }
            "Escape" | "Esc" => {
                self.feedback = None;
                self.input.release_all();
            }
            "Backspace" => {
                note.pop();
            }
            _ => {}
        }
    }

    /// Whether the feedback note or the roster's rename box is open (keys
    /// type into it).
    pub fn typing(&self) -> bool {
        self.feedback.is_some()
            || self
                .roster
                .as_ref()
                .is_some_and(|(r, _)| r.renaming.is_some())
    }

    /// Text typed (one or more characters), for the feedback note.
    pub fn text(&mut self, s: &str) {
        if let Some(note) = self.feedback.as_mut() {
            fate_ui::feedback::type_into(note, s);
        } else if let Some((r, _)) = self.roster.as_mut() {
            r.type_text(s);
        }
    }

    /// A one-line notice, shown for a few seconds (the same toast as a
    /// saved feedback note). Used by the web client (saves unavailable)
    /// and on continuing into the next mission.
    pub fn notice(&mut self, msg: &str) {
        self.feedback_toast = Some((msg.to_string(), self.time));
    }

    /// The client saved a feedback note to `place`; shows it for a while.
    pub fn feedback_saved(&mut self, place: &str) {
        self.feedback_toast = Some((format!("Feedback saved: {place}"), self.time));
    }

    /// Starts a frame `dt` seconds long: derives actions, opens and closes
    /// menus, and returns the player's input for the demo (if playing).
    pub fn begin(&mut self, dt: f32, forward_mps: f32) -> Option<InputFrame> {
        self.time += dt;
        self.dt = dt;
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
        if self.feedback.is_none() && a.pressed.contains(&Action::Feedback) {
            // F8 opens the note over whatever is on screen.
            self.feedback = Some(String::new());
            self.input.release_all();
            return Some(InputFrame::default());
        }
        if !a.down(Action::Map) {
            self.map_block = false;
        }
        if self.map.is_some() || self.map_pending {
            // The map handles its own keys (FATE-146).
        } else if self.garage.is_some() {
            // The Inventory key closes the screen again.
            if a.tapped.contains(&Action::Inventory) {
                self.garage = None;
            }
        } else if !self.menu.is_open() {
            // In a match, Tab and View hold the scoreboard: no inventory, and
            // the map only from M.
            let in_match = self.activity.is_some();
            if a.pressed.contains(&Action::Pause) {
                self.menu.open(Screen::Pause);
            } else if in_match {
                if a.pressed.contains(&Action::Map) && !a.down(Action::Inventory) {
                    self.map_pending = true;
                }
            } else if a.tapped.contains(&Action::Inventory) {
                // A tap: View is Inventory on a tap and Map on a hold.
                self.open_garage(GarageTab::Vehicle);
            } else if !self.map_block && self.roster.is_none() && fate_ui::map::opens(&a) {
                // M opens the map at once; View only on a hold (FATE-146).
                self.map_pending = true;
            }
        }
        if !self.playing() {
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
        // Rolled over: hold to get back on the wheels.
        if held(Action::SelfRight) {
            f.buttons |= fate_game::self_right::BUTTON_SELF_RIGHT;
        }
        // Interact (hold): scavenge, mission actions, skip a cutscene.
        if held(Action::Interact) {
            f.buttons |= fate_game::scavenge::BUTTON_INTERACT;
        }
        if held(Action::Weapon1) {
            f.buttons |= fate_game::possess::BUTTON_VERB_A;
        }
        if held(Action::Weapon2) {
            f.buttons |= fate_game::possess::BUTTON_VERB_B;
        }
        // The crane (FATE-125): 1 and 2 raise and lower the boom (verbs A and
        // B), 3 and 4 slew it left and right.
        if held(Action::Weapon3) {
            f.buttons |= fate_game::crane::BUTTON_VERB_C;
        }
        if held(Action::Verb4) {
            f.buttons |= fate_game::crane::BUTTON_VERB_D;
        }
        // Weapons (FATE-49): fire the active one; the next-weapon key cycles
        // the mounts. The demo fills in the aim from the camera.
        if held(Action::Fire) {
            f.buttons |= fate_game::weapons::BUTTON_FIRE;
        }
        if a.pressed.contains(&Action::WeaponNext) {
            f.buttons |= fate_game::weapons::BUTTON_WEAPON_NEXT;
        }
        // The alien's abilities (FATE-51): the sim casts on the press.
        if held(Action::AbilityPulse) {
            f.buttons |= fate_game::ability_systems::BUTTON_PULSE;
        }
        if held(Action::AbilitySurge) {
            f.buttons |= fate_game::ability_systems::BUTTON_SURGE;
        }
        if held(Action::Super) {
            f.buttons |= fate_game::ability_systems::BUTTON_SUPER;
        }
        Some(f)
    }

    fn apply_settings(&mut self, s: Settings) {
        self.settings = s;
        (self.save)(&self.settings.to_ron());
    }

    /// Ends the frame: builds the HUD from `demo`, draws HUD and menus into
    /// `f`, and applies menu events.
    pub fn end(&mut self, r: &mut Renderer, f: &mut Frame, demo: &mut Demo) -> Requests {
        self.load_streamed(r);
        let (w, h) = r.size();
        let ppp = self.pixels_per_point.max(0.5);
        self.theme.scale = (h as f32 / ppp) / 1080.0;
        self.hud = if self.demo_hud {
            hud::demo_state(self.time)
        } else {
            demo.hud()
        };
        if let Some(tag) = self.reticle_preview.as_deref() {
            apply_reticle_preview(&mut self.hud, tag);
        }
        let board_open = self.input.actions().down(Action::Inventory)
            || self.activity_preview.as_deref() == Some("held");
        self.activity = match self.activity_preview.as_deref() {
            Some("quarry") => Some(fate_ui::activity::demo_quarry(self.time)),
            Some("brawl") => Some(fate_ui::activity::demo_brawl(self.time, board_open)),
            Some("end") => Some(fate_ui::activity::demo_brawl_end(self.time)),
            Some("board") => Some(fate_ui::activity::demo_brawl(self.time, true)),
            _ => demo.activity_hud(self.time, board_open),
        };
        // On a garage pad (FATE-98): a tap of Interact opens the roster.
        let at_pad = !self.demo_hud && self.playing() && demo.at_garage_pad();
        if at_pad && self.input.actions().tapped.contains(&Action::Interact) {
            self.open_roster(RosterMode::Manage);
        }
        // At a workbench (FATE-136): a tap of Interact opens it.
        let at_bench = !self.demo_hud && !at_pad && self.playing() && demo.at_workbench();
        if at_bench && self.input.actions().tapped.contains(&Action::Interact) {
            self.open_workbench();
        }
        if !self.demo_hud {
            // The possession prompt while the Possess action is held.
            let a = self.input.actions();
            let held = a.hold_progress(Action::Possess, self.settings.hold_time);
            let (target, cooldown_frac, cooldown) = demo.possession_target();
            // Shown while a machine is in range (genre convention: the
            // prompt appears before you press), or while Possess is held.
            if held > 0.0 || target.is_some() {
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
                    cooldown_frac,
                    press: false,
                });
            }
            // Rolled over: how to get back up. It comes before anything else
            // to do, and its cooldown shows when there is nothing else.
            if let Some(s) = demo.self_right()
                && (s.rolled_over || (s.cooldown_s > 0.0 && self.hud.prompt.is_none()))
            {
                self.hud.prompt = Some(hud::Prompt {
                    verb: "Flip upright".into(),
                    target: if s.rolled_over {
                        "Your vehicle rolled over".into()
                    } else {
                        "Ready again soon".into()
                    },
                    button: fate_ui::workbench::prompt(
                        &self.settings,
                        Action::SelfRight,
                        self.input.using_pad,
                    ),
                    progress: s.progress,
                    cooldown: s.cooldown_s,
                    cooldown_frac: s.cooldown_frac,
                    press: false,
                });
            }
            if at_bench && self.hud.prompt.is_none() {
                self.hud.prompt = Some(hud::Prompt {
                    verb: "Workbench".into(),
                    target: "Craft, tune and repair".into(),
                    button: if self.input.using_pad {
                        "X".into()
                    } else {
                        "E".into()
                    },
                    progress: 0.0,
                    cooldown: 0.0,
                    cooldown_frac: 0.0,
                    press: true,
                });
            }
            if at_pad && self.hud.prompt.is_none() {
                self.hud.prompt = Some(hud::Prompt {
                    verb: "Garage".into(),
                    target: "Your vehicles".into(),
                    button: if self.input.using_pad {
                        "X".into()
                    } else {
                        "E".into()
                    },
                    progress: 0.0,
                    cooldown: 0.0,
                    cooldown_frac: 0.0,
                    press: true,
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
        // The current vehicle's silhouette: when the model changes, hide it
        // until the new mask is in. A model without one keeps it hidden; the
        // HUD lists damaged parts instead.
        let d = &mut self.damage;
        if let Some(model) = &self.hud.silhouette_model
            && d.model != *model
        {
            d.model.clone_from(model);
            d.map = None;
            d.waiting = true;
            self.icons.remove("vehicle.damage");
        }
        if d.waiting {
            match silhouette_for(&d.model) {
                Load::Pending => {}
                Load::Missing => d.waiting = false,
                Load::Ready(s) => {
                    d.waiting = false;
                    let img = TextureData {
                        width: s.width,
                        height: s.height,
                        rgba: s.tint(&self.theme, &self.hud.part_nodes),
                        srgb: true,
                    };
                    let id = match d.texture {
                        Some(id) => {
                            r.update_ui_image(id, &img);
                            id
                        }
                        None => *d.texture.insert(r.register_ui_image(&img)),
                    };
                    self.icons.insert("vehicle.damage".to_string(), id);
                    d.shown.clone_from(&self.hud.part_nodes);
                    d.map = Some(s);
                }
            }
        }
        // Repaint the damage silhouette when part health changed.
        if let (Some(s), Some(id)) = (&d.map, d.texture)
            && d.shown != self.hud.part_nodes
        {
            let img = TextureData {
                width: s.width,
                height: s.height,
                rgba: s.tint(&self.theme, &self.hud.part_nodes),
                srgb: true,
            };
            r.update_ui_image(id, &img);
            d.shown.clone_from(&self.hud.part_nodes);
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
        let mut garage_events = Vec::new();
        demo.set_turntable(self.garage.is_some() || self.roster.is_some());
        self.follow_online();
        let online_pick = self.online_pick;
        let online = self.online.as_ref();
        let roster_view = self
            .roster
            .as_ref()
            .map(|(_, mode)| match (online_pick, online, mode) {
                (true, Some(o), RosterMode::Pick { activity }) => o.roster_view(activity),
                _ => demo.roster_view(mode.clone(), self.roster_message.clone()),
            })
            .map(|mut v| {
                v.repair_key = fate_ui::workbench::surge_prompt(&self.settings);
                v
            });
        let mut roster_events = Vec::new();
        let workbench_view = self
            .workbench
            .as_mut()
            .map(|(_, state)| demo.workbench_view(state));
        let mut workbench_events = Vec::new();
        let garage_demo = self.garage_demo;
        let garage_view = self.garage.is_some().then(|| {
            garage_demo
                .then(fate_ui::garage::demo_view)
                .or_else(|| demo.garage_view(self.garage_message.clone()))
                .unwrap_or_else(|| fate_ui::garage::GarageView {
                    name: "No vehicle".into(),
                    message: Some("This scene has no vehicle to work on.".into()),
                    equip_hint: "No vehicle".into(),
                    ..Default::default()
                })
        });
        let garage_view = garage_view.map(|mut v| {
            v.workbench_key = fate_ui::workbench::surge_prompt(&self.settings);
            v
        });
        if let (Some(g), Some(view), Some((key, option, detail))) = (
            self.garage.as_mut(),
            garage_view.as_ref(),
            self.garage_focus.take(),
        ) {
            g.focus_slot(view, &key);
            g.option = option;
            g.detail = detail;
        }
        let map_view = self.map_frame(r, demo);
        let mut map_events = Vec::new();
        let (pad, dt, time) = (self.input.using_pad, self.dt, self.time);
        let actions = self.input.actions().clone();
        let ctx = self.ctx.clone();
        // A cutscene hides the HUD behind its letterbox (FATE-37).
        let mut cinema = demo.cinema.clone();
        cinema.skip_button = if self.input.using_pad { "X" } else { "E" }.into();
        let show_hud = self.show_hud && self.playing() && cinema.letterbox < 0.05;
        let show_cinema = self.show_hud && self.playing();
        // What the activity server tells this player (FATE-60).
        if let Some(net) = demo.net.as_mut() {
            for text in net.play.take_notices() {
                self.notice(&text);
            }
        }
        let can_reuse = !self.menu.is_open()
            && self.garage.is_none()
            && self.roster.is_none()
            && self.workbench.is_none()
            && self.map.is_none()
            && self.feedback.is_none()
            && self.feedback_toast.is_none()
            && self.replay.is_none()
            && self.events.is_empty()
            && raw.events.is_empty()
            && !self.demo_hud
            && self.activity_preview.is_none()
            && self.reticle_preview.is_none()
            && cinema.letterbox < 0.05
            && !self.damage.waiting
            && self.hud.damage_flash <= 0.0
            && self.hud.hits.is_empty()
            && self.hud.nameplates.is_empty()
            && self.hud.cue_markers.is_empty()
            && self.hud.toasts.is_empty()
            && self.hud.feed.is_empty()
            && !show_cinema_active(&cinema);
        let cache_key = can_reuse.then(|| {
            hud_fingerprint(
                w,
                h,
                ppp,
                show_hud,
                self.icons.len(),
                &self.hud,
                self.activity.as_ref(),
            )
        });
        if cache_key.is_some() && cache_key == self.hud_cache_key {
            if demo.take_mission_finished()
                && let Some(next) = self.next_mission(demo.scenario())
            {
                self.notice("Mission complete. Next mission loading…");
                self.requests.scene = Some(next);
            }
            f.ui_reuse(ppp);
            self.input.end_frame();
            self.requests.capture_cursor = self.playing() && demo.playing();
            self.requests.feedback = self.pending_feedback.take();
            return std::mem::take(&mut self.requests);
        }
        self.hud_cache_key = cache_key;
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut replay_events = Vec::new();
        let mut out = ctx.run_pass(raw, |ctx| {
            // The replay viewer is native only: on the web its panel (egui's
            // text edit, drag values, sliders and scroll areas) would add
            // about 130 KB gzip to the wasm for nothing.
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(v) = &self.replay {
                replay_events = fate_ui::replay::draw(ctx, v, &self.theme);
            }
            if show_cinema {
                fate_ui::cinema::draw(ctx, &cinema, &self.theme);
            }
            if let Some(note) = &self.feedback {
                fate_ui::feedback::draw_note(ctx, &self.theme, note, self.time);
            }
            if let Some((msg, at)) = &self.feedback_toast {
                let k = (1.0 - (self.time - at - 3.0) / 1.0).clamp(0.0, 1.0);
                fate_ui::feedback::draw_toast(ctx, &self.theme, msg, k);
            }
            if show_hud && !demo.photo.active {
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
                if let Some(a) = &self.activity {
                    fate_ui::activity::draw(ctx, a, &self.theme, &|id| icons.get(id).copied());
                }
            }
            menu_events =
                self.menu
                    .draw(ctx, &actions, &mut self.settings, &self.data, &self.theme);
            if self.menu.is_open()
                && demo.net.is_none()
                && let Some(clock) = &mut demo.lighting_clock
            {
                clock.controls(ctx);
            }
            if demo.photo.active && !demo.photo.hide_hud {
                egui::Window::new("Photo Mode (F8)")
                    .resizable(false)
                    .collapsible(false)
                    .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, 12.0))
                    .show(ctx, |ui| {
                        ui.add(
                            egui::Slider::new(&mut demo.photo.focal_length_mm, 16.0..=200.0)
                                .text("Focal (mm)")
                                .fixed_decimals(0),
                        );
                        ui.add(
                            egui::Slider::new(&mut demo.photo.f_number, 1.2..=16.0)
                                .text("Aperture (f/)")
                                .fixed_decimals(1),
                        );
                        ui.add(
                            egui::Slider::new(&mut demo.photo.focus_distance_m, 0.5..=100.0)
                                .text("Focus (m)")
                                .logarithmic(true)
                                .fixed_decimals(1),
                        );
                        ui.checkbox(&mut demo.photo.full_frame, "Full Frame (36x24 mm)");
                        ui.checkbox(&mut demo.photo.hide_hud, "Hide HUD (H)");
                        ui.small("Drag: look  |  WASD/QE: move  |  F8: exit");
                    });
            }
            if let (Some(g), Some(view)) = (self.garage.as_mut(), garage_view.as_ref()) {
                let icons = &self.icons;
                garage_events = g.draw(ctx, &actions, view, &self.theme, &|id| {
                    icons.get(id).copied()
                });
            }
            if let (Some((r, _)), Some(view)) = (self.roster.as_mut(), roster_view.as_ref()) {
                let icons = &self.icons;
                roster_events = r.draw(ctx, &actions, view, &self.theme, &|id| {
                    icons.get(id).copied()
                });
            }
            if let (Some((w, _)), Some(view)) = (self.workbench.as_mut(), workbench_view.as_ref()) {
                let icons = &self.icons;
                let keys = fate_ui::workbench::Prompts::new(&self.settings, self.input.using_pad);
                workbench_events = w.draw(ctx, &actions, view, &self.theme, &keys, &|id| {
                    icons.get(id).copied()
                });
            }
            if let (Some(m), Some(view)) = (self.map.as_mut(), map_view.as_ref()) {
                let icons = &self.icons;
                map_events = m.draw(ctx, &actions, pad, dt, time, view, &self.theme, &|id| {
                    icons.get(id).copied()
                });
            }
        });
        self.replay_events = replay_events;
        if map_events.contains(&fate_ui::map::MapEvent::Close) {
            self.map = None;
            self.map_block = true;
            demo.ui_click();
        }
        let workbench_click = !workbench_events.is_empty();
        for e in workbench_events {
            match e {
                WorkbenchEvent::Close => self.workbench = None,
                other => {
                    if let Some((_, state)) = self.workbench.as_mut() {
                        demo.workbench_event(state, &other);
                    }
                }
            }
        }
        let roster_click = roster_events.iter().any(|e| {
            !matches!(
                e,
                RosterEvent::Turn(..) | RosterEvent::Zoom(_) | RosterEvent::Focus(_)
            )
        });
        for e in roster_events {
            match e {
                RosterEvent::Pick(fate_ui::roster::CardId::Owned(id)) if self.online_pick => {
                    if let Some(o) = self.online.as_mut() {
                        match o.queue(id, super::clock_ms()) {
                            Ok(()) => {
                                self.roster = None;
                                self.online_pick = false;
                                self.menu = MenuState::title();
                                self.menu.open(Screen::Queue);
                            }
                            Err(e) => o.message = Some(e),
                        }
                    }
                }
                RosterEvent::Close if self.online_pick => {
                    self.roster = None;
                    self.online_pick = false;
                    self.menu = MenuState::title();
                    self.menu.open(Screen::Online);
                }
                RosterEvent::Turn(y, p) => demo.turn(y, p),
                RosterEvent::Zoom(z) => demo.zoom(z),
                RosterEvent::Close => self.roster = None,
                // The online picker only picks: no repairs or parts from it.
                _ if self.online_pick => {}
                RosterEvent::Parts(_) => {
                    // The vehicle is already on the pad (focused).
                    self.open_garage(GarageTab::Vehicle);
                }
                other => {
                    let picked = matches!(other, RosterEvent::Pick(_));
                    match demo.roster_event(r, &other) {
                        Ok(m) if picked => {
                            // The run starts in the picked vehicle.
                            self.roster = None;
                            self.feedback_toast = Some((m, self.time));
                        }
                        Ok(m) => {
                            if !m.is_empty() {
                                self.roster_message = Some(m);
                            }
                        }
                        Err(e) => self.roster_message = Some(e),
                    }
                }
            }
        }
        // Turning and zooming the turntable are drags, not clicks.
        let garage_click = garage_events.iter().any(|e| {
            matches!(
                e,
                GarageEvent::Equip { .. } | GarageEvent::Close | GarageEvent::Workbench
            )
        });
        for e in garage_events {
            match e {
                GarageEvent::Equip { slot, card } => {
                    self.garage_message = Some(match demo.equip(r, &slot, &card) {
                        Ok(m) => m,
                        Err(e) => format!("Can't fit: {e}"),
                    });
                }
                GarageEvent::Turn(y, p) => demo.turn(y, p),
                GarageEvent::Zoom(z) => demo.zoom(z),
                GarageEvent::Close => self.garage = None,
                GarageEvent::Workbench => self.open_workbench(),
            }
        }
        // The pause menu's Inventory and Garage rows open the full screen.
        match self.menu.screen() {
            Some(Screen::Inventory) => self.open_garage(GarageTab::Inventory),
            Some(Screen::Garage) => self.open_garage(GarageTab::Vehicle),
            _ => {}
        }
        if !menu_events.is_empty() || garage_click || roster_click || workbench_click {
            // A click for every menu or garage action (FATE-39).
            demo.ui_click();
        }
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
                UiEvent::JoinServer => self.requests.join = self.data.join_server.clone(),
                UiEvent::PickActivity(i) => {
                    if let Some(view) = self.online.as_mut().and_then(|o| o.pick_activity(i)) {
                        self.open_roster(view.mode);
                        self.online_pick = true;
                    }
                }
                UiEvent::CancelQueue => {
                    if let Some(o) = self.online.as_mut() {
                        o.cancel();
                    }
                }
                UiEvent::ResultsDone => {
                    if let Some(o) = self.online.as_mut() {
                        o.done();
                    }
                    self.menu = MenuState::title();
                }
                UiEvent::PlayMission(i) => {
                    if let Some((_, scene)) = self.missions.get(i)
                        && scene != demo.scenario()
                    {
                        self.requests.scene = Some(scene.clone());
                    }
                }
                // Continue on a finished mission's save starts the next one.
                UiEvent::Play if demo.mission_complete() == Some(true) => {
                    self.requests.scene = self.next_mission(demo.scenario());
                }
                UiEvent::Play
                | UiEvent::Resume
                | UiEvent::QuitToTitle
                | UiEvent::Craft(_)
                | UiEvent::Fit { .. } => {}
            }
        }
        // Finishing a mission continues into the next (FATE-53).
        if demo.take_mission_finished()
            && let Some(next) = self.next_mission(demo.scenario())
        {
            self.notice("Mission complete. Next mission loading…");
            self.requests.scene = Some(next);
        }
        r.update_ui_textures(&out.textures_delta);
        // Applied: egui asserts (in debug builds) that a dropped delta was handled.
        out.textures_delta.clear();
        let prims = self.ctx.tessellate(out.shapes, ppp);
        f.ui(prims, ppp);
        self.input.end_frame();
        self.requests.capture_cursor = self.playing() && demo.playing();
        self.requests.feedback = self.pending_feedback.take();
        if self
            .feedback_toast
            .as_ref()
            .is_some_and(|(_, at)| self.time - at > 4.0)
        {
            self.feedback_toast = None;
        }
        std::mem::take(&mut self.requests)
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

impl GameUi {
    /// The terrain chart is finished and registered (FATE-146; for
    /// captures).
    pub fn map_charted(&self) -> bool {
        self.chart
            .as_ref()
            .is_some_and(|c| c.done() && self.chart_tex.is_some_and(|(s, _)| s == c.seed))
    }

    /// The open map's frame on the last frame's screen, in points (for
    /// captures that point at markers).
    pub fn map_frame_rect(&self) -> egui::Rect {
        fate_ui::map::frame_rect(self.ctx.content_rect(), &self.theme)
    }

    /// The map's frame (FATE-146): charts a few more terrain rows (more
    /// while the map is open), registers the chart once finished, opens a
    /// requested map, and returns what an open map shows.
    fn map_frame(&mut self, r: &mut Renderer, demo: &Demo) -> Option<fate_ui::map::MapView> {
        use super::map_view::Chart;
        let open = self.map.is_some() || self.map_pending;
        match demo.map_seed() {
            Some(seed) => {
                if self.chart.as_ref().is_none_or(|c| c.seed != seed) {
                    self.chart = Some(Chart::new(seed));
                }
                let c = self.chart.as_mut().expect("chart");
                let budget = if open { 8.0 } else { 1.5 };
                // On the web, within the frame's streaming deadline (FATE-65).
                #[cfg(target_arch = "wasm32")]
                let budget = super::stream_budget(budget);
                if !c.done() && budget > 0.0 {
                    c.step(budget, &super::clock_ms);
                }
                if c.done() && self.chart_tex.is_none_or(|(s, _)| s != seed) {
                    let img = TextureData {
                        width: c.px() as u32,
                        height: c.px() as u32,
                        rgba: c.rgba(),
                        srgb: true,
                    };
                    let id = match self.chart_tex {
                        Some((_, id)) => {
                            r.update_ui_image(id, &img);
                            id
                        }
                        None => r.register_ui_image(&img),
                    };
                    self.chart_tex = Some((seed, id));
                }
            }
            None => self.chart = None,
        }
        if !open {
            return None;
        }
        let mut v = demo.map_view();
        if let Some(c) = &self.chart {
            match self.chart_tex {
                Some((seed, texture)) if seed == c.seed && c.done() => {
                    v.terrain = Some(fate_ui::map::MapTerrain {
                        texture,
                        min: c.min,
                        size_m: c.size_m,
                    });
                }
                _ => v.charting = Some(c.progress()),
            }
        }
        if std::mem::take(&mut self.map_pending) {
            self.menu = MenuState::closed();
            self.map = Some(fate_ui::map::MapScreen::open(&v));
        }
        Some(v)
    }

    /// Registers the streamed UI images that have arrived (FATE-119). The
    /// title shows its plain background until the backdrop is in.
    #[cfg(not(target_arch = "wasm32"))]
    fn load_streamed(&mut self, r: &mut Renderer) {
        for (id, path) in std::mem::take(&mut self.streamed) {
            match super::assets::file(path) {
                super::assets::Fetch::Pending => self.streamed.push((id, path)),
                super::assets::Fetch::Failed => {}
                super::assets::Fetch::Ready(bytes) => match TextureData::from_png(&bytes) {
                    Ok(t) => self.streamed_in(r, id, &t),
                    Err(e) => eprintln!("{path}: {e}"),
                },
            }
        }
    }

    /// Registers the streamed UI images that have arrived (FATE-119), decoding
    /// a few rows a frame (FATE-65). The title shows its plain background
    /// until the backdrop is in.
    #[cfg(target_arch = "wasm32")]
    fn load_streamed(&mut self, r: &mut Renderer) {
        let budget = if self.streamed.is_empty() && self.decoding.is_none() {
            0.0
        } else {
            super::stream_budget(3.0)
        };
        if budget <= 0.0 {
            return;
        }
        let slice = fate_core::Slice::until(super::clock_ms, super::clock_ms() + budget);
        while !slice.over() {
            if let Some((id, path, rows)) = &mut self.decoding {
                match rows.step(&slice) {
                    Ok(None) => return,
                    Ok(Some(t)) => {
                        let id = *id;
                        self.decoding = None;
                        self.streamed_in(r, id, &t);
                    }
                    Err(e) => {
                        tracing::warn!("{path}: {e}");
                        self.decoding = None;
                    }
                }
                continue;
            }
            let mut arrived = None;
            self.streamed.retain(|(id, path)| {
                if arrived.is_some() {
                    return true;
                }
                match super::assets::file(path) {
                    super::assets::Fetch::Pending => true,
                    super::assets::Fetch::Failed => false,
                    super::assets::Fetch::Ready(bytes) => {
                        arrived = Some((*id, *path, bytes));
                        false
                    }
                }
            });
            let Some((id, path, bytes)) = arrived else {
                return;
            };
            match fate_render::textures::PngRows::new(bytes.to_vec()) {
                Ok(rows) => self.decoding = Some((id, path, rows)),
                // One it cannot take in rows, such as an interlaced PNG.
                Err(_) => match TextureData::from_png(&bytes) {
                    Ok(t) => self.streamed_in(r, id, &t),
                    Err(e) => tracing::warn!("{path}: {e}"),
                },
            }
        }
    }

    fn streamed_in(&mut self, r: &mut Renderer, id: &str, t: &TextureData) {
        let tex = r.register_ui_image(t);
        self.icons.insert(id.to_string(), tex);
        if id == "ui.title_bg" {
            self.data.backdrop = Some(tex);
        }
    }
}

/// The panel grain, made here rather than downloaded.
fn panel_grain() -> TextureData {
    TextureData {
        width: fate_core::grain::SIZE,
        height: fate_core::grain::SIZE,
        rgba: fate_core::grain::rgba(),
        srgb: true,
    }
}

/// Applies a deterministic reticle/nameplate preview state for 1:1 readability
/// captures (`?hud=reticle_<state>[_sky|_ground]`).
fn apply_reticle_preview(hud: &mut hud::HudState, tag: &str) {
    let base = tag
        .strip_prefix("reticle_")
        .unwrap_or(tag)
        .trim_end_matches("_sky")
        .trim_end_matches("_ground");
    hud.reticle = fate_ui::reticle::ReticleState {
        id: "mg_balanced".into(),
        aligned: true,
        ..Default::default()
    };
    hud.nameplates.clear();
    hud.hits.clear();
    match base {
        "idle" => {}
        "lock" => {
            hud.reticle.locked = true;
            hud.reticle.spread_rad = 0.008;
        }
        "reload" => {
            hud.reticle.reload = Some(0.62);
        }
        "overheat" => {
            hud.reticle.overheat_lock = true;
            hud.reticle.heat = 1.0;
        }
        "oor" => {
            hud.reticle.id = "rocket".into();
            hud.reticle.shortfall_frac = Some(0.75);
        }
        "nameplate" => {
            hud.reticle.locked = true;
            hud.nameplates.push(hud::EnemyNameplate {
                at: (0.5, 0.45),
                name: "HOLLOW SCOUT".into(),
                tier: 2,
                elite: false,
                frac: 0.64,
                alpha: 1.0,
                killed: false,
            });
            hud.hits.push(hud::HitNumber {
                at: (0.48, 0.51),
                value: 24,
                crit: false,
                age: 0.14,
                drift_x: -0.012,
            });
            hud.hits.push(hud::HitNumber {
                at: (0.525, 0.49),
                value: 48,
                crit: true,
                age: 0.18,
                drift_x: 0.014,
            });
        }
        _ => {}
    }
}

/// Whether cinema overlays (letterbox, subtitle, skip, or hint) are active.
fn show_cinema_active(c: &fate_ui::cinema::CinemaState) -> bool {
    c.letterbox > 0.001 || c.subtitle.is_some() || c.skip.is_some() || c.hint.is_some()
}

/// Computes a fast, allocation-free fingerprint of the visible HUD and
/// activity HUD state so unchanged frames skip egui layout/tessellation.
fn hud_fingerprint(
    w: u32,
    h: u32,
    ppp: f32,
    show_hud: bool,
    icons_len: usize,
    hud: &hud::HudState,
    activity: Option<&fate_ui::activity::ActivityHud>,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut s = std::collections::hash_map::DefaultHasher::new();
    w.hash(&mut s);
    h.hash(&mut s);
    ppp.to_bits().hash(&mut s);
    show_hud.hash(&mut s);
    icons_len.hash(&mut s);
    if !show_hud {
        return s.finish();
    }
    let q = |v: f32, scale: f32| (v * scale).round() as i32;
    q(hud.speed_kmh, 1.0).hash(&mut s);
    hud.gear.hash(&mut s);
    q(hud.rpm, 0.02).hash(&mut s);
    q(hud.rpm_max, 0.02).hash(&mut s);
    q(hud.charge, 200.0).hash(&mut s);
    q(hud.heat, 200.0).hash(&mut s);
    hud.limp.hash(&mut s);
    hud.cell_empty.hash(&mut s);
    q(hud.charge_kwh, 10.0).hash(&mut s);
    hud.range_km.map(|r| q(r, 1.0)).hash(&mut s);
    hud.charging.hash(&mut s);
    q(hud.heading, 100.0).hash(&mut s);
    q(hud.radar_range, 1.0).hash(&mut s);
    hud.blips.len().hash(&mut s);
    for b in &hud.blips {
        q(b.dx, 2.0).hash(&mut s);
        q(b.dz, 2.0).hash(&mut s);
        std::mem::discriminant(&b.kind).hash(&mut s);
    }
    hud.objective.hash(&mut s);
    hud.waypoint
        .map(|(b, d)| (q(b, 100.0), q(d, 1.0)))
        .hash(&mut s);
    q(hud.integrity, 200.0).hash(&mut s);
    q(hud.shield, 200.0).hash(&mut s);
    hud.parts.len().hash(&mut s);
    for p in &hud.parts {
        p.name.hash(&mut s);
        q(p.frac, 100.0).hash(&mut s);
    }
    hud.part_nodes.len().hash(&mut s);
    hud.silhouette_model.hash(&mut s);
    q(hud.super_charge, 200.0).hash(&mut s);
    for a in &hud.abilities {
        a.name.hash(&mut s);
        q(a.charge, 100.0).hash(&mut s);
    }
    hud.active_weapon.hash(&mut s);
    hud.weapons.len().hash(&mut s);
    for wep in &hud.weapons {
        wep.name.hash(&mut s);
        wep.mag.hash(&mut s);
        wep.reserve.hash(&mut s);
        q(wep.heat, 100.0).hash(&mut s);
        wep.reload.map(|v| q(v, 100.0)).hash(&mut s);
    }
    hud.boss
        .as_ref()
        .map(|b| (&b.name, q(b.frac, 200.0), b.segments, b.elite))
        .hash(&mut s);
    hud.reticle.id.hash(&mut s);
    q(hud.reticle.spread_rad, 200.0).hash(&mut s);
    q(hud.reticle.heat, 100.0).hash(&mut s);
    hud.reticle.reload.map(|v| q(v, 100.0)).hash(&mut s);
    hud.reticle.overheat_lock.hash(&mut s);
    hud.reticle.locked.hash(&mut s);
    hud.reticle.aligned.hash(&mut s);
    hud.reticle.blocked.hash(&mut s);
    hud.prompt
        .as_ref()
        .map(|p| {
            (
                &p.verb,
                &p.target,
                &p.button,
                q(p.progress, 100.0),
                q(p.cooldown, 10.0),
                p.press,
            )
        })
        .hash(&mut s);
    hud.scavenge.map(|v| q(v, 100.0)).hash(&mut s);
    if let Some(a) = activity {
        1u8.hash(&mut s);
        a.title.hash(&mut s);
        (a.phase as u8).hash(&mut s);
        a.seconds_left.map(|t| t.ceil() as i32).hash(&mut s);
        a.to_win.hash(&mut s);
        a.quota.hash(&mut s);
        a.my_score.hash(&mut s);
        a.board_open.hash(&mut s);
        a.result.hash(&mut s);
        a.result_good.hash(&mut s);
        a.teams.len().hash(&mut s);
        for t in &a.teams {
            t.score.hash(&mut s);
        }
        a.feed.len().hash(&mut s);
        if a.board_open {
            for r in &a.board {
                r.score.hash(&mut s);
                r.kills.hash(&mut s);
                r.deaths.hash(&mut s);
            }
        }
        if let Some(w) = &a.wave {
            w.started.hash(&mut s);
            w.next_in_s.map(|v| v.ceil() as i32).hash(&mut s);
            w.alive.hash(&mut s);
            w.warning.hash(&mut s);
            if w.warning {
                // Warning pulses with time: redraw at ~15 Hz while pulsing.
                q(a.time, 15.0).hash(&mut s);
            }
        }
    }
    s.finish()
}

/// The icon PNGs compiled in, by id.
pub fn icon_files() -> &'static [(&'static str, &'static [u8])] {
    icons::ALL
}

#[path = "icons.rs"]
pub mod icons;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grain_made_here_is_the_files() {
        let file = TextureData::from_png(include_bytes!("../../../assets/ui/panel_grain.png"))
            .expect("decodes");
        let made = panel_grain();
        assert_eq!((made.width, made.height), (file.width, file.height));
        assert_eq!(made.srgb, file.srgb);
        assert!(made.rgba == file.rgba, "run fate-tools docs-gen");
    }
}
