//! Post-processing frame graph, physically-based bloom settings, and
//! automatic GPU-timed quality tier selection.
//!
//! The post stack runs between the HDR scene pass and presentation:
//!
//! ```text
//! HDR scene ─> [impact frame] ─> bloom (Karis prefilter, 13-tap down ×n, tent up ×n)
//!            ─> tone map (energy-conserving bloom mix, ACES, sRGB)
//!            ─> custom post slot (registered effects, LDR ping-pong)
//!            ─> present (FXAA + overlay + UI)
//! ```
//!
//! Each active stage is timed independently via [`crate::RenderStats::gpu_ms`]
//! and fed into [`QualityGovernor`] when [`PostConfig::auto_quality`] is on,
//! keeping the full post stack within the 60 fps GPU budget (1.5 ms desktop,
//! 2.5 ms web at 1080p).

use fate_core::visual::{GraphicsTable, PresetId};

/// Desktop reference post-stack GPU budget at 1080p, milliseconds.
pub const DESKTOP_POST_BUDGET_MS: f32 = 1.5;

/// Web (WebGPU / playtest laptop) post-stack GPU budget at 1080p, milliseconds.
pub const WEB_POST_BUDGET_MS: f32 = 2.5;

/// Target frame GPU ceiling for 60 fps with headroom, milliseconds.
pub const FRAME_60FPS_HEADROOM_MS: f32 = 14.5;

/// Quality tier for the post-processing stack.
///
/// Chosen from the active [`PresetId`] and optionally adjusted at runtime by
/// [`QualityGovernor`] from measured GPU timestamps.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PostQuality {
    /// Minimal cost: 3-mip bloom (or off when disabled), no heavy filters.
    Low,
    /// Balanced 60 fps default: 5-mip physically-based bloom.
    Medium,
    /// Full quality: 6-mip physically-based bloom and full-precision filters.
    High,
}

impl PostQuality {
    /// Maps a graphics preset to its matching post quality tier.
    pub fn from_preset(preset: PresetId) -> Self {
        match preset {
            PresetId::Low => Self::Low,
            PresetId::Medium => Self::Medium,
            PresetId::High => Self::High,
        }
    }

    /// One tier cheaper, if not already [`Self::Low`].
    pub fn step_down(self) -> Option<Self> {
        match self {
            Self::High => Some(Self::Medium),
            Self::Medium => Some(Self::Low),
            Self::Low => None,
        }
    }

    /// One tier richer, if not already [`Self::High`].
    pub fn step_up(self) -> Option<Self> {
        match self {
            Self::Low => Some(Self::Medium),
            Self::Medium => Some(Self::High),
            Self::High => None,
        }
    }

    /// Lower-case name for logs and JSON reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// Physically-based, energy-conserving bloom settings.
///
/// Uses a COD:AW 13-tap downsample chain with Karis average on the prefilter
/// pass to suppress sub-pixel fireflies, followed by a 9-tap tent upsample
/// chain. Threshold-free (`threshold == 0.0`) on HDR with a soft highlight
/// knee and energy-conserving mix (`mix(scene, bloom_avg, scatter)`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BloomSettings {
    /// Whether the bloom chain runs.
    pub enabled: bool,
    /// Optional luminance threshold (linear HDR); `0.0` is threshold-free.
    pub threshold: f32,
    /// Soft knee width around `threshold` (0..1).
    pub knee: f32,
    /// Energy-conserving scatter mix factor (`0.0..1.0`, typically `0.04..0.10`).
    pub scatter: f32,
    /// Tent upsample filter radius in source texels (typically `1.0`).
    pub radius: f32,
    /// Maximum mip levels in the downsample/upsample chain (1..=6).
    pub max_mips: usize,
    /// Optional subtle lens dirt modulation on bloom (0 = off).
    pub dirt_intensity: f32,
    /// Upper radiance clamp in the prefilter to prevent NaN/firefly explosions.
    pub firefly_clamp: f32,
}

