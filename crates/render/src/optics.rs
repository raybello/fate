//! Cinema camera optics: physical sensor constants, thin-lens Circle of
//! Confusion (CoC) math, per-mode optical presets, damped-spring focus
//! tracking, and smooth 0.3 s preset blending.
//!
//! ## Thin-lens Circle of Confusion
//!
//! Given focal length $f$, f-number $N$, focus distance $S_1$, and pixel depth
//! $S_2$ (all in millimetres):
//!
//! $$\text{CoC}_{\text{mm}} = \left|\frac{f^2}{N\,(S_1 - f)} \cdot \frac{S_2 - S_1}{S_2}\right|$$
//!
//! Converted to pixels across horizontal render resolution $W_{\text{px}}$ and
//! sensor width $W_{\text{sensor}}$:
//!
//! $$\text{CoC}_{\text{px}} = \frac{\text{CoC}_{\text{mm}}}{W_{\text{sensor}}} \cdot W_{\text{px}}$$

/// Reference horizontal width (1080p) at which mode `max_coc_px` values are authored.
pub const REF_WIDTH_PX: f32 = 1920.0;

/// Today's gameplay vertical FOV (60°), matched at the default gameplay focal length.
pub const GAMEPLAY_REF_FOV_Y_DEG: f32 = 60.0;

/// Default blend duration when switching camera modes, seconds.
pub const MODE_BLEND_S: f32 = 0.3;

use crate::Camera;
use fate_core::{Quat, Vec3};

/// Physical camera sensor dimensions in millimetres.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Sensor {
    /// Active sensor width, mm.
    pub width_mm: f32,
    /// Active sensor height, mm.
    pub height_mm: f32,
}

impl Sensor {
    /// Super 35 cinema standard (24.89 × 18.66 mm), Fate's engine-wide default.
    pub const SUPER_35: Self = Self {
        width_mm: 24.89,
        height_mm: 18.66,
    };

    /// Full Frame 35 mm still/cinema standard (36.0 × 24.0 mm) option.
    pub const FULL_FRAME: Self = Self {
        width_mm: 36.0,
        height_mm: 24.0,
    };
}

impl Default for Sensor {
    fn default() -> Self {
        Self::SUPER_35
    }
}

/// Camera optics mode, matching the owner's cinema optics table.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum OpticsMode {
    /// Active gameplay (chase, orbit, first-person): deep focus, DoF off or minimal.
    #[default]
    Gameplay,
    /// Dialogue / over-the-shoulder framing: medium telephoto, moderate bokeh.
    Dialogue,
    /// Cutscenes / cinematics: fast cinema primes, rich bokeh.
    Cutscene,
    /// Photo mode: full 16–200 mm focal length and f/1.2–f/16 aperture range.
    Photo,
}

impl OpticsMode {
    /// Lower-case name for logs and UI.
    pub fn name(self) -> &'static str {
        match self {
            Self::Gameplay => "gameplay",
            Self::Dialogue => "dialogue",
            Self::Cutscene => "cutscene",
            Self::Photo => "photo",
        }
    }
}

/// Optical parameters for a camera mode.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct OpticsPreset {
    /// Sensor format (Super 35 by default).
    pub sensor: Sensor,
    /// Focal length, mm.
    pub focal_length_mm: f32,
    /// Aperture f-number (e.g. `2.0` for f/2.0, `8.0` for f/8).
    pub f_number: f32,
    /// Maximum blur radius (CoC) at 1080p, pixels. Scaled with render width.
    pub max_coc_px_1080p: f32,
    /// Hard upper CoC clamp as a fraction of screen width (`0.015..=0.03`).
    pub hard_clamp_pct: f32,
    /// Foreground (near-field) CoC multiplier (`0.0..=1.0`). Kept low
    /// (`0.0..=0.3`) in gameplay so own vehicle, weapon and HUD never blur.
    pub near_field_mult: f32,
    /// Whether the DoF shader pass is enabled for this mode.
    pub dof_enabled: bool,
    /// Focus distance spring speed (rad/s, typically `4.0..=8.0`).
    pub focus_spring_speed: f32,
    /// Focus distance dead zone, metres (prevents background breathing).
    pub focus_dead_zone_m: f32,
    /// Whether FOV is calibrated to match today's 60° gameplay vertical FOV at
    /// the gameplay reference focal length (`28 mm` on Super 35).
    pub match_gameplay_fov: bool,
}

