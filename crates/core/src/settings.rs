//! Player settings and bindings (FATE-38): `data/settings.ron` compiled in as
//! the defaults; the player's copy (save/settings.ron natively, localStorage
//! on the web) overrides it.

use crate::visual::PresetId;
use serde::{Deserialize, Serialize};

/// Everything the player can bind.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Action {
    /// Accelerate (an axis).
    Throttle,
    /// Brake, then reverse when stopped (an axis).
    Brake,
    /// Steer left (an axis).
    SteerLeft,
    /// Steer right (an axis).
    SteerRight,
    /// Handbrake (held).
    Handbrake,
    /// Shift up (manual gearbox).
    ShiftUp,
    /// Shift down (manual gearbox).
    ShiftDown,
    /// Interact or scavenge (hold).
    Interact,
    /// Possess a machine (hold).
    Possess,
    /// Put a rolled-over vehicle back on its wheels (hold).
    SelfRight,
    /// Select the primary weapon.
    Weapon1,
    /// Select the special weapon.
    Weapon2,
    /// Select the heavy weapon.
    Weapon3,
    /// A possessed machine's fourth verb (the crane slews right, FATE-125).
    Verb4,
    /// Next weapon (wheel, or a tap of gamepad Y).
    WeaponNext,
    /// Previous weapon.
    WeaponPrev,
    /// Fire the selected weapon.
    Fire,
    /// The Pulse ability.
    AbilityPulse,
    /// The Surge ability.
    AbilitySurge,
    /// The super.
    Super,
    /// Camera left (an axis).
    LookLeft,
    /// Camera right (an axis).
    LookRight,
    /// Camera up (an axis).
    LookUp,
    /// Camera down (an axis).
    LookDown,
    /// Open the map.
    Map,
    /// Open the inventory.
    Inventory,
    /// Pause.
    Pause,
    /// Switch camera mode.
    Camera,
    /// Write a playtest feedback note (FATE-116).
    Feedback,
    /// Menu focus up.
    MenuUp,
    /// Menu focus down.
    MenuDown,
    /// Menu focus left (or decrease a slider).
    MenuLeft,
    /// Menu focus right (or increase a slider).
    MenuRight,
    /// Activate the focused item.
    MenuAccept,
    /// Back out of a menu.
    MenuBack,
}

impl Action {
    /// Actions shown on the controls screen and rebinding page, in order.
    pub const PLAYER: [Action; 29] = [
        Action::Throttle,
        Action::Brake,
        Action::SteerLeft,
        Action::SteerRight,
        Action::Handbrake,
        Action::ShiftUp,
        Action::ShiftDown,
        Action::Interact,
        Action::Possess,
        Action::SelfRight,
        Action::Weapon1,
        Action::Weapon2,
        Action::Weapon3,
        Action::Verb4,
        Action::WeaponNext,
        Action::WeaponPrev,
        Action::Fire,
        Action::AbilityPulse,
        Action::AbilitySurge,
        Action::Super,
        Action::LookLeft,
        Action::LookRight,
        Action::LookUp,
        Action::LookDown,
        Action::Map,
        Action::Inventory,
        Action::Pause,
        Action::Camera,
        Action::Feedback,
    ];

    /// Display name.
    pub fn label(self) -> &'static str {
        match self {
            Action::Throttle => "Throttle",
            Action::Brake => "Brake / reverse",
            Action::SteerLeft => "Steer left",
            Action::SteerRight => "Steer right",
            Action::Handbrake => "Handbrake",
            Action::ShiftUp => "Shift up",
            Action::ShiftDown => "Shift down",
            Action::Interact => "Interact / scavenge (hold)",
            Action::Possess => "Possess (hold)",
            Action::SelfRight => "Flip upright (hold)",
            Action::Weapon1 => "Primary weapon",
            Action::Weapon2 => "Special weapon",
            Action::Weapon3 => "Heavy weapon",
            Action::Verb4 => "Machine verb 4",
            Action::WeaponNext => "Next weapon",
            Action::WeaponPrev => "Previous weapon",
            Action::Fire => "Fire",
            Action::AbilityPulse => "Pulse",
            Action::AbilitySurge => "Surge",
            Action::Super => "Super",
            Action::LookLeft => "Look left",
            Action::LookRight => "Look right",
            Action::LookUp => "Look up",
            Action::LookDown => "Look down",
            Action::Map => "Map",
            Action::Inventory => "Inventory",
            Action::Pause => "Pause",
            Action::Camera => "Camera mode",
            Action::Feedback => "Feedback note",
            Action::MenuUp => "Menu up",
            Action::MenuDown => "Menu down",
            Action::MenuLeft => "Menu left",
            Action::MenuRight => "Menu right",
            Action::MenuAccept => "Menu accept",
            Action::MenuBack => "Menu back",
        }
    }
}

