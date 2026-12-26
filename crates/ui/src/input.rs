//! Device-independent input (FATE-38): keyboard, mouse and gamepad events in,
//! action states out. The client turns action states into the replayable
//! `InputFrame` (it owns the game's button bits).
//!
//! Each frame: feed events with the `key`, `mouse`, `wheel`, `pad_button` and
//! `pad_axis` methods, call [`InputState::update`] once with the frame time,
//! read [`InputState::actions`], then [`InputState::end_frame`].

use std::collections::{BTreeMap, BTreeSet};

use crate::settings::{Action, Input, MouseButton, PadAxis, PadButton, Settings, Sign, Wheel};

/// Removes the dead zone and rescales the rest to 0..1.
pub fn dead_zone(v: f32, dz: f32) -> f32 {
    let a = v.abs();
    if a <= dz {
        return 0.0;
    }
    (((a - dz) / (1.0 - dz)).min(1.0)).copysign(v)
}

/// The steering response curve: `sign(x) · |x|^curve`.
pub fn curve(v: f32, exponent: f32) -> f32 {
    v.abs().powf(exponent).copysign(v)
}

/// Every action's state this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionState {
    /// Analogue value 0..1 (digital inputs give 0 or 1).
    pub value: BTreeMap<Action, f32>,
    /// Went down this frame.
    pub pressed: BTreeSet<Action>,
    /// Went up this frame.
    pub released: BTreeSet<Action>,
    /// Held long enough to count as a hold, this frame (fires once).
    pub held_long: BTreeSet<Action>,
    /// Released before the hold time: a tap.
    pub tapped: BTreeSet<Action>,
    /// How long each held action has been down, s.
    pub hold: BTreeMap<Action, f32>,
    /// Steering −1..1 after dead zone, curve and keyboard ramp.
    pub steer: f32,
    /// Throttle 0..1.
    pub throttle: f32,
    /// Brake 0..1.
    pub brake: f32,
    /// Camera yaw and pitch change this frame, radians.
    pub look: (f32, f32),
}

impl ActionState {
    /// Whether `a` is down.
    pub fn down(&self, a: Action) -> bool {
        self.value.get(&a).copied().unwrap_or(0.0) > 0.5
    }

    /// How far a hold has progressed, 0..1, for prompts.
    pub fn hold_progress(&self, a: Action, hold_time: f32) -> f32 {
        (self.hold.get(&a).copied().unwrap_or(0.0) / hold_time).min(1.0)
    }
}

/// Raw device state plus the derived actions.
#[derive(Clone, Debug, Default)]
pub struct InputState {
    keys: BTreeSet<String>,
    mouse: BTreeSet<MouseButton>,
    wheel: Vec<Wheel>,
    pad_buttons: BTreeSet<PadButton>,
    axes: BTreeMap<PadAxis, f32>,
    mouse_delta: (f32, f32),
    key_steer: f32,
    prev: BTreeMap<Action, f32>,
    hold: BTreeMap<Action, f32>,
    long_fired: BTreeSet<Action>,
    actions: ActionState,
    /// While set, the next input pressed is captured for rebinding instead
    /// of driving actions.
    capturing: bool,
    captured: Option<Input>,
    /// Whether the last input came from a gamepad (for button prompts).
    pub using_pad: bool,
}

impl InputState {
    /// A key went down (`true`) or up, by winit logical key name.
    pub fn key(&mut self, name: &str, down: bool) {
        let name = normalise_key(name);
        if down {
            if self.capturing && !self.keys.contains(&name) {
                self.captured = Some(Input::Key(name.clone()));
            }
            self.keys.insert(name);
        } else {
            self.keys.remove(&name);
        }
        self.using_pad = false;
    }

    /// A mouse button changed.
    pub fn mouse(&mut self, b: MouseButton, down: bool) {
        if down {
            if self.capturing {
                self.captured = Some(Input::Mouse(b));
            }
            self.mouse.insert(b);
        } else {
            self.mouse.remove(&b);
        }
        self.using_pad = false;
    }

    /// The mouse moved by `(dx, dy)` pixels (pointer locked).
    pub fn mouse_motion(&mut self, dx: f32, dy: f32) {
        self.mouse_delta.0 += dx;
        self.mouse_delta.1 += dy;
    }

    /// A wheel notch.
    pub fn wheel(&mut self, w: Wheel) {
        if self.capturing {
            self.captured = Some(Input::Wheel(w));
        }
        self.wheel.push(w);
        self.using_pad = false;
    }