impl OpticsPreset {
    /// Returns the authored preset for `mode`.
    pub fn for_mode(mode: OpticsMode) -> Self {
        match mode {
            OpticsMode::Gameplay => Self {
                sensor: Sensor::SUPER_35,
                focal_length_mm: 28.0,
                f_number: 8.0,
                max_coc_px_1080p: 2.0,
                hard_clamp_pct: 0.015,
                near_field_mult: 0.1,
                dof_enabled: false,
                focus_spring_speed: 6.0,
                focus_dead_zone_m: 0.25,
                match_gameplay_fov: true,
            },
            OpticsMode::Dialogue => Self {
                sensor: Sensor::SUPER_35,
                focal_length_mm: 48.0,
                f_number: 3.2,
                max_coc_px_1080p: 12.0,
                hard_clamp_pct: 0.02,
                near_field_mult: 0.5,
                dof_enabled: true,
                focus_spring_speed: 5.5,
                focus_dead_zone_m: 0.15,
                match_gameplay_fov: false,
            },
            OpticsMode::Cutscene => Self {
                sensor: Sensor::SUPER_35,
                focal_length_mm: 50.0,
                f_number: 2.0,
                max_coc_px_1080p: 32.0,
                hard_clamp_pct: 0.025,
                near_field_mult: 0.85,
                dof_enabled: true,
                focus_spring_speed: 5.0,
                focus_dead_zone_m: 0.10,
                match_gameplay_fov: false,
            },
            OpticsMode::Photo => Self {
                sensor: Sensor::SUPER_35,
                focal_length_mm: 50.0,
                f_number: 2.0,
                max_coc_px_1080p: 48.0,
                hard_clamp_pct: 0.03,
                near_field_mult: 1.0,
                dof_enabled: true,
                focus_spring_speed: 8.0,
                focus_dead_zone_m: 0.05,
                match_gameplay_fov: false,
            },
        }
    }

    /// Linearly interpolates between two presets by `t` in `0..=1`.
    pub fn lerp(a: Self, b: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |x: f32, y: f32| x + (y - x) * t;
        Self {
            sensor: Sensor {
                width_mm: mix(a.sensor.width_mm, b.sensor.width_mm),
                height_mm: mix(a.sensor.height_mm, b.sensor.height_mm),
            },
            focal_length_mm: mix(a.focal_length_mm, b.focal_length_mm),
            f_number: mix(a.f_number, b.f_number),
            max_coc_px_1080p: mix(a.max_coc_px_1080p, b.max_coc_px_1080p),
            hard_clamp_pct: mix(a.hard_clamp_pct, b.hard_clamp_pct),
            near_field_mult: mix(a.near_field_mult, b.near_field_mult),
            dof_enabled: if t < 0.5 {
                a.dof_enabled
            } else {
                b.dof_enabled
            } || (a.dof_enabled && b.dof_enabled),
            focus_spring_speed: mix(a.focus_spring_speed, b.focus_spring_speed),
            focus_dead_zone_m: mix(a.focus_dead_zone_m, b.focus_dead_zone_m),
            match_gameplay_fov: if t < 0.5 {
                a.match_gameplay_fov
            } else {
                b.match_gameplay_fov
            },
        }
    }

