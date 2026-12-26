// Ported by hand from the 00GameDevs VFX Library; the notices below apply.
// 00GameDevs exported assets — original code only
// This license applies only to original code delivered by the VFX, Shader and Object copy/download functions. Website UI code, branding, avatars and promotional images are not licensed by this notice. Third-party code retains its own copyright and license.
//
// The MIT License
//
// Copyright (c) 2026 00GameDevs (@00vchannel)
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.
//
// Third-party dependency: Three.js (including its addons).
// Keep the notices supplied with each dependency when distributing your game.
// The notice below does not replace any additional notices in imported modules.
//
// The MIT License
//
// Copyright © 2010-2026 three.js authors
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

//! `impact-frame` (FATE-105): the library's manga-style hit-stop, a
//! post-process pass over the HDR scene. Ports `ImpactFramePass` from
//! `runtime/impactFrame.js`: the pose sequence, star layouts and uniform
//! values. The three fragment shaders are the library's own, translated by
//! `tools/vfx-port`.
//!
//! Not ported: the subject mask (`setSubjects`), which re-renders chosen
//! objects into a mask. Without it the library falls back to the luminance
//! threshold, and so does this port (`hasSubject = 0`).

use serde::Deserialize;

/// The poses, in shader order (`frame` uniform).
pub const POSES: [&str; 9] = [
    "silhouette",
    "tear",
    "burst",
    "cut",
    "echo",
    "clean",
    "release",
    "detonate",
    "shock",
];

/// One stage of the sequence.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stage {
    /// Pose name.
    pub pose: String,
    /// `monochrome`, `inverted` or `original`.
    pub mode: String,
    /// Length in ms.
    pub duration_ms: f32,
    /// Strength, 0 to 1.
    pub intensity: f32,
}

/// The library's settings.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Luminance threshold for ink.
    pub threshold: f32,
    /// Threshold softness.
    pub softness: f32,
    /// Brush stroke length.
    pub stroke_length: f32,
    /// Ink density.
    pub ink_density: f32,
    /// How much the background is suppressed.
    pub background_suppression: f32,
    /// Star size.
    pub star_size: f32,
    /// Star strength.
    pub star_strength: f32,
    /// The stages.
    pub sequence: Vec<Stage>,
}

#[derive(Deserialize)]
struct Layout {
    defaults: Settings,
}

/// The library's default settings (dumped from `defaultOptions`).
pub fn default_settings() -> Settings {
    let l: Layout = serde_json::from_str(include_str!("ported_post/impact-frame/layout.json"))
        .expect("impact-frame layout.json is valid");
    l.defaults
}

/// Which of the library's materials a frame uses.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ImpactPass {
    /// Poses 0 to 4.
    Brush,
    /// Poses 5 and 6.
    Clean,
    /// Poses 7 and 8.
    Terminal,
}

/// Uniform values for one frame (field names as in the shaders).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ImpactUniforms {
    /// Pose index.
    pub frame: f32,
    /// 0 = pass through.
    pub intensity: f32,
    /// 1 = inverted mode.
    pub inverted: f32,
    /// Star layout: x, y, size, aspect.
    pub stars: [[f32; 4]; 4],
    /// Stars drawn reversed.
    pub reverse_stars: [f32; 4],
    /// Screen-space hit point, y up.
    pub center: [f32; 2],
    /// Attack direction, y up.
    pub attack_direction: [f32; 2],
}

const STAR_SPANS: [(&str, f32, f32); 4] = [
    ("large", 1.25, 2.0 / 1.25),
    ("medium", 0.65, 0.8 / 0.65),
    ("small", 0.45, 0.55 / 0.45),
    ("release", 0.38, 0.4 / 0.38),
];

fn star(x: f32, y: f32, size: &str) -> [f32; 4] {
    let s = STAR_SPANS.iter().find(|s| s.0 == size).expect("known size");
    [x, y, s.1, s.2]
}

fn layout(pose: usize) -> Vec<[f32; 4]> {
    match pose {
        0 => vec![
            star(-0.5, 0.3, "large"),
            star(0.28, 0.22, "small"),
            star(-0.12, -0.34, "small"),
        ],
        1 => vec![
            star(-0.5, 0.32, "large"),
            star(0.36, 0.35, "small"),
            star(-0.12, -0.36, "small"),
        ],
        2 => vec![
            star(-0.48, -0.27, "large"),
            star(0.34, 0.27, "medium"),
            star(-0.19, 0.38, "small"),
            star(0.3, -0.23, "small"),
        ],
        3 => vec![star(0.34, 0.28, "small")],
        4 => vec![star(-0.42, 0.26, "medium"), star(0.28, 0.26, "small")],
        6 => vec![star(0.0, 0.0, "release")],
        _ => vec![],
    }
}