impl BloomSettings {
    /// Default physically-based bloom settings for `quality`, seeded from
    /// `data/graphics.ron`.
    pub fn for_quality(quality: PostQuality, bloom_on: bool) -> Self {
        let table = GraphicsTable::builtin();
        let max_mips = match quality {
            PostQuality::Low => 3,
            PostQuality::Medium => 5,
            PostQuality::High => 6,
        };
        Self {
            enabled: bloom_on,
            threshold: table.bloom_threshold.max(0.0),
            knee: table.bloom_knee.clamp(0.0, 1.0),
            scatter: table.bloom_intensity.clamp(0.0, 1.0),
            radius: 1.0,
            max_mips,
            dirt_intensity: 0.0,
            firefly_clamp: 64.0,
        }
    }

    /// Number of active mip levels clamped to what the render targets have.
    pub fn active_mips(&self, available: usize) -> usize {
        if !self.enabled || available == 0 {
            return 0;
        }
        self.max_mips.clamp(1, available)
    }
}

impl Default for BloomSettings {
    fn default() -> Self {
        Self::for_quality(PostQuality::Medium, true)
    }
}

/// Radial chromatic aberration settings.
///
/// Subtle toward the screen edges in normal gameplay (zero at screen centre so
/// the reticle and HUD stay razor sharp), spiking briefly on hits, explosions
/// and the spark (wreck) state.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ChromaticAberrationSettings {
    /// Whether radial chromatic aberration is active.
    pub enabled: bool,
    /// Base radial RGB offset at screen corners (UV fraction, typically `0.001..0.003`).
    pub intensity: f32,
    /// Transient spike added on hits/explosions, decaying each frame.
    pub spike: f32,
    /// Exponential decay time constant for `spike`, seconds.
    pub spike_decay_s: f32,
    /// Extra radial aberration while in the spark (wreck) state.
    pub wreck_boost: f32,
}

impl ChromaticAberrationSettings {
    /// Default settings for `quality`.
    pub fn for_quality(quality: PostQuality) -> Self {
        Self {
            enabled: quality != PostQuality::Low,
            intensity: 0.0018,
            spike: 0.0,
            spike_decay_s: 0.25,
            wreck_boost: 0.0,
        }
    }

    /// Triggers a transient chromatic aberration spike (hits, explosions, wrecks).
    pub fn trigger_spike(&mut self, amount: f32, decay_s: f32) {
        self.spike = self.spike.max(amount.clamp(0.0, 0.04));
        if decay_s > 0.01 {
            self.spike_decay_s = decay_s;
        }
    }

    /// Advances transient spike decay by `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        if self.spike > 0.0 && dt > 0.0 {
            let rate = 1.0 / self.spike_decay_s.max(0.02);
            self.spike *= (-dt * rate).exp();
            if self.spike < 1e-5 {
                self.spike = 0.0;
            }
        }
    }

    /// Combined radial CA strength for this frame (0 when disabled).
    pub fn effective_intensity(&self) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        (self.intensity + self.spike + self.wreck_boost).clamp(0.0, 0.04)
    }
}

impl Default for ChromaticAberrationSettings {
    fn default() -> Self {
        Self::for_quality(PostQuality::Medium)
    }
}

/// Physical lens vignette settings.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct VignetteSettings {
    /// Whether vignette is active.
    pub enabled: bool,
    /// Edge darkening strength (`0.0..1.0`, subtle `0.18` in gameplay).
    pub intensity: f32,
    /// Falloff softness (`0.1..1.0`).
    pub smoothness: f32,
    /// Shape roundness (`1.0` = circular in aspect-corrected space).
    pub roundness: f32,
}

impl VignetteSettings {
    /// Default settings for `quality`.
    pub fn for_quality(_quality: PostQuality) -> Self {
        Self {
            enabled: true,
            intensity: 0.18,
            smoothness: 0.45,
            roundness: 1.0,
        }
    }
}

impl Default for VignetteSettings {
    fn default() -> Self {
        Self::for_quality(PostQuality::Medium)
    }
}

