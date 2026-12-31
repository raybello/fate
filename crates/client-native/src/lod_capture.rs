//! `--lod-capture <dir>` (FATE-127): what the model LODs change on screen.
//!
//! - `switch.csv`: every model with a LOD chain, drawn alone at each of its
//!   class's switch distances with LODs on and off. `rms` is the difference
//!   over the model's pixels, 0 to 255, and `rms_1px` the difference the
//!   full model makes when the view turns by one pixel: a switch smaller
//!   than that is lost in any camera movement.
//! - `switch/<model>-<level>.png`: the middle of those two pictures, off on
//!   the left.
//! - `<scene>-on.png` and `<scene>-off.png`: the same tick of the fleet and
//!   of Mission 1 with and without LODs.
//! - `fade-<model>.png`: one switch's cross-fade, the model's middle at
//!   twice the size at a quarter of `fade_s` apart, from the full mesh
//!   fully in to the coarser level fully in, and `fade.csv` the triangles
//!   drawn in each.

use std::io::Write as _;
use std::path::Path;

use anyhow::{Context, Result};
use fate_core::lods::ModelLods;
use fate_core::{Mat4, Vec3};
use fate_render::{Camera, Image, MaterialId, MeshId, RenderConfig, Renderer};

use crate::demo::{Demo, showcase::UploadedModel};

/// (file name, scene id, ticks before the captured frame).
const FRAMES: &[(&str, &str, u32)] = &[
    ("fleet", "bench.fleet30", 300),
    ("m1", "test.m1.autoplay", 2400),
    ("camp", "test.camp", 120),
];

fn renderer() -> Result<Renderer> {
    let mut cfg = RenderConfig::new(1920, 1080);
    cfg.vsync = false;
    Ok(pollster::block_on(Renderer::headless(cfg))?)
}