    /// A gamepad button changed.
    pub fn pad_button(&mut self, b: PadButton, down: bool) {
        if down {
            if self.capturing {
                self.captured = Some(Input::Pad(b));
            }
            self.pad_buttons.insert(b);
            self.using_pad = true;
        } else {
            self.pad_buttons.remove(&b);
        }
    }

    /// A gamepad axis moved (sticks −1..1, triggers 0..1).
    pub fn pad_axis(&mut self, a: PadAxis, v: f32) {
        if self.capturing && v.abs() > 0.6 && self.axes.get(&a).is_none_or(|o| o.abs() <= 0.6) {
            let s = if v > 0.0 {
                Sign::Positive
            } else {
                Sign::Negative
            };
            self.captured = Some(Input::Axis(a, s));
        }
        if v.abs() > 0.3 {
            self.using_pad = true;
        }
        self.axes.insert(a, v);
    }

    /// Starts capturing the next input for a rebind.
    pub fn begin_capture(&mut self) {
        self.capturing = true;
        self.captured = None;
    }

    /// The captured input, which ends the capture.
    pub fn take_captured(&mut self) -> Option<Input> {
        let c = self.captured.take();
        if c.is_some() {
            self.capturing = false;
        }
        c
    }

    /// Whether a rebind capture is running.
    pub fn capturing(&self) -> bool {
        self.capturing
    }

    fn input_value(&self, i: &Input, s: &Settings) -> f32 {
        match i {
            Input::Key(k) => f32::from(u8::from(self.keys.contains(k))),
            Input::Mouse(b) => f32::from(u8::from(self.mouse.contains(b))),
            Input::Wheel(w) => f32::from(u8::from(self.wheel.contains(w))),
            Input::Pad(b) => f32::from(u8::from(self.pad_buttons.contains(b))),
            Input::Axis(a, sign) => {
                let v = self.axes.get(a).copied().unwrap_or(0.0);
                let trigger = matches!(a, PadAxis::LeftTrigger | PadAxis::RightTrigger);
                let dz = if trigger {
                    s.trigger_dead_zone
                } else {
                    s.stick_dead_zone
                };
                let v = dead_zone(v, dz);
                match sign {
                    Sign::Positive => v.max(0.0),
                    Sign::Negative => (-v).max(0.0),
                }
            }
        }
    }

    /// Derives the actions for this frame, `dt` seconds long.
    pub fn update(&mut self, s: &Settings, dt: f32) {
        let mut st = ActionState::default();
        if self.capturing {
            // No actions while waiting for a rebind, but track what is held,
            // so the key that ends the capture is not a fresh press after it.
            for b in &s.bindings {
                let v = b
                    .inputs
                    .iter()
                    .map(|i| self.input_value(i, s))
                    .fold(0.0, f32::max);
                self.prev.insert(b.action, v);
            }
            self.hold.clear();
            self.long_fired.clear();
            self.actions = st;
            return;
        }
        for b in &s.bindings {
            let v = b
                .inputs
                .iter()
                .map(|i| self.input_value(i, s))
                .fold(0.0, f32::max);
            st.value.insert(b.action, v);
            let was = self.prev.get(&b.action).copied().unwrap_or(0.0) > 0.5;
            let is = v > 0.5;
            if is && !was {
                st.pressed.insert(b.action);
            }
            if !is && was {
                st.released.insert(b.action);
                let h = self.hold.get(&b.action).copied().unwrap_or(0.0);
                if h < s.hold_time {
                    st.tapped.insert(b.action);
                }
            }
            if is {
                let h = self.hold.entry(b.action).or_insert(0.0);
                *h += dt;
                if *h >= s.hold_time && self.long_fired.insert(b.action) {
                    st.held_long.insert(b.action);
                }
            } else {
                self.hold.remove(&b.action);
                self.long_fired.remove(&b.action);
            }
        }
        st.hold = self.hold.clone();
        // Steering: analogue sticks through the curve; keys ramp.
        let key_dir = {
            let digital = |a: Action| {
                s.inputs(a)
                    .iter()
                    .filter(|i| !matches!(i, Input::Axis(..)))
                    .any(|i| self.input_value(i, s) > 0.5)
            };
            f32::from(u8::from(digital(Action::SteerRight)))
                - f32::from(u8::from(digital(Action::SteerLeft)))
        };
        let ramp = dt / s.key_steer_ramp_s;
        self.key_steer = if key_dir == 0.0 {
            0.0
        } else {
            (self.key_steer + key_dir * ramp).clamp(-1.0, 1.0)
        };
        let stick = {
            let analog = |a: Action| {
                s.inputs(a)
                    .iter()
                    .filter(|i| matches!(i, Input::Axis(..)))
                    .map(|i| self.input_value(i, s))
                    .fold(0.0, f32::max)
            };
            analog(Action::SteerRight) - analog(Action::SteerLeft)
        };
        st.steer = if stick.abs() > self.key_steer.abs() {
            curve(stick, s.steer_curve)
        } else {
            self.key_steer
        };
        st.throttle = st.value.get(&Action::Throttle).copied().unwrap_or(0.0);
        st.brake = st.value.get(&Action::Brake).copied().unwrap_or(0.0);
        // Camera: mouse pixels plus stick rate.
        let v = |a: Action| st.value.get(&a).copied().unwrap_or(0.0);
        let inv = if s.invert_y { -1.0 } else { 1.0 };
        st.look = (
            -self.mouse_delta.0 * s.mouse_sensitivity
                + (v(Action::LookLeft) - v(Action::LookRight)) * s.stick_look_speed * dt,
            (-self.mouse_delta.1 * s.mouse_sensitivity
                + (v(Action::LookUp) - v(Action::LookDown)) * s.stick_look_speed * dt)
                * inv,
        );
        self.prev = st.value.clone();
        self.actions = st;
    }