/// Animated photographic film grain settings.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FilmGrainSettings {
    /// Whether film grain is active.
    pub enabled: bool,
    /// Grain amplitude (`0.0..0.15`, subtle `0.022` in gameplay).
    pub intensity: f32,
    /// Shadow weighting exponent (higher concentrates grain in darker regions).
    pub response: f32,
}

impl FilmGrainSettings {
    /// Default settings for `quality`.
    pub fn for_quality(quality: PostQuality) -> Self {
        Self {
            enabled: quality != PostQuality::Low,
            intensity: 0.022,
            response: 1.5,
        }
    }
}

impl Default for FilmGrainSettings {
    fn default() -> Self {
        Self::for_quality(PostQuality::Medium)
    }
}

/// Automatic exposure adaptation settings (GPU 1×1 temporal log-average).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AutoExposureSettings {
    /// Whether automatic exposure adaptation is active.
    pub enabled: bool,
    /// Target middle-grey key value (typically `0.18`).
    pub key_value: f32,
    /// Minimum exposure multiplier (prevents over-darkening bright scenes).
    pub min_exposure: f32,
    /// Maximum exposure multiplier (prevents over-brightening pitch-black nights).
    pub max_exposure: f32,
    /// Adaptation speed when moving from dark to bright (per second).
    pub speed_up: f32,
    /// Adaptation speed when moving from bright to dark (per second).
    pub speed_down: f32,
}

impl AutoExposureSettings {
    /// Default settings for `quality`.
    pub fn for_quality(quality: PostQuality) -> Self {
        Self {
            enabled: quality != PostQuality::Low,
            key_value: 0.18,
            min_exposure: 0.55,
            max_exposure: 1.85,
            speed_up: 3.0,
            speed_down: 1.5,
        }
    }
}

impl Default for AutoExposureSettings {
    fn default() -> Self {
        Self::for_quality(PostQuality::Medium)
    }
}

/// Volumetric lighting settings (quarter-res ray-marched sun shafts + night
/// headlight/lamp cones with temporal reprojection, plus screen-space fallback).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct VolumetricSettings {
    /// Whether volumetric lighting is active.
    pub enabled: bool,
    /// Sun shaft scattering intensity (0..1.5, default `0.35`).
    pub intensity: f32,
    /// Henyey-Greenstein forward scattering anisotropy `g` (`0.0..0.92`).
    pub anisotropy: f32,
    /// Ray-march steps per quarter-res pixel (8 Low, 12 Medium, 16 High).
    pub steps: u32,
    /// Maximum ray-march distance from the camera, metres.
    pub max_distance_m: f32,
    /// Volumetric headlight / night lamp cone scattering intensity.
    pub headlight_intensity: f32,
    /// Temporal history blend factor (`0.05..1.0`, lower = smoother).
    pub temporal_blend: f32,
    /// Use the cheap 8-tap screen-space god-rays fallback instead of 3D ray-marching.
    pub screen_space_fallback: bool,
}

impl VolumetricSettings {
    /// Default volumetric settings for `quality`.
    pub fn for_quality(quality: PostQuality) -> Self {
        match quality {
            PostQuality::Low => Self {
                enabled: true,
                intensity: 0.25,
                anisotropy: 0.65,
                steps: 8,
                max_distance_m: 80.0,
                headlight_intensity: 0.35,
                temporal_blend: 0.35,
                screen_space_fallback: true,
            },
            PostQuality::Medium => Self {
                enabled: true,
                intensity: 0.35,
                anisotropy: 0.65,
                steps: 12,
                max_distance_m: 110.0,
                headlight_intensity: 0.55,
                temporal_blend: 0.25,
                screen_space_fallback: false,
            },
            PostQuality::High => Self {
                enabled: true,
                intensity: 0.42,
                anisotropy: 0.68,
                steps: 16,
                max_distance_m: 140.0,
                headlight_intensity: 0.65,
                temporal_blend: 0.20,
                screen_space_fallback: false,
            },
        }
    }
}