/// Runs the capture; `root` is the repo. See the module docs.
pub fn run(out: &Path, root: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    fade(
        out,
        "assets/vehicles/semi_tractor/semi_tractor.glb",
        "semi_tractor",
    )?;
    switches(out, root)?;
    for (name, scene, ticks) in FRAMES {
        let mut r = renderer()?;
        let mut d = Demo::new(&mut r, scene, 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        for _ in 0..*ticks {
            let _ = d.frame(&mut r, fate_core::DT_F64, "");
        }
        for on in [true, false] {
            r.set_model_lods(on);
            // No time passes, so both show the same tick.
            let f = d.frame(&mut r, 0.0, "");
            let img = r.capture(f);
            let tag = if on { "on" } else { "off" };
            crate::save_png(&out.join(format!("{name}-{tag}.png")), &img)?;
            let st = r.stats();
            println!(
                "{name} {tag}: {} triangles, {} in the shadow passes, {} draws",
                st.triangles, st.shadow_triangles, st.draw_calls
            );
        }
    }
    Ok(())
}

fn switches(out: &Path, root: &Path) -> Result<()> {
    std::fs::create_dir_all(out.join("switch"))?;
    let mut csv = std::fs::File::create(out.join("switch.csv"))?;
    writeln!(
        csv,
        "model,level,distance_m,triangles_full,triangles_lod,rms,rms_1px"
    )?;
    let lods = ModelLods::builtin();
    for (dir, class) in [
        ("assets/vehicles", "vehicle"),
        ("assets/props", "prop"),
        ("assets/enemies", "enemy"),
        ("assets/weapons", "weapon"),
    ] {
        let mut ids: Vec<String> = std::fs::read_dir(root.join(dir))?
            .filter_map(|e| Some(e.ok()?.file_name().to_string_lossy().to_string()))
            .filter(|id| root.join(dir).join(id).join(format!("{id}.glb")).is_file())
            .collect();
        ids.sort();
        for id in ids {
            let mut r = renderer()?;
            let Some(m) = UploadedModel::load(&mut r, &format!("{dir}/{id}/{id}.glb")) else {
                continue;
            };
            let mut draws: Vec<(MeshId, MaterialId, Mat4)> = Vec::new();
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for (name, node) in &m.model.nodes {
                for ((mesh, mat), (data, _)) in m.draws[name].iter().zip(&node.primitives) {
                    draws.push((*mesh, *mat, node.world));
                    for p in &data.positions {
                        let p = node.world.transform_point3(Vec3::from(*p));
                        (lo, hi) = (lo.min(p), hi.max(p));
                    }
                }
            }
            let (centre, radius) = ((lo + hi) * 0.5, (hi - lo).length() * 0.5);
            for (i, s) in lods.class(class).iter().enumerate() {
                // Just past the switch of every mesh.
                let distance = s.distance_m * 1.02 + radius;
                let eye = centre + Vec3::new(0.55, 0.3, 0.78).normalize() * distance;
                let mut shot = |on: bool, turn: f32| -> (Image, u64) {
                    r.set_model_lods(on);
                    let mut cam = Camera::look_at(eye, centre);
                    let right = (centre - eye).cross(Vec3::Y).normalize();
                    // One pixel of the view, at the model.
                    let px = 2.0 * distance * (cam.fov_y * 0.5).tan() / 1080.0;
                    cam.target += right * px * turn;
                    let mut f = r.begin_frame(&cam);
                    for (mesh, mat, at) in &draws {
                        f.draw(*mesh, *mat, *at);
                    }
                    let img = r.capture(f);
                    (img, r.stats().triangles)
                };
                let (off, full) = shot(false, 0.0);
                let (on, less) = shot(true, 0.0);
                let (moved, _) = shot(false, 1.0);
                crate::save_png(
                    &out.join(format!("switch/{id}-{}.png", i + 1)),
                    &pair(&off, &on),
                )?;
                // The model's pixels, about: its share of the view.
                let px = 1080.0 * radius / (2.0 * distance * (0.5f32 * 60f32.to_radians()).tan());
                let area = std::f64::consts::PI * f64::from(px).powi(2) * 0.5;
                writeln!(
                    csv,
                    "{id},{},{:.1},{full},{less},{:.3},{:.3}",
                    i + 1,
                    distance,
                    rms(&off, &on, area),
                    rms(&off, &moved, area)
                )?;
            }
        }
    }
    println!("wrote {}", out.join("switch.csv").display());
    Ok(())
}

/// One switch's cross-fade: the model drawn near (the full mesh), then from
/// past its first switch while renderer time moves a quarter of `fade_s`
/// a frame.
fn fade(out: &Path, glb: &str, id: &str) -> Result<()> {
    let mut r = renderer()?;
    let m = UploadedModel::load(&mut r, glb).context("model")?;
    let mut draws: Vec<(MeshId, MaterialId, Mat4)> = Vec::new();
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for (name, node) in &m.model.nodes {
        for ((mesh, mat), (data, _)) in m.draws[name].iter().zip(&node.primitives) {
            draws.push((*mesh, *mat, node.world));
            for p in &data.positions {
                let p = node.world.transform_point3(Vec3::from(*p));
                (lo, hi) = (lo.min(p), hi.max(p));
            }
        }
    }
    let (centre, radius) = ((lo + hi) * 0.5, (hi - lo).length() * 0.5);
    let dir = Vec3::new(0.55, 0.3, 0.78).normalize();
    let fade_s = ModelLods::builtin().fade_s;
    let mut csv = std::fs::File::create(out.join("fade.csv"))?;
    writeln!(csv, "frame,fade,triangles")?;
    let shot = |r: &mut Renderer, distance: f32| -> (Image, u64) {
        let cam = Camera::look_at(centre + dir * (distance + radius), centre);
        let mut f = r.begin_frame(&cam);
        for (mesh, mat, at) in &draws {
            f.draw(*mesh, *mat, *at);
        }
        let img = r.capture(f);
        (img, r.stats().triangles)
    };
    shot(&mut r, 8.0);
    let mut frames = Vec::new();
    for k in 0..5 {
        if k > 0 {
            r.update(fade_s / 4.0);
        }
        let (img, tris) = shot(&mut r, 40.0);
        writeln!(csv, "{k},{:.2},{tris}", k as f32 / 4.0)?;
        println!("fade {id} {:.2}: {tris} triangles", k as f32 / 4.0);
        frames.push(img);
    }
    crate::save_png(&out.join(format!("fade-{id}.png")), &strip(&frames, 200, 2))?;
    Ok(())
}

/// The middle `size` pixels of each of `frames`, scaled up `zoom` times
/// with no filtering (so the dither shows), side by side.
fn strip(frames: &[Image], size: u32, zoom: u32) -> Image {
    let side = size * zoom;
    let width = side * frames.len() as u32;
    let mut rgba = vec![0u8; (width * side * 4) as usize];
    for (n, img) in frames.iter().enumerate() {
        let (x0, y0) = ((img.width - size) / 2, (img.height - size) / 2);
        for y in 0..side {
            for x in 0..side {
                let src = (((y0 + y / zoom) * img.width + x0 + x / zoom) * 4) as usize;
                let dst = ((y * width + n as u32 * side + x) * 4) as usize;
                rgba[dst..dst + 4].copy_from_slice(&img.rgba[src..src + 4]);
            }
        }
    }
    Image {
        width,
        height: side,
        rgba,
    }
}

/// The middle of `a` (left) and `b` (right), side by side.
fn pair(a: &Image, b: &Image) -> Image {
    const S: u32 = 360;
    let (x0, y0) = ((a.width - S) / 2, (a.height - S) / 2);
    let mut rgba = Vec::with_capacity((S * 2 * S * 4) as usize);
    for y in y0..y0 + S {
        for i in [a, b] {
            let at = ((y * i.width + x0) * 4) as usize;
            rgba.extend_from_slice(&i.rgba[at..at + (S * 4) as usize]);
        }
    }
    Image {
        width: S * 2,
        height: S,
        rgba,
    }
}

/// Root mean square difference per channel over `area` pixels.
fn rms(a: &Image, b: &Image, area: f64) -> f64 {
    let sum: f64 = a
        .rgba
        .iter()
        .zip(&b.rgba)
        .map(|(x, y)| (f64::from(*x) - f64::from(*y)).powi(2))
        .sum();
    (sum / (3.0 * area.max(1.0))).sqrt()
}
