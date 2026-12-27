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

//! `meteor-strike` (FATE-105): a hand port of the library's
//! `runtime/meteorStrike.js`, MIT, © 2026 00GameDevs.
//!
//! Its shaders and meshes come through `tools/vfx-port` like every other
//! effect. What runs on the CPU in the library is ported here:
//!
//! - [`MeteorStrike::evaluate`]: `_evaluate()`, the whole choreography as a
//!   function of time: rune discs, the falling meteor and its aero shells,
//!   the blast (dome, pillar, shock rings, mach collar), crater and heat
//!   haze, and six instanced systems (192 smoke clouds, 28 slabs, 36 debris
//!   rocks, 18 stars, 24 spikes, 178 accent streaks);
//! - the rune and crater textures (`createRuneCircleTexture`,
//!   `createCraterDataTexture`), redrawn with a small anti-aliased rasterizer
//!   instead of a 2D canvas;
//! - the warm palette, hue-shifted to the preset colour.
//!
//! The constructor's random seeds (mulberry32 draws) are exported once from
//! the library into `graph.json` with the scene graph.

use fate_core::{Mat4, Quat, Vec3};
use glam::EulerRot;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::textures::TextureData;

#[derive(Deserialize)]
struct Obj {
    prop: Option<String>,
    uuid: String,
    parent: Option<String>,
    position: [f32; 3],
    quaternion: [f32; 4],
    scale: [f32; 3],
    visible: bool,
    draw: Option<usize>,
}

#[derive(Deserialize)]
struct GraphFile {
    objects: Vec<Obj>,
    seeds: Map<String, Value>,
    scalars: Map<String, Value>,
    colors: Map<String, Value>,
}

/// One object of the library scene: rest transform and parent.
#[derive(Clone, Debug)]
struct Node {
    prop: String,
    parent: Option<usize>,
    pos: Vec3,
    rot: Quat,
    scale: Vec3,
    visible: bool,
    draw: Option<usize>,
}

/// The scene graph and seeds, parsed once.
pub struct Graph {
    nodes: Vec<Node>,
    seeds: Map<String, Value>,
    start: Vec3,
    target: Vec3,
    flight: Vec3,
    impact: f32,
    rotation_switch: f32,
    /// Effect length, s.
    pub duration: f32,
    /// The library's named colours, linear RGB.
    pub colors: Vec<(String, [f32; 3])>,
}

fn v3(v: &Value) -> Vec3 {
    match v {
        Value::Array(a) => Vec3::new(f(&a[0]), f(&a[1]), f(&a[2])),
        Value::Object(o) => Vec3::new(f(&o["x"]), f(&o["y"]), f(&o["z"])),
        _ => Vec3::ZERO,
    }
}

fn f(v: &Value) -> f32 {
    v.as_f64().unwrap_or(0.0) as f32
}

impl Graph {
    /// The compiled-in graph.
    pub fn builtin() -> &'static Graph {
        static G: std::sync::OnceLock<Graph> = std::sync::OnceLock::new();
        G.get_or_init(|| {
            Graph::parse(include_str!("ported/meteor-strike/graph.json"))
                .expect("meteor-strike graph.json is valid")
        })
    }

    fn parse(src: &str) -> Result<Self, String> {
        let g: GraphFile = serde_json::from_str(src).map_err(|e| e.to_string())?;
        let index = |uuid: &str| g.objects.iter().position(|o| o.uuid == uuid);
        let nodes = g
            .objects
            .iter()
            .map(|o| Node {
                prop: o.prop.clone().unwrap_or_default(),
                parent: o.parent.as_deref().and_then(index),
                pos: Vec3::from(o.position),
                rot: Quat::from_array(o.quaternion),
                scale: Vec3::from(o.scale),
                visible: o.visible,
                draw: o.draw,
            })
            .collect();
        let s = &g.scalars;
        let start = v3(&s["startPos"]);
        let target = v3(&s["targetPos"]);
        Ok(Self {
            nodes,
            seeds: g.seeds,
            start,
            target,
            flight: (target - start).normalize(),
            impact: f(&s["impactTime"]),
            rotation_switch: f(&s["rotationSwitchTime"]),
            duration: f(&s["duration"]),
            colors: g
                .colors
                .iter()
                .map(|(k, v)| (k.clone(), v3(v).to_array()))
                .collect(),
        })
    }

    fn node(&self, prop: &str) -> usize {
        self.nodes
            .iter()
            .position(|n| n.prop == prop)
            .unwrap_or_else(|| panic!("meteor graph has no {prop}"))
    }

    fn seeds(&self, key: &str) -> &[Value] {
        self.seeds[key].as_array().map_or(&[], Vec::as_slice)
    }
}

/// A seed record: field access by name.
struct S<'a>(&'a Value);

impl S<'_> {
    fn f(&self, k: &str) -> f32 {
        f(&self.0[k])
    }
    fn b(&self, k: &str) -> bool {
        self.0[k].as_bool().unwrap_or(false)
    }
    fn v(&self, k: &str) -> Vec3 {
        v3(&self.0[k])
    }
}

/// Euler angles to a quaternion, as three.js does for `order`.
fn euler(x: f32, y: f32, z: f32, yxz: bool) -> Quat {
    if yxz {
        Quat::from_euler(EulerRot::YXZ, y, x, z)
    } else {
        Quat::from_euler(EulerRot::XYZ, x, y, z)
    }
}

/// A node's local position, rotation, scale and visibility.
type Local = (Vec3, Quat, Vec3, bool);