    /// Effective maximum blur radius in pixels at `render_width_px`, respecting
    /// both the mode's resolution-scaled cap and the hard screen-width % clamp.
    pub fn max_coc_px(&self, render_width_px: u32) -> f32 {
        let w = render_width_px.max(1) as f32;
        let scaled = self.max_coc_px_1080p * (w / REF_WIDTH_PX);
        let hard = w * self.hard_clamp_pct.clamp(0.005, 0.05);
        scaled.min(hard).max(0.0)
    }

    /// Vertical field of view in radians derived from focal length, sensor
    /// width, and viewport aspect ratio (`width / height`).
    pub fn fov_y(&self, aspect: f32) -> f32 {
        if self.match_gameplay_fov {
            gameplay_matched_fov_y(self.focal_length_mm, self.sensor, aspect)
        } else {
            physical_fov_y(self.focal_length_mm, self.sensor, aspect)
        }
    }
}

impl Default for OpticsPreset {
    fn default() -> Self {
        Self::for_mode(OpticsMode::Gameplay)
    }
}

/// Physical vertical FOV in radians for a rectilinear lens of `focal_mm` on a
/// sensor of width `sensor.width_mm` cropped to `aspect = width / height`.
pub fn physical_fov_y(focal_mm: f32, sensor: Sensor, aspect: f32) -> f32 {
    let f = focal_mm.max(1.0);
    let active_h = sensor.width_mm / aspect.max(0.1);
    2.0 * (active_h / (2.0 * f)).atan()
}

/// Gameplay-calibrated vertical FOV in radians: scales the effective sensor
/// width so that the default gameplay focal length (28 mm on Super 35 at 16:9)
/// matches Fate's 60° vertical gameplay FOV while preserving pinhole zoom
/// proportionality (`tan(fov/2) ∝ 1 / focal_mm`).
pub fn gameplay_matched_fov_y(focal_mm: f32, sensor: Sensor, aspect: f32) -> f32 {
    let ref_aspect = 16.0 / 9.0;
    let ref_tan = (GAMEPLAY_REF_FOV_Y_DEG.to_radians() * 0.5).tan();
    // Calibrated effective sensor width at 16:9 for 28 mm Super 35 = 60° vertical.
    let scale = (2.0 * 28.0 * ref_aspect * ref_tan) / Sensor::SUPER_35.width_mm;
    let f = focal_mm.max(1.0);
    let active_h = (sensor.width_mm * scale) / aspect.max(0.1);
    (2.0 * (active_h / (2.0 * f)).atan()).clamp(10f32.to_radians(), 110f32.to_radians())
}

/// Exact thin-lens Circle of Confusion diameter in millimetres:
///
/// `CoC_mm = | f^2 / (N * (S1 - f)) * (S2 - S1) / S2 |`
///
/// All distances (`focal_mm`, `focus_mm`, `depth_mm`) are in millimetres.
pub fn coc_mm(focal_mm: f32, f_number: f32, focus_mm: f32, depth_mm: f32) -> f32 {
    let f = focal_mm.max(1.0);
    let n = f_number.max(0.5);
    let s1 = focus_mm.max(f + 1.0);
    let s2 = depth_mm.max(1.0);
    let lens_factor = (f * f) / (n * (s1 - f));
    (lens_factor * (s2 - s1) / s2).abs()
}

/// Signed Circle of Confusion in pixels (`< 0` foreground / near field,
/// `> 0` background / far field), applying `near_field_mult` to foreground
/// pixels and clamping to `preset.max_coc_px(render_width_px)`.
pub fn signed_coc_px(
    preset: &OpticsPreset,
    focus_m: f32,
    depth_m: f32,
    render_width_px: u32,
) -> f32 {
    let focus_mm = (focus_m * 1000.0).max(preset.focal_length_mm + 1.0);
    let depth_mm = (depth_m * 1000.0).max(1.0);
    let raw_mm = coc_mm(preset.focal_length_mm, preset.f_number, focus_mm, depth_mm);
    let mut px = (raw_mm / preset.sensor.width_mm.max(1.0)) * render_width_px.max(1) as f32;
    let max_px = preset.max_coc_px(render_width_px);
    if depth_mm < focus_mm {
        px *= preset.near_field_mult.clamp(0.0, 1.0);
        -px.min(max_px)
    } else {
        px.min(max_px)
    }
}