impl Default for VolumetricSettings {
    fn default() -> Self {
        Self::for_quality(PostQuality::Medium)
    }
}

/// A stage in the post-processing frame graph.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum PostStage {
    /// Quarter-resolution volumetric lighting (ray-marched shafts + night cones).
    Volumetric,
    /// Gather-based half-resolution bokeh Depth of Field (skipped in gameplay).
    DepthOfField,
    /// Physically-based bloom downsample/upsample chain.
    Bloom,
    /// 1×1 GPU temporal exposure adaptation from the smallest bloom mip.
    AutoExposure,
    /// Exposure, CA, energy-conserving bloom mix, ACES tone map, vignette, grain, sRGB.
    ToneMap,
    /// Registered custom post-process effects (e.g. showcase flash).
    CustomSlot,
    /// FXAA (or copy) to swapchain plus overlay and egui.
    Present,
}

impl PostStage {
    /// GPU timestamp label used in [`crate::RenderStats::gpu_ms`].
    pub fn timer_label(self) -> &'static str {
        match self {
            Self::Volumetric => "volumetric",
            Self::DepthOfField => "dof",
            Self::Bloom => "bloom",
            Self::AutoExposure => "exposure",
            Self::ToneMap => "tonemap",
            Self::CustomSlot => "post",
            Self::Present => "present",
        }
    }
}

/// Configuration for the entire post-processing stack.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PostConfig {
    /// Master enable for optional post effects (bloom, CA, vignette, grain, auto-exposure).
    /// Tone mapping and presentation always run so HDR maps cleanly to LDR.
    pub enabled: bool,
    /// Active post quality tier.
    pub quality: PostQuality,
    /// Whether [`QualityGovernor`] may step `quality` up or down from GPU timing.
    pub auto_quality: bool,
    /// Physically-based bloom settings.
    pub bloom: BloomSettings,
    /// Radial chromatic aberration settings.
    pub ca: ChromaticAberrationSettings,
    /// Physical lens vignette settings.
    pub vignette: VignetteSettings,
    /// Animated film grain settings.
    pub grain: FilmGrainSettings,
    /// Temporal GPU auto-exposure settings.
    pub exposure: AutoExposureSettings,
    /// Quarter-resolution volumetric lighting settings.
    pub volumetric: VolumetricSettings,
}

impl PostConfig {
    /// Builds the default post stack config for a graphics preset.
    pub fn for_preset(preset: PresetId, bloom_on: bool) -> Self {
        let quality = PostQuality::from_preset(preset);
        Self {
            enabled: true,
            quality,
            auto_quality: false,
            bloom: BloomSettings::for_quality(quality, bloom_on),
            ca: ChromaticAberrationSettings::for_quality(quality),
            vignette: VignetteSettings::for_quality(quality),
            grain: FilmGrainSettings::for_quality(quality),
            exposure: AutoExposureSettings::for_quality(quality),
            volumetric: VolumetricSettings::for_quality(quality),
        }
    }

    /// Advances time-dependent post state (CA spike decay, etc.) by `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        self.ca.update(dt);
    }

    /// Applies a new quality tier, updating per-tier parameters.
    pub fn set_quality(&mut self, quality: PostQuality) {
        self.quality = quality;
        self.bloom.max_mips = match quality {
            PostQuality::Low => 3,
            PostQuality::Medium => 5,
            PostQuality::High => 6,
        };
        let rich = quality != PostQuality::Low;
        self.ca.enabled = rich;
        self.grain.enabled = rich;
        self.exposure.enabled = rich;
        self.volumetric = VolumetricSettings::for_quality(quality);
    }

    /// Ordered list of stages that will execute this frame.
    pub fn active_stages(&self, has_custom_post: bool) -> Vec<PostStage> {
        let mut stages = Vec::with_capacity(6);
        if self.enabled && self.volumetric.enabled {
            stages.push(PostStage::Volumetric);
        }
        if self.enabled && self.bloom.enabled {
            stages.push(PostStage::Bloom);
            if self.exposure.enabled {
                stages.push(PostStage::AutoExposure);
            }
        }
        stages.push(PostStage::ToneMap);
        if has_custom_post {
            stages.push(PostStage::CustomSlot);
        }
        stages.push(PostStage::Present);
        stages
    }
}