/// Mouse buttons.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MouseButton {
    /// Left.
    Left,
    /// Right.
    Right,
    /// Middle.
    Middle,
}

/// Wheel directions.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Wheel {
    /// Away from the player.
    Up,
    /// Towards the player.
    Down,
}

/// Gamepad buttons, by position (standard mapping).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PadButton {
    /// A / Cross.
    South,
    /// B / Circle.
    East,
    /// X / Square.
    West,
    /// Y / Triangle.
    North,
    /// LB / L1.
    LeftBumper,
    /// RB / R1.
    RightBumper,
    /// View / Select / Share.
    View,
    /// Menu / Start / Options.
    Menu,
    /// Left stick press.
    LeftStick,
    /// Right stick press.
    RightStick,
    /// D-pad up.
    DPadUp,
    /// D-pad down.
    DPadDown,
    /// D-pad left.
    DPadLeft,
    /// D-pad right.
    DPadRight,
}

/// Gamepad axes; triggers run 0..1, sticks −1..1 (down and right positive).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PadAxis {
    /// Left stick horizontal.
    LeftX,
    /// Left stick vertical.
    LeftY,
    /// Right stick horizontal.
    RightX,
    /// Right stick vertical.
    RightY,
    /// LT / L2.
    LeftTrigger,
    /// RT / R2.
    RightTrigger,
}

/// Which half of an axis.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Sign {
    /// Positive values.
    Positive,
    /// Negative values.
    Negative,
}

/// One physical input.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Input {
    /// A key, by winit's logical key name.
    Key(String),
    /// A mouse button.
    Mouse(MouseButton),
    /// A wheel notch.
    Wheel(Wheel),
    /// A gamepad button.
    Pad(PadButton),
    /// Half of a gamepad axis.
    Axis(PadAxis, Sign),
}

impl Input {
    /// Short display name, for the controls screen.
    pub fn label(&self) -> String {
        match self {
            Input::Key(k) => k.clone(),
            Input::Mouse(b) => format!("Mouse {b:?}"),
            Input::Wheel(w) => format!("Wheel {w:?}"),
            Input::Pad(b) => format!("{b:?}"),
            Input::Axis(a, s) => format!(
                "{a:?}{}",
                match s {
                    Sign::Positive => "+",
                    Sign::Negative => "-",
                }
            ),
        }
    }

    /// Whether this is a gamepad input.
    pub fn is_pad(&self) -> bool {
        matches!(self, Input::Pad(_) | Input::Axis(..))
    }
}

/// One action's inputs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// The action.
    pub action: Action,
    /// Its inputs; any one triggers it.
    pub inputs: Vec<Input>,
}

/// The whole settings file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// File format version.
    pub version: u32,
    /// Bindings.
    pub bindings: Vec<Binding>,
    /// Hold time for hold actions, s.
    pub hold_time: f32,
    /// Stick dead zone, 0..1.
    pub stick_dead_zone: f32,
    /// Trigger dead zone, 0..1.
    pub trigger_dead_zone: f32,
    /// Steering response exponent.
    pub steer_curve: f32,
    /// Keyboard steering ramp to full lock, s.
    pub key_steer_ramp_s: f32,
    /// Radians per mouse pixel.
    pub mouse_sensitivity: f32,
    /// Radians per second at full stick.
    pub stick_look_speed: f32,
    /// Invert the camera's vertical axis.
    pub invert_y: bool,
    /// Graphics preset.
    pub graphics: PresetId,
    /// Master volume, 0..1.
    pub master_volume: f32,
    /// Music volume, 0..1.
    pub music_volume: f32,
    /// Effects volume, 0..1.
    pub effects_volume: f32,
}