fn reverse(pose: usize) -> &'static [usize] {
    match pose {
        1 | 4 => &[1],
        3 => &[0],
        _ => &[],
    }
}

/// The library's fixed terminal rays: direction, length, width.
pub const TERMINAL_RAYS: [[f32; 4]; 8] = [
    [0.996_437_6, -0.084_333_32, 1.237_500_1, 0.115_351_57],
    [0.703_756_8, 0.710_440_9, 0.901_562_5, 0.058_574_22],
    [-0.196_266_16, 0.980_550_65, 0.992_187_5, 0.105_058_6],
    [-0.688_954_7, 0.724_804_34, 1.306_25, 0.061_396_48],
    [-0.992_563_3, 0.121_729_43, 1.598_437_5, 0.048_945_31],
    [-0.737_989_54, -0.674_812_14, 1.381_25, 0.107_216_8],
    [0.139_619_48, -0.990_205_2, 1.452_343_8, 0.100_078_13],
    [0.720_943_6, -0.692_993_76, 1.618_75, 0.076_171_88],
];

/// The impact-frame state machine.
#[derive(Clone, Debug, PartialEq)]
pub struct ImpactFrame {
    /// Settings.
    pub settings: Settings,
    elapsed: f32,
    active: bool,
    u: ImpactUniforms,
}

impl Default for ImpactFrame {
    fn default() -> Self {
        Self::new(default_settings())
    }
}

impl ImpactFrame {
    /// An idle impact frame.
    pub fn new(settings: Settings) -> Self {
        let mut s = Self {
            settings,
            elapsed: 0.0,
            active: false,
            u: ImpactUniforms {
                center: [0.5, 0.5],
                ..Default::default()
            },
        };
        s.apply();
        s
    }

    /// Total length in seconds.
    pub fn duration(&self) -> f32 {
        self.settings
            .sequence
            .iter()
            .map(|s| s.duration_ms)
            .sum::<f32>()
            / 1e3
    }

    /// Whether a sequence is running.
    pub fn active(&self) -> bool {
        self.active
    }

    /// Starts the sequence at screen point `center` (0..1, y up), with an
    /// optional attack direction. Ignored while one is running.
    pub fn trigger(&mut self, center: [f32; 2], direction: Option<[f32; 2]>) -> bool {
        if self.active {
            return false;
        }
        self.u.center = [center[0].clamp(0.0, 1.0), center[1].clamp(0.0, 1.0)];
        self.u.attack_direction = direction
            .map(|d| {
                let s = d[0].abs().max(d[1].abs()).max(1.0);
                let v = fate_core::Vec2::new(d[0] / s, d[1] / s).normalize_or_zero();
                [v.x, v.y]
            })
            .unwrap_or([0.0, 0.0]);
        self.elapsed = 0.0;
        self.active = true;
        self.apply();
        true
    }

    /// Advances by `dt` seconds (real time: hit-stop does not slow it).
    pub fn update(&mut self, dt: f32) {
        if !self.active || !dt.is_finite() || dt < 0.0 {
            return;
        }
        let d = self.duration();
        self.elapsed = (self.elapsed + dt).min(d);
        if self.elapsed >= d - 1e-6 {
            self.elapsed = d;
            self.active = false;
        }
        self.apply();
    }

    /// Cancels immediately.
    pub fn reset(&mut self) {
        self.elapsed = 0.0;
        self.active = false;
        self.apply();
    }

    fn apply(&mut self) {
        self.u.intensity = 0.0;
        self.u.inverted = 0.0;
        if !self.active {
            return;
        }
        let mut boundary = 0.0;
        for st in &self.settings.sequence {
            boundary += st.duration_ms / 1e3;
            if self.elapsed + 1e-6 < boundary {
                let pose = POSES.iter().position(|p| *p == st.pose).unwrap_or(0);
                self.u.frame = pose as f32;
                let rev = reverse(pose);
                let lay = layout(pose);
                for i in 0..4 {
                    self.u.reverse_stars[i] = f32::from(u8::from(rev.contains(&i)));
                    self.u.stars[i] = lay.get(i).copied().unwrap_or([0.0, 0.0, 0.0, 1.0]);
                }
                self.u.intensity = if st.mode == "original" {
                    0.0
                } else {
                    st.intensity
                };
                self.u.inverted = f32::from(u8::from(st.mode == "inverted"));
                return;
            }
        }
    }

    /// The pass to run this frame, or `None` to pass through.
    pub fn pass(&self) -> Option<ImpactPass> {
        if self.u.intensity <= 0.0 {
            return None;
        }
        Some(if self.u.frame > 6.5 {
            ImpactPass::Terminal
        } else if self.u.frame > 4.5 {
            ImpactPass::Clean
        } else {
            ImpactPass::Brush
        })
    }

    /// This frame's uniform values.
    pub fn uniforms(&self) -> &ImpactUniforms {
        &self.u
    }