/// Per-frame camera optics controller: blends presets over `0.3 s` on mode
/// switches and tracks focus distance through a critically damped spring with
/// a dead zone so the background never breathes.
#[derive(Clone, Debug)]
pub struct OpticsController {
    mode: OpticsMode,
    from: OpticsPreset,
    to: OpticsPreset,
    blend_t: f32,
    blend_duration_s: f32,
    /// Current spring-smoothed focus distance, metres.
    focus_m: f32,
    /// Focus spring velocity, m/s.
    focus_vel: f32,
    /// Target focus distance before spring/dead-zone, metres.
    target_focus_m: f32,
    /// Manual photo-mode override when in [`OpticsMode::Photo`].
    photo_override: OpticsPreset,
}

impl Default for OpticsController {
    fn default() -> Self {
        let p = OpticsPreset::for_mode(OpticsMode::Gameplay);
        Self {
            mode: OpticsMode::Gameplay,
            from: p,
            to: p,
            blend_t: 1.0,
            blend_duration_s: MODE_BLEND_S,
            focus_m: 12.0,
            focus_vel: 0.0,
            target_focus_m: 12.0,
            photo_override: OpticsPreset::for_mode(OpticsMode::Photo),
        }
    }
}

impl OpticsController {
    /// Active target camera optics mode.
    pub fn mode(&self) -> OpticsMode {
        self.mode
    }

    /// Switches to `mode`, blending smoothly from the current optical state
    /// over `0.3 s`.
    pub fn set_mode(&mut self, mode: OpticsMode) {
        if self.mode == mode {
            return;
        }
        self.from = self.current();
        self.mode = mode;
        self.to = if mode == OpticsMode::Photo {
            self.photo_override
        } else {
            OpticsPreset::for_mode(mode)
        };
        self.blend_t = 0.0;
    }

    /// Immediately sets `mode` with no transition blend (useful for captures
    /// and cut transitions).
    pub fn snap_mode(&mut self, mode: OpticsMode) {
        self.mode = mode;
        let p = if mode == OpticsMode::Photo {
            self.photo_override
        } else {
            OpticsPreset::for_mode(mode)
        };
        self.from = p;
        self.to = p;
        self.blend_t = 1.0;
    }

    /// Mutable access to photo-mode sliders (`focal_length_mm`, `f_number`,
    /// `sensor`, etc.). Takes effect immediately when in [`OpticsMode::Photo`].
    pub fn photo_preset_mut(&mut self) -> &mut OpticsPreset {
        &mut self.photo_override
    }

    /// Sets the desired focus distance in metres (e.g. distance to player
    /// vehicle, dialogue subject, or photo-mode focus slider).
    pub fn set_focus_target(&mut self, distance_m: f32) {
        self.target_focus_m = distance_m.clamp(0.3, 500.0);
    }

    /// Immediately snaps the focus spring to `distance_m` (no lag).
    pub fn snap_focus(&mut self, distance_m: f32) {
        let d = distance_m.clamp(0.3, 500.0);
        self.focus_m = d;
        self.target_focus_m = d;
        self.focus_vel = 0.0;
    }

    /// Current smoothed focus distance, metres.
    pub fn focus_distance_m(&self) -> f32 {
        self.focus_m
    }

    /// Current blended optical preset for this frame.
    pub fn current(&self) -> OpticsPreset {
        if self.mode == OpticsMode::Photo && self.blend_t >= 1.0 {
            return self.photo_override;
        }
        // Smoothstep easing across the 0.3 s mode blend.
        let t = self.blend_t.clamp(0.0, 1.0);
        let smooth = t * t * (3.0 - 2.0 * t);
        let to = if self.mode == OpticsMode::Photo {
            self.photo_override
        } else {
            self.to
        };
        OpticsPreset::lerp(self.from, to, smooth)
    }