/// `data/settings.ron`, compiled in.
pub const DEFAULT_SETTINGS: &str = include_str!("../../../data/settings.ron");

impl Default for Settings {
    fn default() -> Self {
        Self::parse(DEFAULT_SETTINGS).expect("data/settings.ron is valid")
    }
}

impl Settings {
    /// Parses and validates a settings file. Actions missing from it (an
    /// older file) take their default bindings.
    pub fn parse(src: &str) -> Result<Self, String> {
        let mut s: Settings = ron::from_str(src).map_err(|e| e.to_string())?;
        if s.version != 1 {
            return Err(format!("unsupported version {}", s.version));
        }
        for v in [s.stick_dead_zone, s.trigger_dead_zone] {
            if !(0.0..0.9).contains(&v) {
                return Err("dead zones must be 0 to 0.9".into());
            }
        }
        if s.steer_curve < 1.0 || s.hold_time <= 0.0 || s.key_steer_ramp_s <= 0.0 {
            return Err("steer_curve must be at least 1, times positive".into());
        }
        if src != DEFAULT_SETTINGS {
            let defaults = Self::default();
            for b in defaults.bindings {
                if !s.bindings.iter().any(|x| x.action == b.action) {
                    s.bindings.push(b);
                }
            }
        }
        Ok(s)
    }

    /// Serialises for saving.
    pub fn to_ron(&self) -> String {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .expect("settings serialise")
    }

    /// The inputs bound to `a`.
    pub fn inputs(&self, a: Action) -> &[Input] {
        self.bindings
            .iter()
            .find(|b| b.action == a)
            .map_or(&[], |b| b.inputs.as_slice())
    }

    /// Rebinds `a`: `input` replaces the action's input of the same kind
    /// (keyboard and mouse, or gamepad), keeping the other kind's.
    pub fn rebind(&mut self, a: Action, input: Input) {
        let pad = input.is_pad();
        match self.bindings.iter_mut().find(|b| b.action == a) {
            Some(b) => {
                if let Some(i) = b.inputs.iter().position(|x| x.is_pad() == pad) {
                    b.inputs[i] = input;
                    // Drop further inputs of the same kind: one per kind.
                    let mut seen = false;
                    b.inputs.retain(|x| {
                        if x.is_pad() != pad {
                            return true;
                        }
                        let keep = !seen;
                        seen = true;
                        keep
                    });
                } else {
                    b.inputs.push(input);
                }
            }
            None => self.bindings.push(Binding {
                action: a,
                inputs: vec![input],
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse_and_bind_the_spec_table() {
        let s = Settings::default();
        assert_eq!(s.inputs(Action::Throttle)[0], Input::Key("W".into()));
        assert!(
            s.inputs(Action::Throttle)
                .contains(&Input::Axis(PadAxis::RightTrigger, Sign::Positive))
        );
        assert!(
            s.inputs(Action::Handbrake)
                .contains(&Input::Pad(PadButton::South))
        );
        assert!(s.inputs(Action::Possess).contains(&Input::Key("F".into())));
        for a in Action::PLAYER {
            assert!(!s.inputs(a).is_empty(), "{a:?} has no binding");
        }
    }

    #[test]
    fn a_rebinding_round_trips_through_the_saved_file() {
        let mut s = Settings::default();
        s.rebind(Action::Handbrake, Input::Key("B".into()));
        s.invert_y = true;
        let back = Settings::parse(&s.to_ron()).unwrap();
        assert_eq!(
            back.inputs(Action::Handbrake),
            &[Input::Key("B".into()), Input::Pad(PadButton::South)]
        );
        assert!(back.invert_y);
    }

    #[test]
    fn older_files_gain_new_actions() {
        let mut s = Settings::default();
        s.bindings.retain(|b| b.action != Action::Super);
        let back = Settings::parse(&s.to_ron()).unwrap();
        assert!(!back.inputs(Action::Super).is_empty());
        assert!(Settings::parse(&s.to_ron().replace("hold_time", "hold_tim")).is_err());
    }
}