    /// Writes the uniform block for `resolution` (pixels).
    pub fn write_block(&self, resolution: [f32; 2]) -> Vec<u8> {
        let mut out = vec![0u8; LAYOUT.size];
        let put = |out: &mut Vec<u8>, name: &str, vals: &[f32]| {
            if let Some(o) = LAYOUT.offset(name) {
                for (i, v) in vals.iter().enumerate() {
                    out[o + i * 4..o + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        };
        let s = &self.settings;
        let u = &self.u;
        put(&mut out, "threshold", &[s.threshold]);
        put(&mut out, "softness", &[s.softness]);
        put(&mut out, "strokeLength", &[s.stroke_length]);
        put(&mut out, "inkDensity", &[s.ink_density]);
        put(
            &mut out,
            "backgroundSuppression",
            &[s.background_suppression],
        );
        put(&mut out, "starSize", &[s.star_size]);
        put(&mut out, "starStrength", &[s.star_strength]);
        put(&mut out, "hasSubject", &[0.0]);
        put(&mut out, "frame", &[u.frame]);
        put(&mut out, "intensity", &[u.intensity]);
        put(&mut out, "inverted", &[u.inverted]);
        put(&mut out, "center", &u.center);
        put(&mut out, "attackDirection", &u.attack_direction);
        put(&mut out, "resolution", &resolution);
        put(&mut out, "reverseStars_v", &u.reverse_stars);
        put(&mut out, "stars", u.stars.as_flattened());
        put(&mut out, "terminalRays", TERMINAL_RAYS.as_flattened());
        out
    }
}

/// The shared uniform layout of the three passes.
pub struct BlockLayout {
    /// Block size.
    pub size: usize,
    names: &'static [(&'static str, usize)],
}

impl BlockLayout {
    fn offset(&self, name: &str) -> Option<usize> {
        self.names.iter().find(|n| n.0 == name).map(|n| n.1)
    }
}

/// Offsets from `layout.json` (the same for every pass; a test checks).
pub static LAYOUT: std::sync::LazyLock<BlockLayout> = std::sync::LazyLock::new(|| {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("ported_post/impact-frame/layout.json")).expect("valid");
    let p = &v["passes"]["brush"];
    let names: Vec<(&'static str, usize)> = p["uniforms"]
        .as_array()
        .expect("uniforms")
        .iter()
        .map(|u| {
            (
                &*Box::leak(
                    u["name"]
                        .as_str()
                        .unwrap_or("")
                        .to_string()
                        .into_boxed_str(),
                ),
                u["offset"].as_u64().unwrap_or(0) as usize,
            )
        })
        .collect();
    BlockLayout {
        size: p["size"].as_u64().unwrap_or(0) as usize,
        names: Box::leak(names.into_boxed_slice()),
    }
});

/// The ported fragment shaders: brush, clean, terminal.
pub const SHADERS: [&str; 3] = [
    include_str!("ported_post/impact-frame/brush.frag.wgsl"),
    include_str!("ported_post/impact-frame/clean.frag.wgsl"),
    include_str!("ported_post/impact-frame/terminal.frag.wgsl"),
];

/// The full-screen vertex stage for the passes: three.js-style uv (y up).
pub const VERTEX: &str = r#"
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn main(@builtin(vertex_index) vi: u32) -> VsOut {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var out: VsOut;
    out.clip = vec4<f32>(uv * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_sequence_runs_400_ms_through_the_library_poses() {
        let mut f = ImpactFrame::default();
        assert!((f.duration() - 0.4).abs() < 1e-4);
        assert!(f.pass().is_none());
        assert!(f.trigger([0.5, 0.5], None));
        assert!(!f.trigger([0.5, 0.5], None), "ignored while running");
        assert_eq!(f.pass(), Some(ImpactPass::Brush));
        assert_eq!(f.uniforms().inverted, 1.0, "silhouette is inverted");
        let mut seen = Vec::new();
        for _ in 0..30 {
            f.update(1.0 / 60.0);
            if let Some(p) = f.pass()
                && seen.last() != Some(&p)
            {
                seen.push(p);
            }
        }
        assert!(!f.active());
        assert_eq!(seen.first(), Some(&ImpactPass::Brush));
        assert!(seen.contains(&ImpactPass::Clean));
        assert!(seen.contains(&ImpactPass::Terminal));
    }

    #[test]
    fn every_pass_shares_one_uniform_layout() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("ported_post/impact-frame/layout.json")).unwrap();
        let p = &v["passes"];
        assert_eq!(p["brush"], p["clean"]);
        assert_eq!(p["brush"], p["terminal"]);
        let f = ImpactFrame::default();
        assert_eq!(f.write_block([1920.0, 1080.0]).len(), LAYOUT.size);
    }
}