impl Default for PostConfig {
    fn default() -> Self {
        Self::for_preset(PresetId::Medium, true)
    }
}

/// Automatic post-processing quality governor driven by GPU timestamps.
///
/// Tracks an exponential moving average of both total GPU frame time and
/// post-stack GPU time. Steps down when over budget for `down_frames`
/// consecutive timed frames, and steps back up only when well under budget
/// for `up_frames` consecutive frames, with a cooldown so quality never
/// oscillates.
#[derive(Clone, Debug)]
pub struct QualityGovernor {
    post_budget_ms: f32,
    frame_budget_ms: f32,
    post_ema_ms: Option<f32>,
    frame_ema_ms: Option<f32>,
    over_streak: u32,
    under_streak: u32,
    cooldown: u32,
    down_frames: u32,
    up_frames: u32,
    cooldown_frames: u32,
}

impl QualityGovernor {
    /// Creates a governor for desktop or web budgets.
    pub fn new(is_web: bool) -> Self {
        Self {
            post_budget_ms: if is_web {
                WEB_POST_BUDGET_MS
            } else {
                DESKTOP_POST_BUDGET_MS
            },
            frame_budget_ms: FRAME_60FPS_HEADROOM_MS,
            post_ema_ms: None,
            frame_ema_ms: None,
            over_streak: 0,
            under_streak: 0,
            cooldown: 0,
            down_frames: 30,
            up_frames: 120,
            cooldown_frames: 60,
        }
    }

    /// The post-stack budget in ms that this governor targets.
    pub fn post_budget_ms(&self) -> f32 {
        self.post_budget_ms
    }

    /// Rolling EMA of post-stack GPU time in ms, once timed frames arrive.
    pub fn post_ema_ms(&self) -> Option<f32> {
        self.post_ema_ms
    }

    /// Feeds one timed frame's `(post_ms, total_frame_ms)` into the governor
    /// and returns a new [`PostQuality`] if the tier should change.
    pub fn observe(
        &mut self,
        current: PostQuality,
        post_ms: f32,
        frame_ms: f32,
    ) -> Option<PostQuality> {
        const ALPHA: f32 = 0.12;
        let p = match self.post_ema_ms {
            Some(prev) => prev + (post_ms - prev) * ALPHA,
            None => post_ms,
        };
        let f = match self.frame_ema_ms {
            Some(prev) => prev + (frame_ms - prev) * ALPHA,
            None => frame_ms,
        };
        self.post_ema_ms = Some(p);
        self.frame_ema_ms = Some(f);

        if self.cooldown > 0 {
            self.cooldown -= 1;
            return None;
        }

        let over = p > self.post_budget_ms || f > self.frame_budget_ms;
        let well_under = p < self.post_budget_ms * 0.65 && f < self.frame_budget_ms * 0.75;

        if over {
            self.over_streak += 1;
            self.under_streak = 0;
            if self.over_streak >= self.down_frames {
                self.over_streak = 0;
                if let Some(next) = current.step_down() {
                    self.cooldown = self.cooldown_frames;
                    return Some(next);
                }
            }
        } else if well_under {
            self.under_streak += 1;
            self.over_streak = 0;
            if self.under_streak >= self.up_frames {
                self.under_streak = 0;
                if let Some(next) = current.step_up() {
                    self.cooldown = self.cooldown_frames;
                    return Some(next);
                }
            }
        } else {
            self.over_streak = 0;
            self.under_streak = 0;
        }
        None
    }

    /// Resets streaks and averages (e.g. after a manual preset switch).
    pub fn reset(&mut self) {
        self.post_ema_ms = None;
        self.frame_ema_ms = None;
        self.over_streak = 0;
        self.under_streak = 0;
        self.cooldown = 0;
    }
}