    /// Advances the preset blend and critically-damped focus spring by `dt` s.
    pub fn update(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        if dt <= 0.0 {
            return;
        }
        if self.blend_t < 1.0 {
            self.blend_t = (self.blend_t + dt / self.blend_duration_s.max(1e-3)).min(1.0);
        }
        let p = self.current();
        let diff = self.target_focus_m - self.focus_m;
        if diff.abs() <= p.focus_dead_zone_m {
            // Inside dead zone: gently damp residual velocity so background never breathes.
            self.focus_vel *= (-dt * p.focus_spring_speed * 2.0).exp();
            return;
        }
        // Critically damped spring: x'' + 2*w*x' + w^2*(x - target) = 0
        let w = p.focus_spring_speed.clamp(1.0, 20.0);
        let exp = (-w * dt).exp();
        let x0 = self.focus_m - self.target_focus_m;
        let v0 = self.focus_vel;
        let x1 = (x0 + (v0 + w * x0) * dt) * exp;
        let v1 = (v0 - (v0 + w * x0) * w * dt) * exp;
        self.focus_m = (self.target_focus_m + x1).clamp(0.3, 500.0);
        self.focus_vel = v1;
    }
}

/// Interactive Photo Mode state: free camera, 16–200 mm focal length slider,
/// f/1.2–f/16 aperture slider, focus distance slider, sensor format switch,
/// and hide-HUD toggle.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PhotoMode {
    /// Whether Photo Mode is active.
    pub active: bool,
    /// Hide all HUD and Photo Mode controls for clean screenshots.
    pub hide_hud: bool,
    /// Free-camera eye position in metres.
    pub eye: Vec3,
    /// Free-camera yaw about +Y (radians, 0 looks along −Z).
    pub yaw: f32,
    /// Free-camera pitch above horizon (radians, clamped to ±88°).
    pub pitch: f32,
    /// Free-camera translation speed, m/s.
    pub move_speed_mps: f32,
    /// Lens focal length, 16–200 mm.
    pub focal_length_mm: f32,
    /// Aperture f-number, f/1.2–f/16.
    pub f_number: f32,
    /// Focus plane distance, metres.
    pub focus_distance_m: f32,
    /// `false` = Super 35 (24.89 × 18.66 mm), `true` = Full Frame (36 × 24 mm).
    pub full_frame: bool,
}

impl Default for PhotoMode {
    fn default() -> Self {
        Self {
            active: false,
            hide_hud: false,
            eye: Vec3::new(0.0, 3.0, 10.0),
            yaw: 0.0,
            pitch: -0.15,
            move_speed_mps: 10.0,
            focal_length_mm: 50.0,
            f_number: 2.0,
            focus_distance_m: 10.0,
            full_frame: false,
        }
    }
}

impl PhotoMode {
    /// Enters Photo Mode from the current camera pose.
    pub fn enter(&mut self, from: Camera) {
        self.active = true;
        self.hide_hud = false;
        self.eye = from.eye;
        let dir = (from.target - from.eye).normalize_or(Vec3::NEG_Z);
        self.yaw = (-dir.x).atan2(-dir.z);
        self.pitch = dir.y.clamp(-0.999, 0.999).asin();
        self.focus_distance_m = (from.target - from.eye).length().clamp(1.0, 100.0);
    }

    /// Exits Photo Mode.
    pub fn exit(&mut self) {
        self.active = false;
        self.hide_hud = false;
    }

    /// Rotates the free camera by `(dyaw, dpitch)` radians.
    pub fn rotate(&mut self, dyaw: f32, dpitch: f32) {
        let limit = 88f32.to_radians();
        self.yaw += dyaw;
        self.pitch = (self.pitch + dpitch).clamp(-limit, limit);
    }