/// One frame of the choreography.
#[derive(Clone, Debug, PartialEq)]
pub struct MeteorFrame {
    /// Local transform and visibility per scene node.
    locals: Vec<Local>,
    /// Per draw: uniform overrides (name, values).
    pub uniforms: Vec<Vec<(&'static str, Vec<f32>)>>,
    /// Per draw: instance matrices (16 floats each).
    pub instances: Vec<Option<Vec<f32>>>,
    /// Per draw: per-instance attributes (name, floats).
    pub attributes: Vec<Vec<(&'static str, Vec<f32>)>>,
    /// The library's scene darkening (0 to 0.56), for the caller's lights.
    pub env_darkness: f32,
}

impl MeteorFrame {
    /// World matrix and visibility of each draw, under `root`.
    pub fn draws(&self, g: &Graph, root: Mat4) -> Vec<(usize, Mat4, bool)> {
        let n = g.nodes.len();
        let mut world = vec![Mat4::IDENTITY; n];
        let mut vis = vec![true; n];
        for i in 0..n {
            let (p, r, s, v) = self.locals[i];
            let local = Mat4::from_scale_rotation_translation(s, r, p);
            match g.nodes[i].parent {
                Some(pi) => {
                    world[i] = world[pi] * local;
                    vis[i] = vis[pi] && v;
                }
                None => {
                    world[i] = root * local;
                    vis[i] = v;
                }
            }
        }
        g.nodes
            .iter()
            .enumerate()
            .filter_map(|(i, nd)| nd.draw.map(|d| (d, world[i], vis[i])))
            .collect()
    }
}

/// `makeScale(0, 0, 0)`: hides an instance.
const ZERO: [f32; 16] = [
    0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

fn compose(p: Vec3, q: Quat, s: Vec3) -> [f32; 16] {
    Mat4::from_scale_rotation_translation(s, q, p).to_cols_array()
}

fn put(buf: &mut [f32], i: usize, m: [f32; 16]) {
    buf[i * 16..i * 16 + 16].copy_from_slice(&m);
}

/// Ports `_evaluate()`: the state at time `t`.
pub fn evaluate(g: &Graph, t: f32) -> MeteorFrame {
    let impact = g.impact;
    let post = t - impact;
    let n_draws = 21;
    let mut locals: Vec<Local> = g
        .nodes
        .iter()
        .map(|n| (n.pos, n.rot, n.scale, n.visible))
        .collect();
    let mut uniforms: Vec<Vec<(&'static str, Vec<f32>)>> = vec![Vec::new(); n_draws];
    let mut instances: Vec<Option<Vec<f32>>> = vec![None; n_draws];
    let mut attributes: Vec<Vec<(&'static str, Vec<f32>)>> = vec![Vec::new(); n_draws];
    // three.js reuses one Euler: its order is YXZ after the switch time, and
    // stays YXZ after the slab loop sets it explicitly.
    let mut yxz = t >= g.rotation_switch;
    let set = |locals: &mut Vec<Local>, prop: &str, f: &dyn Fn(&mut Local)| {
        let i = g.node(prop);
        f(&mut locals[i]);
    };
    let uni = |u: &mut Vec<Vec<(&'static str, Vec<f32>)>>, d: usize, name: &'static str, v: f32| {
        u[d].push((name, vec![v]));
    };

    let env_darkness = if (0.8..impact).contains(&t) {
        ((t - 0.8) / 0.2).powf(1.8) * 0.56
    } else if (0.0..0.35).contains(&post) {
        (1.0 - post / 0.35) * 0.42
    } else {
        0.0
    };

    // Stage 1: rune discs.
    let rune = t < 1.08;
    for (prop, d) in [("runeOuterMesh", 0usize), ("runeInnerMesh", 1)] {
        set(&mut locals, prop, &|l| l.3 = rune);
        let _ = d;
    }
    if rune {
        let appear = (t / 0.22).min(1.0);
        let suction = if t > 0.84 {
            ((t - 0.84) / 0.16).min(1.0)
        } else {
            0.0
        };
        let collapse = 1.0 - suction * 0.76;
        let fade = if t > 1.0 {
            (1.0 - (t - 1.0) / 0.08).max(0.0)
        } else {
            1.0
        };
        let so = (0.45 + 0.55 * (1.0 - (1.0 - appear).powi(3))) * collapse;
        let si = (0.35 + 0.65 * appear) * (1.0 - suction * 0.82);
        set(&mut locals, "runeOuterMesh", &|l| {
            l.2 = Vec3::splat(so.max(0.001));
            l.1 = Quat::from_rotation_y(t * (0.9 + suction * 4.5));
        });
        set(&mut locals, "runeInnerMesh", &|l| {
            l.2 = Vec3::splat(si.max(0.001));
            l.1 = Quat::from_rotation_y(-t * (1.6 + suction * 6.0));
        });
        for (d, op) in [(0, appear * fade * 0.92), (1, appear * fade * 0.96)] {
            uni(&mut uniforms, d, "uTime", t);
            uni(&mut uniforms, d, "uOpacity", op);
            uni(&mut uniforms, d, "uPulse", suction);
        }
    }

    // Stage 2: the meteor.
    let meteor = t < 1.015;
    set(&mut locals, "meteorGroup", &|l| l.3 = meteor);
    if meteor {
        let u = (t / impact).min(1.0);
        let prog = u.powf(2.05);
        let pos = g.start.lerp(g.target, prog);
        let entry = (t / 0.14).clamp(0.001, 1.0);
        set(&mut locals, "meteorGroup", &|l| {
            l.0 = pos;
            l.2 = Vec3::splat(entry);
        });
        set(&mut locals, "meteorCoreMesh", &|l| {
            l.1 = euler(t * 1.85, t * 2.45, t * 1.35, false);
        });
        let bow = 1.0 + (t * 42.0).sin() * 0.025;
        set(&mut locals, "bowShockMesh", &|l| {
            l.1 = Quat::from_rotation_y(-t * 3.8);
            l.2 = Vec3::new(bow, 1.0, bow);
        });
        set(&mut locals, "machConeMesh", &|l| {
            l.1 = Quat::from_rotation_y(t * 2.6)
        });
        set(&mut locals, "fireRibbonMesh", &|l| {
            l.1 = Quat::from_rotation_y(-t * 7.2)
        });
        for d in [2, 4, 5, 6] {
            uni(&mut uniforms, d, "uTime", t);
        }
        let shards = g.seeds("meteorShardSeeds");
        let mut buf = vec![0.0; shards.len() * 16];
        for (i, s) in shards.iter().enumerate() {
            let s = S(s);
            let ang = s.f("ang") + t * s.f("orbitSpeed");
            let drift = (t * 7.0 + i as f32 * 1.7).sin() * 0.35;
            let p = Vec3::new(
                ang.cos() * s.f("rad"),
                s.f("yOff") + drift,
                ang.sin() * s.f("rad"),
            );
            let q = euler(t * s.f("spinX"), t * s.f("spinY"), t * s.f("spinZ"), yxz);
            put(&mut buf, i, compose(p, q, Vec3::splat(s.f("scale"))));
        }
        instances[7] = Some(buf);
    }

    // Stage 3: the blast.
    let blast = (0.0..1.55).contains(&post);
    set(&mut locals, "blastGroup", &|l| l.3 = blast);
    if blast {
        let dome = post / 0.68;
        set(&mut locals, "plasmaDomeMesh", &|l| l.3 = dome < 1.0);
        if dome < 1.0 {
            let ease = 1.0 - (1.0 - (dome * 1.45).min(1.0)).powi(3);
            let r = 1.6 + ease * 8.6;
            let h = (1.4 + ease * 6.8) * (1.0 - (dome - 0.55).max(0.0) * 0.35);
            set(&mut locals, "plasmaDomeMesh", &|l| l.2 = Vec3::new(r, h, r));
            uni(&mut uniforms, 8, "uTime", t);
            uni(
                &mut uniforms,
                8,
                "uDissolve",
                ((dome - 0.25) / 0.75).max(0.0),
            );
            uni(&mut uniforms, 8, "uPeak", (1.0 - dome * 2.2).max(0.0));
        }
        let pillar = post / 0.56;
        set(&mut locals, "skyPillarMesh", &|l| l.3 = pillar < 1.0);
        if pillar < 1.0 {
            let w = (pillar.min(1.0) * std::f32::consts::PI * 0.55).sin()
                * 1.65
                * (1.0 - pillar * 0.45);
            let h = 0.35 + (pillar * 3.2).min(1.0) * 0.95;
            set(&mut locals, "skyPillarMesh", &|l| {
                l.2 = Vec3::new(w.max(0.05), h, w.max(0.05));
                l.1 = Quat::from_rotation_y(post * 3.2);
            });
            uni(&mut uniforms, 9, "uTime", t);
            uni(
                &mut uniforms,
                9,
                "uDissolve",
                ((pillar - 0.2) / 0.8).max(0.0),
            );
        }
        let sw1 = post / 0.78;
        set(&mut locals, "shockOuterMesh", &|l| l.3 = sw1 < 1.0);
        if sw1 < 1.0 {
            uni(&mut uniforms, 10, "uTime", t);
            uni(&mut uniforms, 10, "uProgress", 1.0 - (1.0 - sw1).powi(3));
            uni(&mut uniforms, 10, "uOpacity", (1.0 - sw1).powf(1.35) * 0.92);
        }
        let sw2 = (post - 0.04) / 0.58;
        set(&mut locals, "shockInnerMesh", &|l| {
            l.3 = sw2 > 0.0 && sw2 < 1.0
        });
        if sw2 > 0.0 && sw2 < 1.0 {
            uni(&mut uniforms, 11, "uTime", t);
            uni(&mut uniforms, 11, "uProgress", 1.0 - (1.0 - sw2).powf(2.6));
            uni(&mut uniforms, 11, "uOpacity", (1.0 - sw2).powf(1.5) * 0.62);
        }
        let col = post / 0.82;
        set(&mut locals, "machCollarMesh", &|l| l.3 = col < 1.0);
        if col < 1.0 {
            let rad = 2.4 + (1.0 - (1.0 - col).powf(3.2)) * 17.5;
            let thick = ((1.0 - col * 0.65) * 1.45).max(0.15);
            set(&mut locals, "machCollarMesh", &|l| {
                l.2 = Vec3::new(rad, thick, rad);
                l.1 = Quat::from_rotation_y(post * 1.1);
            });
            uni(&mut uniforms, 12, "uTime", t);
            uni(
                &mut uniforms,
                12,
                "uDissolve",
                ((col - 0.28) / 0.72).max(0.0) * 0.95,
            );
        }
    }

    // Stage 5: crater and heat haze.
    if post >= 0.0 {
        let cooling = (-post * 0.55).exp();
        let diss = if t > 3.55 {
            ((t - 3.55) / 1.25).min(1.0)
        } else {
            0.0
        };
        let appear = (post / 0.16).min(1.0);
        let sc = (0.58 + 0.42 * (1.0 - (1.0 - appear).powi(3))).max(0.001);
        set(&mut locals, "craterMesh", &|l| {
            l.3 = diss < 0.995;
            l.2 = Vec3::splat(sc);
        });
        uni(&mut uniforms, 13, "uTime", t);
        uni(&mut uniforms, 13, "uHeat", cooling);
        uni(&mut uniforms, 13, "uAppear", appear);
        uni(&mut uniforms, 13, "uDissolve", diss);
        let tail = if t > 3.85 {
            (1.0 - (t - 3.85) / 0.9).max(0.0)
        } else {
            1.0
        };
        let haze = ((post - 0.35) / 0.45).clamp(0.0, 1.0) * tail * (0.45 + cooling * 0.55);
        set(&mut locals, "heatHazeMesh", &|l| l.3 = haze > 0.01);
        uni(&mut uniforms, 14, "uTime", t);
        uni(&mut uniforms, 14, "uIntensity", haze);
    } else {
        set(&mut locals, "craterMesh", &|l| l.3 = false);
        set(&mut locals, "heatHazeMesh", &|l| l.3 = false);
    }

    // Smoke clouds: trail 0..30, ring 30..76, mushroom 76..128, dust
    // 128..164, residual 164..192.
    uni(&mut uniforms, 15, "uTime", t);
    let n_cloud = 192;
    let mut cm = vec![0.0; n_cloud * 16];
    let mut cp = vec![0.0; n_cloud * 4];
    let mut cloud = |i: usize,
                     p: Vec3,
                     r: Vec3,
                     s: Vec3,
                     heat: f32,
                     diss: f32,
                     seed: f32,
                     mode: f32,
                     yxz: bool| {
        put(&mut cm, i, compose(p, euler(r.x, r.y, r.z, yxz), s));
        cp[i * 4..i * 4 + 4].copy_from_slice(&[heat, diss, seed, mode]);
    };
    let hide = |cm: &mut Vec<f32>, cp: &mut Vec<f32>, i: usize| {
        put(cm, i, ZERO);
        cp[i * 4 + 1] = 1.0;
    };
    let mut hidden = Vec::new();
    for (i, s) in g.seeds("trailSeeds").iter().enumerate().take(30) {
        let s = S(s);
        let mut shown = false;
        if t < 1.48 {
            let mp = (t / impact).min(1.0);
            let ep = s.f("u") * 0.96;
            if mp >= ep {
                let age = t - ep.powf(1.0 / 2.05) * impact;
                if (0.0..0.56).contains(&age) {
                    let life = age / 0.56;
                    let p0 = g.start.lerp(g.target, ep);
                    let dr = s.f("radial") * (0.6 + life * 1.4);
                    let a = s.f("ang") + age * 2.0;
                    let p = Vec3::new(p0.x + a.cos() * dr, p0.y + life * 1.6, p0.z + a.sin() * dr);
                    let sc = s.f("baseScale") * (0.55 + life * 1.15);
                    let heat = (1.0 - life * 1.35).max(0.0);
                    let diss = ((life - 0.35) / 0.65).max(0.0) * 0.98;
                    cloud(
                        i,
                        p,
                        Vec3::new(age * s.f("rotSpeed"), s.f("ang"), age * 1.4),
                        Vec3::splat(sc),
                        heat,
                        diss,
                        s.f("seed"),
                        0.0,
                        yxz,
                    );
                    shown = true;
                }
            }
        }
        if !shown {
            hidden.push(i);
        }
    }
    for (i, s) in g.seeds("ringSmokeSeeds").iter().enumerate().take(46) {
        let s = S(s);
        let idx = 30 + i;
        let age = post - s.f("delay");
        if age > 0.0 && age < 1.65 {
            let life = age / 1.65;
            let ease = 1.0 - (1.0 - life).powf(2.6);
            let r = 2.6 + ease * s.f("speed") * 1.18;
            let y = 0.6
                + ((life * 1.4).min(1.0) * std::f32::consts::PI * 0.62).sin() * s.f("lift")
                + life * 0.9;
            let sc = s.f("baseScale") * (0.42 + ease * 1.05);
            let a = s.f("ang");
            cloud(
                idx,
                Vec3::new(a.cos() * r, y, a.sin() * r),
                Vec3::new(life * 2.2, a, life * 1.5),
                Vec3::new(sc * 1.15, sc * 0.85, sc * 1.15),
                (1.0 - life * 1.85).max(0.0),
                ((life - 0.38) / 0.62).max(0.0) * 0.98,
                s.f("seed"),
                0.0,
                yxz,
            );
        } else {
            hidden.push(idx);
        }
    }
    for (i, s) in g.seeds("mushroomSeeds").iter().enumerate().take(52) {
        let s = S(s);
        let idx = 76 + i;
        let age = post - s.f("delay");
        if age > 0.0 && age < 2.45 {
            let life = age / 2.45;
            let rise = 1.0 - (1.0 - life).powf(2.3);
            let cap = s.b("isCap");
            let r = if cap {
                s.f("capRadius") * (0.28 + rise * 1.05)
            } else {
                s.f("capRadius") * (0.75 + life * 0.45)
            };
            let y = 0.9 + rise * s.f("heightTarget");
            let sc = s.f("baseScale") * (0.38 + rise * 0.95);
            let heat = ((1.0 - life * 1.55) * if cap { 0.95 } else { 1.0 }).max(0.0);
            let a = s.f("ang") + life * 0.45;
            cloud(
                idx,
                Vec3::new(a.cos() * r, y, a.sin() * r),
                Vec3::new(life * 1.6, s.f("ang"), life * 1.2),
                Vec3::new(sc, sc * if cap { 0.82 } else { 1.08 }, sc),
                heat,
                ((life - 0.42) / 0.58).max(0.0) * 0.98,
                s.f("seed"),
                0.0,
                yxz,
            );
        } else {
            hidden.push(idx);
        }
    }
    let debris = g.seeds("debrisSeeds");
    for (i, d) in debris.iter().enumerate() {
        let d = S(d);
        let idx = 128 + i;
        let age = post - (d.f("delay") + d.f("tLand"));
        if age > 0.0 && age < 0.88 {
            let life = age / 0.88;
            let ease = 1.0 - (1.0 - life).powf(2.4);
            let land = d.f("r0") + d.f("rSpeed") * d.f("tLand");
            let a = d.f("ang");
            let r = land + ease * 1.1;
            let sc = d.f("dustScale") * (0.35 + ease * 1.05);
            cloud(
                idx,
                Vec3::new(a.cos() * r, 0.25 + ease * 1.45, a.sin() * r),
                Vec3::new(life * 2.5, a, life * 1.8),
                Vec3::new(sc * 1.2, sc * 0.78, sc * 1.2),
                0.25,
                ((life - 0.28) / 0.72).max(0.0) * 0.98,
                d.f("seed"),
                1.0,
                yxz,
            );
        } else {
            hidden.push(idx);
        }
    }
    let res_active = post > 0.65 && t < 4.78;
    let res_tail = if t > 3.7 {
        ((t - 3.7) / 1.05).min(1.0)
    } else {
        0.0
    };
    for (i, s) in g.seeds("residualSmokeSeeds").iter().enumerate().take(28) {
        let idx = 164 + i;
        if !res_active {
            hidden.push(idx);
            continue;
        }
        let s = S(s);
        let cyc = (post * 0.42 + s.f("phase")).rem_euclid(1.0);
        let y = 0.3 + cyc * 6.4;
        let x = s.f("x") + s.f("driftX") * cyc;
        let z = s.f("z") + s.f("driftZ") * cyc;
        let sc = s.f("baseScale") * (0.45 + (cyc * std::f32::consts::PI).sin() * 0.85);
        let diss = ((cyc - 0.55) / 0.45).max(0.0).max(res_tail) * 0.98;
        if diss < 0.96 {
            cloud(
                idx,
                Vec3::new(x, y, z),
                Vec3::new(cyc * 2.0, s.f("seed"), cyc * 1.4),
                Vec3::splat(sc),
                0.12 * (1.0 - cyc),
                diss,
                s.f("seed"),
                0.0,
                yxz,
            );
        } else {
            hidden.push(idx);
        }
    }
    for i in hidden {
        hide(&mut cm, &mut cp, i);
    }
    instances[15] = Some(cm);
    attributes[15].push(("aCloudParams", cp));

    // Slabs (sets the shared Euler to YXZ from here on).
    let retreat = if t > 3.75 {
        ((t - 3.75) / 1.0).min(1.0)
    } else {
        0.0
    };
    let slab_cool = if post >= 0.0 {
        (-post * 0.65).exp()
    } else {
        0.0
    };
    let slabs = g.seeds("slabSeeds");
    let mut sm = vec![0.0; slabs.len() * 16];
    let mut sh = vec![0.0; slabs.len()];
    for (i, s) in slabs.iter().enumerate() {
        let s = S(s);
        let age = post - s.f("delay");
        if age > 0.0 && retreat < 0.99 {
            let pop = (age / 0.14).min(1.0);
            let over = if pop < 1.0 {
                1.0 + (pop * std::f32::consts::PI).sin() * 0.24
            } else {
                1.0
            };
            let sink = retreat * retreat * 2.6;
            let fade = 1.0 - retreat * 0.82;
            let a = s.f("ang");
            let p = Vec3::new(
                a.cos() * s.f("radius"),
                -0.35 + pop * 0.35 - sink,
                a.sin() * s.f("radius"),
            );
            let q = euler(
                -s.f("tilt") * pop,
                -a + std::f32::consts::FRAC_PI_2,
                0.0,
                true,
            );
            put(
                &mut sm,
                i,
                compose(
                    p,
                    q,
                    Vec3::new(
                        s.f("sx") * fade,
                        s.f("sy") * pop * over * fade,
                        s.f("sz") * fade,
                    ),
                ),
            );
            sh[i] = slab_cool;
        } else {
            put(&mut sm, i, ZERO);
        }
    }
    yxz = true;
    instances[16] = Some(sm);
    attributes[16].push(("aHeat", sh));

    // Debris rocks.
    let mut dm = vec![0.0; debris.len() * 16];
    let mut dh = vec![0.0; debris.len()];
    for (i, d) in debris.iter().enumerate() {
        let d = S(d);
        let age = post - d.f("delay");
        let total = d.f("tLand") + 1.15;
        if age > 0.0 && age < total {
            let (y, r, rot) = if age < d.f("tLand") {
                let u = age / d.f("tLand");
                let apex = 4.0 * u * (1.0 - u);
                let max_h = d.f("vY") * d.f("vY") / (2.0 * d.f("g"));
                (
                    (max_h * apex.powf(0.86)).max(0.15),
                    d.f("r0") + d.f("rSpeed") * age,
                    1.0,
                )
            } else {
                let b = age - d.f("tLand");
                let land = d.f("r0") + d.f("rSpeed") * d.f("tLand");
                if b < 0.55 {
                    let bu = b / 0.55;
                    (
                        0.16 + (bu * std::f32::consts::PI).sin() * (d.f("vY") * 0.14),
                        land + d.f("rSpeed") * 0.35 * b,
                        0.55,
                    )
                } else {
                    (0.16, land + d.f("rSpeed") * 0.35 * 0.55, 0.0)
                }
            };
            let shrink = if age > total - 0.38 {
                ((total - age) / 0.38).max(0.001)
            } else {
                1.0
            };
            let a = d.f("ang");
            let q = euler(
                age * d.f("spinX") * rot,
                age * d.f("spinY") * rot,
                age * d.f("spinZ") * rot,
                yxz,
            );
            put(
                &mut dm,
                i,
                compose(
                    Vec3::new(a.cos() * r, y, a.sin() * r),
                    q,
                    Vec3::splat(d.f("scale") * shrink),
                ),
            );
            dh[i] = (1.0 - age * 0.9).max(0.0);
        } else {
            put(&mut dm, i, ZERO);
        }
    }
    instances[17] = Some(dm);
    attributes[17].push(("aHeat", dh));

    // Stars.
    let stars = g.seeds("starSeeds");
    let mut stm = vec![0.0; stars.len() * 16];
    let mut stf = vec![0.0; stars.len()];
    for (i, s) in stars.iter().enumerate() {
        let s = S(s);
        let age = post - s.f("delay");
        if age > 0.0 && age < s.f("life") {
            let u = age / s.f("life");
            let pop = (u * std::f32::consts::PI).sin();
            let r = s.f("rStart") + (s.f("rEnd") - s.f("rStart")) * (1.0 - (1.0 - u).powf(2.4));
            let y = s.f("yStart") + (s.f("yEnd") - s.f("yStart")) * (1.0 - (1.0 - u).powi(2));
            let a = s.f("ang");
            let q = euler(
                0.0,
                -a + std::f32::consts::FRAC_PI_2,
                s.f("rotZ") + u * 0.6,
                yxz,
            );
            let sc = (s.f("scale") * pop.powf(0.72)).max(0.001);
            put(
                &mut stm,
                i,
                compose(Vec3::new(a.cos() * r, y, a.sin() * r), q, Vec3::splat(sc)),
            );
            stf[i] = pop;
        } else {
            put(&mut stm, i, ZERO);
        }
    }
    instances[18] = Some(stm);
    attributes[18].push(("aFlash", stf));

    // Spikes.
    let spikes = g.seeds("spikeSeeds");
    let mut spm = vec![0.0; spikes.len() * 16];
    let mut spf = vec![0.0; spikes.len()];
    for (i, s) in spikes.iter().enumerate() {
        let s = S(s);
        let age = post - s.f("delay");
        if age > 0.0 && age < s.f("life") {
            let u = age / s.f("life");
            let thrust = 1.0 - (1.0 - u).powi(3);
            let fade = (1.0 - u.powf(1.8)).max(0.001);
            let dir = s.v("dir");
            let q = Quat::from_rotation_arc(Vec3::Y, dir.normalize());
            let sc = Vec3::new(
                s.f("width") * fade,
                s.f("maxLen") * (0.4 + thrust * 0.9) * fade,
                s.f("width") * fade,
            );
            put(&mut spm, i, compose(dir * (1.2 + thrust * 3.8), q, sc));
            spf[i] = 1.0 - u;
        } else {
            put(&mut spm, i, ZERO);
        }
    }
    instances[19] = Some(spm);
    attributes[19].push(("aFlash", spf));

    // Accent streaks: suction 0..48, speed lines 48..88, embers 88..178.
    let n_acc = 178;
    let mut am = vec![0.0; n_acc * 16];
    let mut aa = vec![0.0; n_acc];
    let mut ac = vec![0.0; n_acc * 3];
    let mut accent = |i: usize, p: Vec3, dir: Vec3, w: f32, len: f32, alpha: f32, c: [f32; 3]| {
        if alpha <= 0.01 {
            put(&mut am, i, ZERO);
            aa[i] = 0.0;
            return;
        }
        let q = Quat::from_rotation_arc(Vec3::Y, dir.normalize_or(Vec3::Y));
        put(&mut am, i, compose(p, q, Vec3::new(w, len, w)));
        aa[i] = alpha;
        ac[i * 3..i * 3 + 3].copy_from_slice(&c);
    };
    for (i, s) in g.seeds("suctionSeeds").iter().enumerate().take(48) {
        let s = S(s);
        if t >= 0.78 && t < impact {
            let u = (t - 0.78) / 0.22;
            let prog = (u * 1.45 + s.f("phase")).rem_euclid(1.0);
            let dir = s.v("dir");
            let mut p = dir * (s.f("dist") * (1.0 - prog));
            p.y += 0.3;
            let alpha = (prog * std::f32::consts::PI).sin() * u * 0.78;
            accent(
                i,
                p,
                -dir,
                0.55,
                s.f("len") * (0.6 + u * 0.9),
                alpha,
                [1.0, 0.78, 0.45],
            );
        } else {
            accent(i, Vec3::ZERO, Vec3::Y, 0.0, 0.0, 0.0, [0.0; 3]);
        }
    }
    for (i, s) in g.seeds("speedLineSeeds").iter().enumerate().take(40) {
        let s = S(s);
        let idx = 48 + i;
        if t < impact {
            let prog = (t / impact).powf(2.05);
            let mut c = g.start.lerp(g.target, prog);
            let flow = (t * 5.2 * s.f("speed") + s.f("offset")).rem_euclid(12.0) - 6.0;
            let (sa, sb) = (s.f("ang").cos() * s.f("rad"), s.f("ang").sin() * s.f("rad"));
            c.x += sa - g.flight.x * flow;
            c.y += sb * 0.4 - g.flight.y * flow;
            c.z += sb - g.flight.z * flow;
            let alpha = (t / 0.15).min(1.0) * 0.52;
            accent(idx, c, g.flight, 0.42, s.f("len"), alpha, [1.0, 0.74, 0.36]);
        } else {
            accent(idx, Vec3::ZERO, Vec3::Y, 0.0, 0.0, 0.0, [0.0; 3]);
        }
    }
    let ember_tail = if t > 4.0 {
        (1.0 - (t - 4.0) / 0.78).max(0.0)
    } else {
        1.0
    };
    for (i, e) in g.seeds("emberSeeds").iter().enumerate().take(90) {
        let e = S(e);
        let idx = 88 + i;
        if post >= 0.0 && ember_tail > 0.01 {
            let cyc = (post * 0.48 + e.f("phase")).rem_euclid(1.0);
            let ang = e.f("ang") + cyc * e.f("swirl") * 3.0;
            let rad = e.f("r0") * (0.85 + cyc * 0.35);
            let y = 0.25 + cyc * e.f("riseSpeed") * 3.2;
            let p = Vec3::new(ang.cos() * rad, y, ang.sin() * rad);
            let dir = Vec3::new(-ang.sin() * 0.25, 1.0, ang.cos() * 0.25).normalize();
            let alpha = (cyc * std::f32::consts::PI).sin() * ember_tail * 0.85;
            let sz = e.f("size");
            if e.b("isHot") {
                accent(idx, p, dir, sz * 5.0, sz * 2.2, alpha, [1.0, 0.85, 0.42]);
            } else {
                accent(idx, p, dir, sz * 4.5, sz * 1.9, alpha, [0.98, 0.42, 0.16]);
            }
        } else {
            accent(idx, Vec3::ZERO, Vec3::Y, 0.0, 0.0, 0.0, [0.0; 3]);
        }
    }
    instances[20] = Some(am);
    attributes[20].push(("aAlpha", aa));
    attributes[20].push(("aColor", ac));

    MeteorFrame {
        locals,
        uniforms,
        instances,
        attributes,
        env_darkness,
    }
}

/// Hue of linear RGB, degrees, with saturation.
fn hue_sat(c: [f32; 3]) -> (f32, f32, f32) {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = mx - mn;
    let h = if d < 1e-6 {
        0.0
    } else if mx == c[0] {
        60.0 * ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if mx == c[1] {
        60.0 * ((c[2] - c[0]) / d + 2.0)
    } else {
        60.0 * ((c[0] - c[1]) / d + 4.0)
    };
    (h, if mx > 0.0 { d / mx } else { 0.0 }, mx)
}

fn from_hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 % 6 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

/// The recolour: warm (fire) colours rotate by `shift` degrees, keeping
/// saturation and value; smoke, rock, dust and ink stay.
pub fn recolor(c: [f32; 3], shift: f32) -> [f32; 3] {
    let (h, s, v) = hue_sat(c);
    if s < 0.25 || !(0.0..75.0).contains(&h) {
        return c;
    }
    from_hsv((h + shift).rem_euclid(360.0), s, v)
}

/// Degrees to rotate the library's warm palette so its "bright" colour
/// takes the hue of `target` (linear RGB).
pub fn hue_shift_to(target: [f32; 3]) -> f32 {
    let bright = Graph::builtin()
        .colors
        .iter()
        .find(|c| c.0 == "bright")
        .map_or([1.0, 0.3, 0.03], |c| c.1);
    hue_sat(target).0 - hue_sat(bright).0
}

// --- Textures: a tiny anti-aliased rasterizer standing in for canvas 2D. ---

/// An RGBA float canvas with source-over compositing.
struct Canvas {
    size: usize,
    px: Vec<[f32; 4]>,
}

impl Canvas {
    fn new(size: usize, fill: [f32; 4]) -> Self {
        Self {
            size,
            px: vec![fill; size * size],
        }
    }

    fn blend(&mut self, x: usize, y: usize, c: [f32; 4], cover: f32) {
        let a = (c[3] * cover).clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let d = &mut self.px[y * self.size + x];
        let out_a = a + d[3] * (1.0 - a);
        for k in 0..3 {
            d[k] = if out_a > 0.0 {
                (c[k] * a + d[k] * d[3] * (1.0 - a)) / out_a
            } else {
                0.0
            };
        }
        d[3] = out_a;
    }

    /// Paints where `sdf(x, y)` (signed distance in pixels, negative inside)
    /// covers, with one pixel of anti-aliasing, inside a bounding box.
    fn shape(&mut self, bbox: (f32, f32, f32, f32), c: [f32; 4], sdf: impl Fn(f32, f32) -> f32) {
        let n = self.size as f32;
        let x0 = (bbox.0.floor().max(0.0)) as usize;
        let y0 = (bbox.1.floor().max(0.0)) as usize;
        let x1 = (bbox.2.ceil().min(n - 1.0)).max(0.0) as usize;
        let y1 = (bbox.3.ceil().min(n - 1.0)).max(0.0) as usize;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let d = sdf(x as f32 + 0.5, y as f32 + 0.5);
                let cover = (0.5 - d).clamp(0.0, 1.0);
                if cover > 0.0 {
                    self.blend(x, y, c, cover);
                }
            }
        }
    }

    fn stroke_segment(&mut self, a: (f32, f32), b: (f32, f32), w: f32, c: [f32; 4]) {
        let r = w * 0.5;
        let bbox = (
            a.0.min(b.0) - r - 1.0,
            a.1.min(b.1) - r - 1.0,
            a.0.max(b.0) + r + 1.0,
            a.1.max(b.1) + r + 1.0,
        );
        self.shape(bbox, c, |x, y| {
            let (px, py) = (x - a.0, y - a.1);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l2 = (dx * dx + dy * dy).max(1e-6);
            let t = ((px * dx + py * dy) / l2).clamp(0.0, 1.0);
            ((px - dx * t).powi(2) + (py - dy * t).powi(2)).sqrt() - r
        });
    }

    /// A polyline stroked as one path (no double-blending at joints).
    fn stroke_path(&mut self, pts: &[(f32, f32)], w: f32, c: [f32; 4]) {
        if pts.len() < 2 {
            return;
        }
        let r = w * 0.5;
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in pts {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
            x1 = x1.max(p.0);
            y1 = y1.max(p.1);
        }
        let segs: Vec<((f32, f32), (f32, f32))> = pts.windows(2).map(|s| (s[0], s[1])).collect();
        self.shape(
            (x0 - r - 1.0, y0 - r - 1.0, x1 + r + 1.0, y1 + r + 1.0),
            c,
            |x, y| {
                segs.iter()
                    .map(|(a, b)| {
                        let (px, py) = (x - a.0, y - a.1);
                        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                        let l2 = (dx * dx + dy * dy).max(1e-6);
                        let t = ((px * dx + py * dy) / l2).clamp(0.0, 1.0);
                        ((px - dx * t).powi(2) + (py - dy * t).powi(2)).sqrt()
                    })
                    .fold(f32::MAX, f32::min)
                    - r
            },
        );
    }

    fn ring(&mut self, cx: f32, cy: f32, r: f32, w: f32, c: [f32; 4]) {
        let o = r + w;
        self.shape((cx - o, cy - o, cx + o, cy + o), c, |x, y| {
            (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r).abs() - w * 0.5
        });
    }

    fn disc(&mut self, cx: f32, cy: f32, r: f32, c: [f32; 4]) {
        self.shape(
            (cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0),
            c,
            |x, y| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r,
        );
    }

    /// A filled radial gradient inside radius `r1` (stops: offset, rgba).
    fn radial(
        &mut self,
        cx: f32,
        cy: f32,
        r0: f32,
        r1: f32,
        stops: &[(f32, [f32; 4])],
        clip: Option<f32>,
    ) {
        let n = self.size;
        for y in 0..n {
            for x in 0..n {
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
                let cover = clip.map_or(1.0, |c| (c - d + 0.5).clamp(0.0, 1.0));
                if cover <= 0.0 {
                    continue;
                }
                let t = ((d - r0) / (r1 - r0)).clamp(0.0, 1.0);
                let mut col = stops[stops.len() - 1].1;
                for w in stops.windows(2) {
                    if t <= w[1].0 {
                        let k = ((t - w[0].0) / (w[1].0 - w[0].0).max(1e-6)).clamp(0.0, 1.0);
                        col = std::array::from_fn(|i| w[0].1[i] + (w[1].1[i] - w[0].1[i]) * k);
                        break;
                    }
                }
                if t <= stops[0].0 {
                    col = stops[0].1;
                }
                self.blend(x, y, col, cover);
            }
        }
    }

    /// To sRGB-encoded RGBA8 (canvas pixels are already sRGB), rows flipped
    /// so v = 0 is the bottom as in three.js.
    fn into_texture(self, srgb: bool) -> TextureData {
        let n = self.size;
        let mut rgba = Vec::with_capacity(n * n * 4);
        for y in (0..n).rev() {
            for x in 0..n {
                let p = self.px[y * n + x];
                for c in p {
                    rgba.push((c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
                }
            }
        }
        TextureData {
            width: n as u32,
            height: n as u32,
            rgba,
            srgb,
        }
    }
}

/// The meteor-strike's generated textures. They take over a second of CPU
/// to paint (more in wasm), so the clients load them baked as PNGs from
/// `assets/vfx/` (FATE-37 VFX prewarm); [`rune_texture`] and
/// [`crater_texture`] stay the source of truth, and a test checks the files
/// match them.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MeteorTexture {
    /// The rune circle (`uMap`), sRGB colour.
    Rune,
    /// The crater data texture (`uCraterMap`), linear data.
    Crater,
}

impl MeteorTexture {
    /// Both.
    pub const ALL: [Self; 2] = [Self::Rune, Self::Crater];

    /// The texture behind a library uniform name, if it is one of these.
    pub fn for_uniform(name: &str) -> Option<Self> {
        match name {
            "uMap" => Some(Self::Rune),
            "uCraterMap" => Some(Self::Crater),
            _ => None,
        }
    }

    /// The baked PNG's repo path.
    pub fn asset_path(self) -> &'static str {
        match self {
            Self::Rune => "assets/vfx/meteor-rune.png",
            Self::Crater => "assets/vfx/meteor-crater.png",
        }
    }

    /// Whether the texture holds sRGB colour (else linear data).
    pub fn srgb(self) -> bool {
        self == Self::Rune
    }

    /// Paints it (slow: the baked PNG is the fast path).
    pub fn generate(self) -> TextureData {
        match self {
            Self::Rune => rune_texture(1024),
            Self::Crater => crater_texture(1024),
        }
    }
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> [f32; 4] {
    [r / 255.0, g / 255.0, b / 255.0, a]
}

/// `createRuneCircleTexture`, at `size` texels (the library uses 1024).
pub fn rune_texture(size: usize) -> TextureData {
    let k = size as f32 / 1024.0;
    let half = size as f32 * 0.5;
    let mut c = Canvas::new(size, [0.0; 4]);
    c.radial(
        half,
        half,
        20.0 * k,
        half * 0.94,
        &[
            (0.0, rgba(255.0, 190.0, 90.0, 0.20)),
            (0.55, rgba(255.0, 85.0, 30.0, 0.14)),
            (0.86, rgba(255.0, 65.0, 25.0, 0.08)),
            (1.0, rgba(0.0, 0.0, 0.0, 0.0)),
        ],
        Some(half * 0.94),
    );
    for (r, w, a) in [
        (0.9, 6.0, 0.95),
        (0.84, 2.5, 0.72),
        (0.68, 4.5, 0.9),
        (0.62, 2.0, 0.65),
        (0.36, 3.5, 0.85),
    ] {
        c.ring(half, half, half * r, w * k, rgba(255.0, 225.0, 160.0, a));
    }
    for j in 0..2 {
        let pts: Vec<(f32, f32)> = (0..=6)
            .map(|i| {
                let a =
                    i as f32 / 6.0 * std::f32::consts::TAU + j as f32 * std::f32::consts::PI / 6.0;
                (half + a.cos() * half * 0.68, half + a.sin() * half * 0.68)
            })
            .collect();
        c.stroke_path(&pts, 3.0 * k, rgba(255.0, 175.0, 95.0, 0.78));
    }
    for i in 0..48 {
        let a = i as f32 / 48.0 * std::f32::consts::TAU;
        let major = i % 4 == 0;
        let (r0, r1) = if major { (0.69, 0.83) } else { (0.73, 0.8) };
        let col = if major {
            rgba(255.0, 240.0, 195.0, 0.95)
        } else {
            rgba(255.0, 160.0, 85.0, 0.65)
        };
        c.stroke_segment(
            (half + a.cos() * half * r0, half + a.sin() * half * r0),
            (half + a.cos() * half * r1, half + a.sin() * half * r1),
            if major { 4.5 } else { 2.2 } * k,
            col,
        );
    }
    for i in 0..8 {
        let a = i as f32 / 8.0 * std::f32::consts::TAU;
        let rot = |x: f32, y: f32| {
            (
                half + x * a.cos() - y * a.sin(),
                half + x * a.sin() + y * a.cos(),
            )
        };
        let quad = [
            rot(half * 0.44, 0.0),
            rot(half * 0.56, -12.0 * k),
            rot(half * 0.52, 0.0),
            rot(half * 0.56, 12.0 * k),
        ];
        let (x0, y0, x1, y1) = quad
            .iter()
            .fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| {
                (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
            });
        c.shape(
            (x0 - 1.0, y0 - 1.0, x1 + 1.0, y1 + 1.0),
            rgba(255.0, 232.0, 175.0, 0.92),
            |x, y| polygon_sdf(&quad, x, y),
        );
    }
    c.into_texture(true)
}

/// Signed distance to a polygon (negative inside).
fn polygon_sdf(p: &[(f32, f32)], x: f32, y: f32) -> f32 {
    let mut d = f32::MAX;
    let mut inside = false;
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
        d = d.min(((x - a.0 - dx * t).powi(2) + (y - a.1 - dy * t).powi(2)).sqrt());
        if (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            inside = !inside;
        }
    }
    if inside { -d } else { d }
}

/// mulberry32, as in the library.
pub struct Mulberry32(u32);

impl Mulberry32 {
    /// Seeded.
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }

    /// Next value in 0..1.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let a = self.0;
        let mut t = (a ^ (a >> 15)).wrapping_mul(1 | a);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        ((t ^ (t >> 14)) as f64 / 4_294_967_296.0) as f32
    }
}

/// `createCraterDataTexture`, at `size` texels (the library uses 2048).
/// Channels are data: red cracks, green streaks and spots, blue the
/// scorch gradient.
pub fn crater_texture(size: usize) -> TextureData {
    let k = size as f32 / 2048.0;
    let half = size as f32 * 0.5;
    let mut rand = Mulberry32::new(991_123);
    let mut c = Canvas::new(size, [0.0, 0.0, 0.0, 1.0]);
    c.radial(
        half,
        half,
        20.0 * k,
        half * 0.94,
        &[
            (0.0, rgba(0.0, 145.0, 255.0, 1.0)),
            (0.24, rgba(0.0, 175.0, 240.0, 1.0)),
            (0.52, rgba(0.0, 195.0, 205.0, 1.0)),
            (0.78, rgba(0.0, 140.0, 115.0, 1.0)),
            (0.95, rgba(0.0, 0.0, 0.0, 1.0)),
        ],
        None,
    );
    for i in 0..120 {
        let a = i as f32 / 120.0 * std::f32::consts::TAU + (rand.next() - 0.5) * 0.12;
        let g = 120.0 + (rand.next() * 130.0).floor();
        let w = 3.0 + rand.next() * 12.0;
        let r0 = 40.0 + rand.next() * 140.0;
        let r1 = 360.0 + rand.next() * 540.0;
        c.stroke_segment(
            (half + a.cos() * r0 * k, half + a.sin() * r0 * k),
            (
                half + (a + 0.05).cos() * r1 * k,
                half + (a + 0.05).sin() * r1 * k,
            ),
            w * k,
            rgba(0.0, g, 0.0, 0.52),
        );
    }
    for _ in 0..280 {
        let a = rand.next() * std::f32::consts::TAU;
        let dist = rand.next().sqrt() * half * 0.88;
        let r = 12.0 + rand.next() * 44.0;
        let g = 95.0 + (rand.next() * 155.0).floor();
        c.disc(
            half + a.cos() * dist,
            half + a.sin() * dist,
            r * k,
            rgba(0.0, g, 0.0, 0.25),
        );
    }
    #[allow(clippy::too_many_arguments)]
    fn crack(
        c: &mut Canvas,
        rand: &mut Mulberry32,
        k: f32,
        half: f32,
        x0: f32,
        y0: f32,
        angle: f32,
        len: f32,
        width: f32,
        depth: u32,
    ) {
        if depth == 0 || len < 22.0 {
            return;
        }
        let (mut cx, mut cy, mut a) = (x0, y0, angle);
        let steps = 9 + (rand.next() * 6.0).floor() as u32;
        let seg = len / steps as f32;
        let mut pts = vec![(half + cx * k, half + cy * k)];
        for s in 0..steps {
            a += (rand.next() - 0.5) * 0.56;
            cx += a.cos() * seg;
            cy += a.sin() * seg;
            pts.push((half + cx * k, half + cy * k));
            if s >= 1 && s < steps - 1 && rand.next() < 0.45 && depth > 1 {
                let sign = if rand.next() > 0.5 { 1.0 } else { -1.0 };
                let ba = a + sign * (0.4 + rand.next() * 0.38);
                let bl = len * (0.44 + rand.next() * 0.16);
                crack(
                    c,
                    rand,
                    k,
                    half,
                    cx,
                    cy,
                    ba,
                    bl,
                    (width * 0.54).max(0.95),
                    depth - 1,
                );
            }
        }
        c.stroke_path(&pts, width * 2.05 * k, rgba(185.0, 0.0, 0.0, 0.34));
        c.stroke_path(&pts, width * k, rgba(255.0, 0.0, 0.0, 0.98));
    }
    for i in 0..24 {
        let ang = i as f32 / 24.0 * std::f32::consts::TAU + (rand.next() - 0.5) * 0.18;
        let start = 6.0 + rand.next() * 22.0;
        let major = i % 2 == 0;
        let len = if major {
            580.0 + rand.next() * 310.0
        } else {
            290.0 + rand.next() * 250.0
        };
        let w = if major {
            2.15 + rand.next() * 1.25
        } else {
            1.25 + rand.next() * 0.8
        };
        crack(
            &mut c,
            &mut rand,
            k,
            half,
            ang.cos() * start,
            ang.sin() * start,
            ang,
            len,
            w,
            if major { 3 } else { 2 },
        );
    }
    for (base, lw, amp) in [(135.0f32, 1.85, 14.0f32), (315.0, 1.35, 22.0)] {
        let pts: Vec<(f32, f32)> = (0..=128)
            .map(|i| {
                let a = i as f32 / 128.0 * std::f32::consts::TAU;
                let j = (a * 11.0).sin() * amp + (a * 23.0 + base).cos() * (amp * 0.45);
                (
                    half + a.cos() * (base + j) * k,
                    half + a.sin() * (base + j) * k,
                )
            })
            .collect();
        c.stroke_path(&pts, lw * 2.0 * k, rgba(185.0, 0.0, 0.0, 0.30));
        c.stroke_path(&pts, lw * k, rgba(255.0, 0.0, 0.0, 0.88));
    }
    c.into_texture(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// World matrices and uniforms match the library's own `seek(t)` at six
    /// times across the effect (fixture from `tools/vfx-port/dump_meteor.mjs`).
    #[test]
    fn the_port_matches_the_library_choreography() {
        let g = Graph::builtin();
        let fx: Value = serde_json::from_str(include_str!("testdata/meteor-fixture.json")).unwrap();
        let graph: Value =
            serde_json::from_str(include_str!("ported/meteor-strike/graph.json")).unwrap();
        let uuid_of_draw = |d: usize| {
            graph["objects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["draw"].as_u64() == Some(d as u64))
                .unwrap()["uuid"]
                .as_str()
                .unwrap()
                .to_string()
        };
        for sample in fx.as_array().unwrap() {
            let t = f(&sample["t"]);
            let frame = evaluate(g, t);
            assert!(
                (frame.env_darkness - f(&sample["envDarkness"])).abs() < 1e-4,
                "t={t}"
            );
            for (d, world, vis) in frame.draws(g, Mat4::IDENTITY) {
                let want = &sample["objects"][uuid_of_draw(d)];
                // The fixture has each object's own flag. Inside a hidden
                // group the library keeps stale flags from earlier frames,
                // which never show; compare only under visible parents.
                let node = g.nodes.iter().position(|n| n.draw == Some(d)).unwrap();
                let parent_visible = g.nodes[node].parent.is_none_or(|p| {
                    let mut i = Some(p);
                    let mut v = true;
                    while let Some(k) = i {
                        v &= frame.locals[k].3;
                        i = g.nodes[k].parent;
                    }
                    v
                });
                if parent_visible {
                    let local = frame.locals[node].3;
                    assert_eq!(
                        local,
                        want["visible"].as_bool().unwrap(),
                        "draw {d} visibility at t={t}"
                    );
                }
                if !vis {
                    continue;
                }
                let w: Vec<f32> = want["world"].as_array().unwrap().iter().map(f).collect();
                for (a, b) in world.to_cols_array().iter().zip(&w) {
                    assert!(
                        (a - b).abs() < 2e-3 * (1.0 + b.abs()),
                        "draw {d} world at t={t}: {a} vs {b}"
                    );
                }
                if let (Some(inst), Some(first)) = (&frame.instances[d], want["first"].as_array()) {
                    for (a, b) in inst[..16].iter().zip(first.iter().map(f)) {
                        assert!(
                            (a - b).abs() < 2e-3 * (1.0 + b.abs()),
                            "draw {d} instance 0 at t={t}: {a} vs {b}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn recolor_turns_fire_cyan_and_leaves_smoke() {
        let shift = hue_shift_to(fate_core::visual::hex_to_linear("#6ff2ff"));
        let bright = Graph::builtin()
            .colors
            .iter()
            .find(|c| c.0 == "bright")
            .unwrap()
            .1;
        let r = recolor(bright, shift);
        assert!(r[2] > r[0] && r[1] > r[0], "{r:?}");
        let smoke = Graph::builtin()
            .colors
            .iter()
            .find(|c| c.0 == "smokeMid")
            .unwrap()
            .1;
        assert_eq!(recolor(smoke, shift), smoke);
    }

    /// The baked PNGs in `assets/vfx/` are exactly what the generators
    /// paint. `FATE_BLESS=1` rewrites them.
    #[test]
    fn baked_textures_match_the_generator() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for kind in MeteorTexture::ALL {
            let t = kind.generate();
            let path = root.join(kind.asset_path());
            if std::env::var_os("FATE_BLESS").is_some() {
                let mut out = Vec::new();
                {
                    let mut enc = png::Encoder::new(&mut out, t.width, t.height);
                    enc.set_color(png::ColorType::Rgba);
                    enc.set_depth(png::BitDepth::Eight);
                    enc.set_compression(png::Compression::High);
                    enc.write_header()
                        .and_then(|mut w| w.write_image_data(&t.rgba))
                        .expect("encode");
                }
                std::fs::write(&path, out).expect("write the baked PNG");
                continue;
            }
            let bytes = std::fs::read(&path).expect("baked PNG (FATE_BLESS=1 writes it)");
            let mut r = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .expect("png");
            let mut buf = vec![0; r.output_buffer_size().expect("size")];
            let info = r.next_frame(&mut buf).expect("frame");
            assert_eq!((info.width, info.height), (t.width, t.height), "{kind:?}");
            // Trigonometry can differ in the last bit between platforms, so
            // compare with a tolerance far below any real change.
            let (mut sum, mut max) = (0u64, 0u8);
            for (a, b) in buf[..info.buffer_size()].iter().zip(&t.rgba) {
                let d = a.abs_diff(*b);
                sum += u64::from(d);
                max = max.max(d);
            }
            let mean = sum as f64 / t.rgba.len() as f64;
            assert!(
                mean < 0.05 && max <= 8,
                "{kind:?}: mean {mean:.4}, max {max}; rerun with FATE_BLESS=1"
            );
        }
    }

    #[test]
    fn textures_draw_rings_and_cracks() {
        let rune = rune_texture(256);
        let at = |t: &TextureData, x: u32, y: u32| {
            t.rgba[((y * t.width + x) * 4) as usize..][..4].to_vec()
        };
        // The outer ring at 0.9 × half, on the +x axis.
        assert!(at(&rune, 128 + 115, 128)[3] > 150);
        assert!(at(&rune, 2, 2)[3] < 5);
        let crater = crater_texture(512);
        let red: u32 = crater
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u32::from(p[0] > 128))
            .sum();
        assert!(red > 500, "cracks drawn: {red}");
        let mut m = Mulberry32::new(991_123);
        let first = m.next();
        assert!((0.0..1.0).contains(&first));
    }
}