/// Sums the GPU pass times belonging to the post stack (bloom, tonemap, custom
/// post slot — excluding scene/shadows/present).
pub fn sum_post_gpu_ms(gpu_ms: &[(&'static str, f32)]) -> Option<f32> {
    let mut sum = 0.0f32;
    let mut any = false;
    for &(label, ms) in gpu_ms {
        if matches!(
            label,
            "bloom" | "exposure" | "tonemap" | "post" | "dof" | "volumetric"
        ) {
            sum += ms;
            any = true;
        }
    }
    any.then_some(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_stages_respect_bloom_and_master_toggle() {
        let mut cfg = PostConfig::default();
        assert_eq!(
            cfg.active_stages(false),
            vec![
                PostStage::Volumetric,
                PostStage::Bloom,
                PostStage::AutoExposure,
                PostStage::ToneMap,
                PostStage::Present
            ]
        );
        assert_eq!(
            cfg.active_stages(true),
            vec![
                PostStage::Volumetric,
                PostStage::Bloom,
                PostStage::AutoExposure,
                PostStage::ToneMap,
                PostStage::CustomSlot,
                PostStage::Present
            ]
        );
        cfg.enabled = false;
        assert_eq!(
            cfg.active_stages(false),
            vec![PostStage::ToneMap, PostStage::Present]
        );
    }

    #[test]
    fn chromatic_aberration_spike_decays_exponentially() {
        let mut ca = ChromaticAberrationSettings::default();
        let base = ca.effective_intensity();
        ca.trigger_spike(0.015, 0.25);
        assert!((ca.effective_intensity() - (base + 0.015)).abs() < 1e-6);
        ca.update(0.25);
        // After one time constant, spike drops to 1/e of initial.
        assert!((ca.spike - 0.015 * (-1.0f32).exp()).abs() < 1e-4);
        for _ in 0..60 {
            ca.update(0.1);
        }
        assert_eq!(ca.spike, 0.0);
        assert!((ca.effective_intensity() - base).abs() < 1e-6);
    }

    #[test]
    fn bloom_mips_scale_by_quality_and_clamp_to_available() {
        let lo = BloomSettings::for_quality(PostQuality::Low, true);
        let med = BloomSettings::for_quality(PostQuality::Medium, true);
        let hi = BloomSettings::for_quality(PostQuality::High, true);
        assert!(lo.max_mips < med.max_mips && med.max_mips < hi.max_mips);
        assert_eq!(hi.active_mips(4), 4);
        assert_eq!(
            BloomSettings::for_quality(PostQuality::High, false).active_mips(6),
            0
        );
    }

    #[test]
    fn quality_governor_steps_down_on_budget_breach_and_up_with_hysteresis() {
        let mut gov = QualityGovernor::new(false);
        let mut q = PostQuality::High;
        // Sustaining 2.2 ms post time (over 1.5 ms desktop budget) steps down.
        for _ in 0..30 {
            if let Some(next) = gov.observe(q, 2.2, 10.0) {
                q = next;
            }
        }
        assert_eq!(q, PostQuality::Medium);

        // Cooldown prevents immediate further changes.
        for _ in 0..60 {
            assert_eq!(gov.observe(q, 0.3, 4.0), None);
        }

        // Sustained fast frames well under 65% of budget step back up.
        for _ in 0..130 {
            if let Some(next) = gov.observe(q, 0.3, 4.0) {
                q = next;
            }
        }
        assert_eq!(q, PostQuality::High);
    }

    #[test]
    fn sum_post_gpu_ms_excludes_scene_and_shadows() {
        let passes = [
            ("shadows", 1.2),
            ("scene", 4.5),
            ("bloom", 0.35),
            ("tonemap", 0.15),
            ("present", 0.2),
        ];
        let total = sum_post_gpu_ms(&passes).unwrap();
        assert!((total - 0.50).abs() < 1e-5);
        assert_eq!(sum_post_gpu_ms(&[("scene", 3.0)]), None);
    }
}