    /// Moves the free camera along its local forward, right, and world-up axes.
    pub fn move_local(&mut self, forward: f32, right: f32, up: f32, dt: f32) {
        let rot = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch);
        let fwd = rot * Vec3::NEG_Z;
        let rt = rot * Vec3::X;
        let delta =
            (fwd * forward + rt * right + Vec3::Y * up) * (self.move_speed_mps * dt.max(0.0));
        self.eye += delta;
    }

    /// Active sensor format.
    pub fn sensor(&self) -> Sensor {
        if self.full_frame {
            Sensor::FULL_FRAME
        } else {
            Sensor::SUPER_35
        }
    }

    /// Builds a [`Camera`] matching the free-camera pose and optical FOV.
    pub fn camera(&self, aspect: f32) -> Camera {
        let rot = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch);
        let fwd = rot * Vec3::NEG_Z;
        let mut c = Camera::look_at(self.eye, self.eye + fwd * self.focus_distance_m.max(1.0));
        c.fov_y = physical_fov_y(
            self.focal_length_mm.clamp(16.0, 200.0),
            self.sensor(),
            aspect,
        );
        c
    }

    /// Synchronises Photo Mode sliders into the renderer's [`OpticsController`].
    pub fn apply_to_optics(&self, ctrl: &mut OpticsController) {
        let p = ctrl.photo_preset_mut();
        p.sensor = self.sensor();
        p.focal_length_mm = self.focal_length_mm.clamp(16.0, 200.0);
        p.f_number = self.f_number.clamp(1.2, 16.0);
        p.dof_enabled = true;
        ctrl.set_mode(OpticsMode::Photo);
        ctrl.set_focus_target(self.focus_distance_m.clamp(0.5, 200.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thin_lens_coc_matches_hand_computed_values() {
        // Cutscene: f = 50 mm, N = f/2.0, S1 = 5 m (5000 mm), S2 = 20 m (20000 mm)
        // CoC_mm = |2500 / (2 * 4950) * (15000 / 20000)| = 2500 / 9900 * 0.75 = 0.18939394 mm
        // At 1920 px on Super 35 (24.89 mm): 0.18939394 / 24.89 * 1920 = 14.6097 px
        let mm = coc_mm(50.0, 2.0, 5000.0, 20_000.0);
        assert!((mm - 0.189_393_94).abs() < 1e-5, "got {mm}");
        let cutscene = OpticsPreset::for_mode(OpticsMode::Cutscene);
        let px = signed_coc_px(&cutscene, 5.0, 20.0, 1920);
        assert!((px - 14.6097).abs() < 0.02, "got {px}");

        // Gameplay: f = 28 mm, N = f/8.0, S1 = 10 m, S2 = 100 m
        // CoC_mm = |784 / (8 * 9972) * 0.9| = 0.0088448 mm -> 0.682 px at 1080p
        let g_mm = coc_mm(28.0, 8.0, 10_000.0, 100_000.0);
        assert!((g_mm - 0.008_844_8).abs() < 1e-5, "got {g_mm}");
        let gameplay = OpticsPreset::for_mode(OpticsMode::Gameplay);
        let g_px = signed_coc_px(&gameplay, 10.0, 100.0, 1920);
        assert!((g_px - 0.6823).abs() < 0.02, "got {g_px}");

        // Photo mode portrait: f = 85 mm, N = f/1.4, S1 = 4 m, S2 = 40 m
        // CoC_mm = |7225 / (1.4 * 3915) * 0.9| = 1.18637 mm -> 91.52 px, clamped to 48 px
        let p_mm = coc_mm(85.0, 1.4, 4000.0, 40_000.0);
        assert!((p_mm - 1.186_37).abs() < 1e-4, "got {p_mm}");
        let mut photo = OpticsPreset::for_mode(OpticsMode::Photo);
        photo.focal_length_mm = 85.0;
        photo.f_number = 1.4;
        let p_px = signed_coc_px(&photo, 4.0, 40.0, 1920);
        assert!((p_px - 48.0).abs() < 1e-3, "clamped to max_coc_px: {p_px}");

        // In-focus plane has zero CoC.
        assert_eq!(coc_mm(50.0, 2.0, 5000.0, 5000.0), 0.0);
    }

    #[test]
    fn near_field_multiplier_protects_foreground_in_gameplay() {
        let gameplay = OpticsPreset::for_mode(OpticsMode::Gameplay);
        let near_px = signed_coc_px(&gameplay, 10.0, 2.0, 1920);
        assert!(near_px < 0.0, "foreground CoC is negative: {near_px}");
        // Near-field multiplier 0.1 keeps foreground blur tiny (< 0.5 px).
        assert!(near_px.abs() < 0.5, "got {near_px}");
    }

    #[test]
    fn gameplay_fov_matches_60_degrees_and_zooms_optically() {
        let gameplay = OpticsPreset::for_mode(OpticsMode::Gameplay);
        let fov = gameplay.fov_y(16.0 / 9.0).to_degrees();
        assert!((fov - 60.0).abs() < 1e-3, "expected 60 deg, got {fov}");

        let wide = gameplay_matched_fov_y(24.0, Sensor::SUPER_35, 16.0 / 9.0);
        let tight = gameplay_matched_fov_y(35.0, Sensor::SUPER_35, 16.0 / 9.0);
        assert!(wide > gameplay.fov_y(16.0 / 9.0) && gameplay.fov_y(16.0 / 9.0) > tight);
    }

    #[test]
    fn mode_blends_over_0_3s_and_focus_spring_respects_dead_zone() {
        let mut ctrl = OpticsController::default();
        ctrl.snap_focus(10.0);
        // Tiny change inside 0.25 m dead zone does not move focus.
        ctrl.set_focus_target(10.1);
        for _ in 0..30 {
            ctrl.update(1.0 / 60.0);
        }
        assert!((ctrl.focus_distance_m() - 10.0).abs() < 1e-4);

        // Large change moves smoothly to target via critically damped spring.
        ctrl.set_focus_target(25.0);
        ctrl.update(0.05);
        assert!(ctrl.focus_distance_m() > 10.0 && ctrl.focus_distance_m() < 25.0);
        for _ in 0..120 {
            ctrl.update(1.0 / 60.0);
        }
        assert!((ctrl.focus_distance_m() - 25.0).abs() < 0.3);

        // Mode switch blends over 0.3 s (stepped at 60 Hz).
        ctrl.set_mode(OpticsMode::Cutscene);
        for _ in 0..9 {
            ctrl.update(1.0 / 60.0);
        }
        let mid = ctrl.current();
        assert!(mid.focal_length_mm > 30.0 && mid.focal_length_mm < 48.0);
        for _ in 0..12 {
            ctrl.update(1.0 / 60.0);
        }
        let end = ctrl.current();
        assert!((end.focal_length_mm - 50.0).abs() < 1e-3);
    }

    #[test]
    fn photo_mode_free_camera_and_optics_sliders_work() {
        let mut photo = PhotoMode::default();
        let start = Camera::look_at(Vec3::new(0.0, 2.0, 10.0), Vec3::new(0.0, 2.0, 0.0));
        photo.enter(start);
        assert!(photo.active);
        assert!((photo.focus_distance_m - 10.0).abs() < 1e-3);
        photo.move_local(1.0, 0.0, 0.0, 0.5);
        assert!(
            (photo.eye.z - 5.0).abs() < 1e-3,
            "moved forward 5 m: {:?}",
            photo.eye
        );

        photo.focal_length_mm = 85.0;
        photo.f_number = 1.4;
        let mut ctrl = OpticsController::default();
        photo.apply_to_optics(&mut ctrl);
        ctrl.snap_mode(OpticsMode::Photo);
        let p = ctrl.current();
        assert!((p.focal_length_mm - 85.0).abs() < 1e-3);
        assert!((p.f_number - 1.4).abs() < 1e-3);
    }
}