    /// This frame's actions.
    pub fn actions(&self) -> &ActionState {
        &self.actions
    }

    /// Clears per-frame input (wheel notches, mouse motion).
    pub fn end_frame(&mut self) {
        self.wheel.clear();
        self.mouse_delta = (0.0, 0.0);
    }

    /// Releases everything (focus lost).
    pub fn release_all(&mut self) {
        self.keys.clear();
        self.mouse.clear();
        self.pad_buttons.clear();
        self.axes.clear();
    }
}

/// winit and the browser name some keys differently; one name each.
fn normalise_key(k: &str) -> String {
    match k {
        " " | "Spacebar" => "Space".into(),
        "Esc" => "Escape".into(),
        "Up" => "ArrowUp".into(),
        "Down" => "ArrowDown".into(),
        "Left" => "ArrowLeft".into(),
        "Right" => "ArrowRight".into(),
        "Return" => "Enter".into(),
        k if k.chars().count() == 1 => k.to_uppercase(),
        k => k.to_string(),
    }
}

/// What the driving controls ask for, before the game's button bits: the
/// client builds the `InputFrame` from this. Brake turns into reverse below
/// `reverse_below_mps`, so "S" or LT both brake and reverse, as in 06b §18.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct DriveIntent {
    /// −1 (full reverse) to 1.
    pub throttle: f32,
    /// 0..1.
    pub brake: f32,
    /// −1 (left) to 1 (right).
    pub steer: f32,
    /// Handbrake held.
    pub handbrake: bool,
    /// Shift up pressed this frame.
    pub shift_up: bool,
    /// Shift down pressed this frame.
    pub shift_down: bool,
}

/// Below this forward speed, braking reverses, m/s.
pub const REVERSE_BELOW_MPS: f32 = 0.8;

