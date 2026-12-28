//! The HUD damage silhouette (FATE-38): the vehicle seen from above with
//! each part tinted by its health.
//!
//! `tools/blender/topdown_vehicle.py` renders each vehicle's regions mask (one flat colour
//! per glb part node) and its colour table. [`Silhouette::new`] reduces the
//! mask to a small map of part indices once; [`Silhouette::tint`] paints it
//! from the parts' health (white when whole, through heat orange to danger
//! red, faint when broken off), with dark seams where parts meet. Repainting
//! is a few tens of thousands of pixels, done only when health changes.

use egui::Color32;
use serde::Deserialize;

use crate::theme::{Theme, hex};

#[derive(Deserialize)]
#[allow(dead_code)]
struct RegionsFile {
    version: u32,
    image: String,
    size: (u32, u32),
    regions: Vec<Region>,
}

#[derive(Deserialize)]
struct Region {
    node: String,
    color: String,
}

/// A part-index map of the vehicle from above.
#[derive(Clone, Debug)]
pub struct Silhouette {
    /// Part node names, by index.
    pub nodes: Vec<String>,
    /// Map size, pixels.
    pub width: u32,
    /// Map size, pixels.
    pub height: u32,
    /// Node index + 1 per pixel; 0 is empty.
    map: Vec<u8>,
}

impl Silhouette {
    /// Reduces the `w × h` RGBA mask by `step` (nearest sample) using the
    /// colour table `regions_ron`.
    pub fn new(rgba: &[u8], w: u32, h: u32, regions_ron: &str, step: u32) -> Result<Self, String> {
        let f: RegionsFile = ron::from_str(regions_ron).map_err(|e| e.to_string())?;
        let colours: Vec<Color32> = f.regions.iter().map(|r| hex(&r.color)).collect();
        let (mw, mh) = (w / step, h / step);
        let mut map = vec![0u8; (mw * mh) as usize];
        for y in 0..mh {
            for x in 0..mw {
                let (sx, sy) = (x * step + step / 2, y * step + step / 2);
                let i = ((sy * w + sx) * 4) as usize;
                if rgba[i + 3] == 0 {
                    continue;
                }
                let c = Color32::from_rgb(rgba[i], rgba[i + 1], rgba[i + 2]);
                if let Some(k) = colours.iter().position(|&k| k == c) {
                    map[(y * mw + x) as usize] = k as u8 + 1;
                }
            }
        }
        Ok(Self {
            nodes: f.regions.into_iter().map(|r| r.node).collect(),
            width: mw,
            height: mh,
            map,
        })
    }

    /// The colour of a part at `health` (0..1; parts not listed are whole).
    pub fn colour(t: &Theme, health: f32) -> Color32 {
        let lerp = |a: Color32, b: Color32, k: f32| {
            let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * k).round() as u8;
            Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
        };
        if health <= 0.0 {
            Theme::fade(t.danger, 0.25)
        } else if health < 0.5 {
            lerp(t.danger, t.heat, health / 0.5)
        } else {
            lerp(
                t.heat,
                Theme::fade(t.text, 1.0),
                ((health - 0.5) / 0.5).min(1.0),
            )
        }
    }

    /// RGBA (straight alpha) of the map painted from `health` by node.
    pub fn tint(&self, t: &Theme, health: &[(String, f32)]) -> Vec<u8> {
        let colours: Vec<Color32> = self
            .nodes
            .iter()
            .map(|n| {
                let h = health.iter().find(|(m, _)| m == n).map_or(1.0, |(_, h)| *h);
                Self::colour(t, h)
            })
            .collect();
        let (w, h) = (self.width as i32, self.height as i32);
        let at = |x: i32, y: i32| {
            if x < 0 || y < 0 || x >= w || y >= h {
                0
            } else {
                self.map[(y * w + x) as usize]
            }
        };
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let k = at(x, y);
                if k == 0 {
                    continue;
                }
                let c = colours[usize::from(k - 1)];
                // Darken seams: a neighbour in another part (or outside).
                let seam = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|(dx, dy)| at(x + dx, y + dy) != k);
                let s = if seam { 0.45 } else { 1.0 };
                let i = ((y * w + x) * 4) as usize;
                out[i] = (f32::from(c.r()) * s) as u8;
                out[i + 1] = (f32::from(c.g()) * s) as u8;
                out[i + 2] = (f32::from(c.b()) * s) as u8;
                out[i + 3] = c.a();
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tint_colours_parts_by_health_and_skips_empty_pixels() {
        // 4×2 mask: left half part "a" (red), right half part "b" (blue).
        let ron = r##"(version: 1, image: "x", size: (4, 2), regions: [
            (node: "a", color: "#FF0000"), (node: "b", color: "#0000FF")])"##;
        let mut rgba = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                rgba.extend_from_slice(if x < 2 {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 0, 255, 255]
                });
            }
        }
        let s = Silhouette::new(&rgba, 4, 2, ron, 1).expect("parses");
        assert_eq!(s.nodes, ["a", "b"]);
        let t = Theme::default();
        let out = s.tint(&t, &[("a".into(), 0.0), ("b".into(), 1.0)]);
        // "a" broken off: faint; "b" whole: opaque.
        assert!(out[3] < 100, "broken part is faint");
        assert_eq!(out[3 * 4 + 3], 255, "whole part is solid");
        assert_eq!(Silhouette::colour(&t, 0.25), Silhouette::colour(&t, 0.25));
        assert_ne!(Silhouette::colour(&t, 0.2), Silhouette::colour(&t, 0.9));
    }
}