impl DriveIntent {
    /// The intent from this frame's actions and the vehicle's forward speed.
    pub fn from_actions(a: &ActionState, forward_mps: f32) -> Self {
        let (throttle, brake) =
            if a.brake > 0.0 && a.throttle <= 0.0 && forward_mps < REVERSE_BELOW_MPS {
                (-a.brake, 0.0)
            } else {
                (a.throttle, a.brake)
            };
        Self {
            throttle,
            brake,
            steer: a.steer,
            handbrake: a.down(Action::Handbrake),
            shift_up: a.pressed.contains(&Action::ShiftUp),
            shift_down: a.pressed.contains(&Action::ShiftDown),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn dead_zones_and_curves() {
        assert_eq!(dead_zone(0.1, 0.12), 0.0);
        assert!((dead_zone(1.0, 0.12) - 1.0).abs() < 1e-6);
        assert!((dead_zone(-0.56, 0.12) + 0.5).abs() < 1e-5);
        assert!((curve(0.5, 2.0) - 0.25).abs() < 1e-6);
        assert!((curve(-0.5, 2.0) + 0.25).abs() < 1e-6);
    }

    #[test]
    fn keyboard_drives_and_steering_ramps() {
        let s = Settings::default();
        let mut i = InputState::default();
        i.key("w", true);
        i.key("d", true);
        i.update(&s, DT);
        assert_eq!(i.actions().throttle, 1.0);
        let first = i.actions().steer;
        assert!(first > 0.0 && first < 0.2, "{first}");
        for _ in 0..20 {
            i.update(&s, DT);
        }
        assert_eq!(i.actions().steer, 1.0);
        i.key("d", false);
        i.update(&s, DT);
        assert_eq!(i.actions().steer, 0.0);
    }

    #[test]
    fn gamepad_triggers_sticks_and_dead_zones() {
        let s = Settings::default();
        let mut i = InputState::default();
        i.pad_axis(PadAxis::RightTrigger, 0.02);
        i.pad_axis(PadAxis::LeftX, -0.05);
        i.update(&s, DT);
        assert_eq!(i.actions().throttle, 0.0);
        assert_eq!(i.actions().steer, 0.0);
        i.pad_axis(PadAxis::RightTrigger, 1.0);
        i.pad_axis(PadAxis::LeftX, -1.0);
        i.update(&s, DT);
        assert_eq!(i.actions().throttle, 1.0);
        assert!((i.actions().steer + 1.0).abs() < 1e-6);
        assert!(i.using_pad);
    }

    #[test]
    fn hold_and_tap_split_one_button() {
        let s = Settings::default();
        let mut i = InputState::default();
        // A tap of Y: weapon next, no possess.
        i.pad_button(PadButton::North, true);
        i.update(&s, DT);
        i.pad_button(PadButton::North, false);
        i.update(&s, DT);
        assert!(i.actions().tapped.contains(&Action::Possess));
        assert!(i.actions().tapped.contains(&Action::WeaponNext));
        // A hold: possess fires once after hold_time.
        i.pad_button(PadButton::North, true);
        let mut fired = 0;
        for _ in 0..60 {
            i.update(&s, DT);
            fired += usize::from(i.actions().held_long.contains(&Action::Possess));
        }
        assert_eq!(fired, 1);
    }

    #[test]
    fn braking_reverses_only_when_stopped() {
        let s = Settings::default();
        let mut i = InputState::default();
        i.key("s", true);
        i.update(&s, DT);
        let moving = DriveIntent::from_actions(i.actions(), 10.0);
        assert_eq!((moving.throttle, moving.brake), (0.0, 1.0));
        let stopped = DriveIntent::from_actions(i.actions(), 0.1);
        assert_eq!((stopped.throttle, stopped.brake), (-1.0, 0.0));
    }

    #[test]
    fn capture_takes_the_next_input_and_suspends_actions() {
        let s = Settings::default();
        let mut i = InputState::default();
        i.begin_capture();
        i.key("k", true);
        i.update(&s, DT);
        assert!(i.actions().value.is_empty());
        assert_eq!(i.take_captured(), Some(Input::Key("K".into())));
        assert!(!i.capturing());
    }

    #[test]
    fn the_key_that_ends_a_capture_is_not_a_press_after_it() {
        // Rebinding to Enter must not also press MenuAccept next frame
        // (which would start another rebind).
        let s = Settings::default();
        let mut i = InputState::default();
        i.begin_capture();
        i.key("Enter", true);
        i.update(&s, DT);
        assert_eq!(i.take_captured(), Some(Input::Key("Enter".into())));
        i.end_frame();
        i.update(&s, DT);
        assert!(!i.actions().pressed.contains(&Action::MenuAccept));
        i.key("Enter", false);
        i.end_frame();
        i.update(&s, DT);
        i.key("Enter", true);
        i.end_frame();
        i.update(&s, DT);
        assert!(
            i.actions().pressed.contains(&Action::MenuAccept),
            "a new press counts"
        );
    }

    #[test]
    fn mouse_look_and_invert() {
        let mut s = Settings::default();
        let mut i = InputState::default();
        i.mouse_motion(10.0, 10.0);
        i.update(&s, DT);
        let (yaw, pitch) = i.actions().look;
        assert!(yaw < 0.0 && pitch < 0.0);
        i.end_frame();
        s.invert_y = true;
        i.mouse_motion(0.0, 10.0);
        i.update(&s, DT);
        assert!(i.actions().look.1 > 0.0);
    }
}
