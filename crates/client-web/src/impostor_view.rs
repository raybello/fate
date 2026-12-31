//! Far trees as impostor cards (FATE-128): each tree species with a baked
//! atlas (`assets/props/<id>/<id>.impostor.ron`, `tools/blender/bake_impostor.py`)
//! draws past the preset's `impostor_m` as one camera-facing card showing
//! the nearest of its eight views, instead of its model. Across the switch
//! the model dithers out and the card in, on the same complementary
//! screen-door pixels as a model LOD switch ([`fate_render::lod::Dither`]),
//! so nothing pops. Cards cast no shadow: the switch lies at or past the
//! preset's shadow distance.
//!
//! The colour atlas loads like a model (on the job pool where there is one)
//! and uploads from its mip level that has at most [`VIEW_PX`] texels per
//! view: a tree past `impostor_m` covers fewer pixels than that, and the
//! full 512-texel bake would take about 10 MB of GPU memory per species.

use std::sync::Arc;

use fate_core::{Mat4, Quat, Vec3};
use fate_game::impostor::ImpostorDef;
use fate_render::lod::Dither;
use fate_render::textures::TextureData;
use fate_render::{Frame, MaterialDesc, MaterialId, MeshId, Renderer};

/// Most texels per view side uploaded.
pub const VIEW_PX: u32 = 128;

/// The card's colour against the bake's: a crown shades most of itself
/// (its own shadow, leaves facing away, the dark undersides), which the
/// bake, unlit, and the card, one plane casting no shadow, do not show.
/// Matched by eye against the models at noon in `world.sandbox`.
const SHADE: f32 = 0.12;

/// Alpha under which a card texel is not drawn.
const CUTOFF: f32 = 0.45;

/// One species' cards, uploaded.
pub struct Impostor {
    def: ImpostorDef,
    /// One card per view.
    cards: Vec<MeshId>,
    material: MaterialId,
}

/// A decoded atlas: the level uploaded and its mips.
type Decoded = Option<(ImpostorDef, TextureData, Vec<Vec<u8>>)>;

enum Load {
    /// Not asked for yet, or its files are still on their way.
    Waiting,
    Running(fate_core::JobHandle<Decoded>),
    Ready(Arc<Impostor>),
    /// No atlas, or it failed: the species keeps its model at any distance.
    None,
}

/// The impostors of every foliage species, by species index.
pub struct Impostors {
    loads: Vec<Load>,
}

impl Impostors {
    /// One slot per species.
    pub fn new(species: usize) -> Self {
        Self {
            loads: (0..species).map(|_| Load::Waiting).collect(),
        }
    }

    /// Species `i`'s impostor, once loaded; starts loading it from
    /// `model_path` (`assets/props/<id>/<id>.glb`) on first call.
    pub fn get(&mut self, r: &mut Renderer, i: usize, model_path: &str) -> Option<Arc<Impostor>> {
        let slot = self.loads.get_mut(i)?;
        if matches!(slot, Load::Waiting) {
            *slot = start(model_path);
        }
        if let Load::Running(job) = slot {
            match job.try_take() {
                Some(Some((def, tex, mips))) => {
                    *slot = Load::Ready(Arc::new(upload(r, def, &tex, &mips)))
                }
                Some(None) => *slot = Load::None,
                None => return None,
            }
        }
        match slot {
            Load::Ready(m) => Some(m.clone()),
            _ => None,
        }
    }
}

/// Starts loading the atlas beside `model_path`, if the files are in.
fn start(model_path: &str) -> Load {
    let Some(stem) = model_path.strip_suffix(".glb") else {
        return Load::None;
    };
    let ron_path = format!("{stem}.impostor.ron");
    let ron = match super::assets::file(&ron_path) {
        super::assets::Fetch::Ready(b) => b,
        super::assets::Fetch::Failed => return Load::None,
        _ => return Load::Waiting,
    };
    let Ok(def) = std::str::from_utf8(&ron)
        .map_err(|e| e.to_string())
        .and_then(ImpostorDef::parse)
    else {
        tracing::warn!("{ron_path}: not an impostor");
        return Load::None;
    };
    let dir = stem.rsplit_once('/').map_or("", |(d, _)| d);
    let png_path = format!("{dir}/{}", def.colour);
    let png = match super::assets::file(&png_path) {
        super::assets::Fetch::Ready(b) => b.to_vec(),
        super::assets::Fetch::Failed => return Load::None,
        _ => return Load::Waiting,
    };
    let job = fate_core::JobPool::global().spawn(move || {
        let _p = fate_core::prof::span("impostor decode");
        let mut t = TextureData::from_png(&png)
            .map_err(|e| tracing::warn!("{png_path}: {e}"))
            .ok()?;
        t.srgb = true;
        fill_clear(&mut t.rgba);
        // Down to VIEW_PX a view: the level whose views are that size.
        let mut skip = 0u32;
        while def.view_px >> skip > VIEW_PX {
            skip += 1;
        }
        let mut chain = fate_render::textures::mip_chain(&t);
        keep_coverage(&mut chain, CUTOFF);
        let base = (t.width >> skip).max(1);
        let tall = (t.height >> skip).max(1);
        let mut levels = chain.into_iter().skip(skip as usize);
        let rgba = levels.next()?;
        let mips: Vec<Vec<u8>> = std::iter::once(rgba.clone()).chain(levels).collect();
        let tex = TextureData {
            width: base,
            height: tall,
            rgba,
            srgb: true,
        };
        Some((def, tex, mips))
    });
    Load::Running(job)
}

/// Gives every clear texel the mean colour of the solid ones, so the box
/// filter blends a crown's edge with leaf colour and not the bake's
/// background (a pale halo on every far tree otherwise).
pub fn fill_clear(rgba: &mut [u8]) {
    let (mut sum, mut n) = ([0u64; 3], 0u64);
    for p in rgba.as_chunks::<4>().0.iter().filter(|p| p[3] >= 128) {
        for c in 0..3 {
            sum[c] += u64::from(p[c]);
        }
        n += 1;
    }
    if n == 0 {
        return;
    }
    let mean = sum.map(|v| (v / n) as u8);
    for p in rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .filter(|p| p[3] < 128)
    {
        p[..3].copy_from_slice(&mean);
    }
}

/// The share of `rgba`'s texels whose alpha is at least `cutoff`.
fn coverage(rgba: &[u8], cutoff: f32, scale: f32) -> f32 {
    let n = rgba.len() / 4;
    let kept = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| f32::from(p[3]) * scale >= cutoff * 255.0)
        .count();
    kept as f32 / n.max(1) as f32
}

/// Scales each mip level's alpha so as many of its texels pass the cutoff
/// as of the full-size atlas's: a box-filtered level averages thin twigs
/// and needles under the cutoff, and a far card would lose its crown.
pub fn keep_coverage(levels: &mut [Vec<u8>], cutoff: f32) {
    let Some(top) = levels.first() else {
        return;
    };
    let want = coverage(top, cutoff, 1.0);
    for level in levels.iter_mut().skip(1) {
        let (mut lo, mut hi) = (1.0f32, 8.0f32);
        if coverage(level, cutoff, 1.0) >= want {
            continue;
        }
        for _ in 0..12 {
            let mid = 0.5 * (lo + hi);
            if coverage(level, cutoff, mid) < want {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        for p in level.as_chunks_mut::<4>().0 {
            p[3] = (f32::from(p[3]) * hi).min(255.0) as u8;
        }
    }
}

fn upload(r: &mut Renderer, def: ImpostorDef, tex: &TextureData, mips: &[Vec<u8>]) -> Impostor {
    let texture = r.upload_texture_mips(tex, mips);
    let material = r.upload_material(
        &MaterialDesc {
            texture: Some(texture),
            roughness: 0.9,
            ..MaterialDesc::solid([1.0, 1.0, 1.0])
        }
        .cutout(CUTOFF),
    );
    let cards = (0..def.views)
        .map(|k| r.upload_mesh(&card(&def, k)))
        .collect();
    Impostor {
        def,
        cards,
        material,
    }
}

/// View `k`'s card: a square `view_m` across in the card's XY plane,
/// facing +Z, the trunk base at the origin. Its normals lean up, so a card
/// lights like a crown seen from the side, not a wall facing the camera.
pub fn card(def: &ImpostorDef, k: u32) -> fate_world::MeshData {
    let (col, row) = def.cell(k);
    let (gx, gy) = (def.grid.0 as f32, def.grid.1 as f32);
    let (u0, u1) = (col as f32 / gx, (col + 1) as f32 / gx);
    let (v0, v1) = (row as f32 / gy, (row + 1) as f32 / gy);
    let s = def.view_m;
    let (y0, y1) = (-def.base_v * s, (1.0 - def.base_v) * s);
    let n = Vec3::new(0.0, 0.8, 0.6).normalize().to_array();
    let mut m = fate_world::MeshData::default();
    for (p, uv) in [
        ([-s * 0.5, y0, 0.0], [u0, v1]),
        ([s * 0.5, y0, 0.0], [u1, v1]),
        ([s * 0.5, y1, 0.0], [u1, v0]),
        ([-s * 0.5, y1, 0.0], [u0, v0]),
    ] {
        m.positions.push(p);
        m.normals.push(n);
        m.uvs.push(uv);
    }
    m.indices = vec![0, 1, 2, 0, 2, 3];
    m
}

/// Where a tree `d` m away stands between its model and its card: 0 the
/// model alone, 1 the card alone, between the two dithered into each other
/// across `fade` of `from_m`, centred on it.
pub fn switch(d: f32, from_m: f32, fade: f32) -> f32 {
    let band = (from_m * fade).max(1e-3);
    ((d - (from_m - band * 0.5)) / band).clamp(0.0, 1.0)
}

/// A tree's card this frame: the view nearest the camera at `eye` (local
/// coordinates), turned to face it, and scaled like the tree.
pub fn place(def: &ImpostorDef, pos: Vec3, yaw: f32, scale: f32, eye: Vec3) -> (u32, Mat4) {
    let to = eye - pos;
    let face = to.x.atan2(to.z);
    let view = def.view_for(face - yaw);
    let m =
        Mat4::from_scale_rotation_translation(Vec3::splat(scale), Quat::from_rotation_y(face), pos);
    (view, m)
}

impl Impostor {
    /// Draws the card for a tree at `pos` (its yaw and scale as placed),
    /// dithered by `dither`, casting no shadow.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        f: &mut Frame,
        pos: Vec3,
        yaw: f32,
        scale: f32,
        eye: Vec3,
        tint: [f32; 3],
        dither: Dither,
    ) {
        let (view, m) = place(&self.def, pos, yaw, scale, eye);
        if let Some(mesh) = self.cards.get(view as usize) {
            f.draw_card(*mesh, self.material, m, tint.map(|c| c * SHADE), dither);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> ImpostorDef {
        ImpostorDef {
            version: 1,
            colour: String::new(),
            normal: None,
            views: 8,
            grid: (4, 2),
            view_px: 512,
            view_m: 10.0,
            base_v: 0.1,
            height_m: 8.0,
            radius_m: 3.0,
        }
    }

    #[test]
    fn a_card_spans_its_view_with_the_trunk_at_the_origin() {
        let m = card(&def(), 5);
        // View 5 is column 1, row 1 of a 4 x 2 grid.
        assert_eq!(m.uvs[0], [0.25, 1.0]);
        assert_eq!(m.uvs[2], [0.5, 0.5]);
        assert_eq!(m.positions[0], [-5.0, -1.0, 0.0]);
        assert_eq!(m.positions[2], [5.0, 9.0, 0.0]);
        assert_eq!(m.indices.len(), 6);
    }

    #[test]
    fn the_card_faces_the_camera_and_shows_the_view_from_there() {
        let d = def();
        // Camera due +Z of a tree that faces +Z: view 0, card unturned.
        let (v, m) = place(&d, Vec3::ZERO, 0.0, 1.0, Vec3::new(0.0, 2.0, 50.0));
        assert_eq!(v, 0);
        assert!((m.transform_vector3(Vec3::Z) - Vec3::Z).length() < 1e-5);
        // Camera due +X: a quarter turn, view 2 (90 degrees).
        let (v, m) = place(&d, Vec3::ZERO, 0.0, 1.0, Vec3::new(50.0, 0.0, 0.0));
        assert_eq!(v, 2);
        assert!((m.transform_vector3(Vec3::Z) - Vec3::X).length() < 1e-5);
        // The same camera, the tree turned a quarter: it sees the front.
        let (v, _) = place(
            &d,
            Vec3::ZERO,
            core::f32::consts::FRAC_PI_2,
            1.0,
            Vec3::new(50.0, 0.0, 0.0),
        );
        assert_eq!(v, 0);
    }

    #[test]
    fn mips_keep_the_share_of_texels_over_the_cutoff() {
        // A 4 x 4 level with one opaque column (a quarter), and its 2 x 2
        // box filter: every texel at half alpha, under a 0.6 cutoff.
        let mut top = vec![0u8; 64];
        for y in 0..4 {
            top[(y * 4) * 4 + 3] = 255;
        }
        let mut levels = vec![
            top,
            vec![0, 0, 0, 128, 0, 0, 0, 0, 0, 0, 0, 128, 0, 0, 0, 0],
        ];
        assert_eq!(coverage(&levels[1], 0.6, 1.0), 0.0);
        keep_coverage(&mut levels, 0.6);
        assert_eq!(coverage(&levels[1], 0.6, 1.0), 0.5);
    }

    #[test]
    fn clear_texels_take_the_solid_ones_mean_colour() {
        let mut px = vec![255, 255, 255, 0, 10, 20, 30, 255, 30, 40, 50, 200];
        fill_clear(&mut px);
        assert_eq!(&px[..4], &[20, 30, 40, 0]);
        assert_eq!(&px[4..8], &[10, 20, 30, 255]);
    }

    #[test]
    fn the_switch_runs_across_its_band() {
        assert_eq!(switch(100.0, 150.0, 0.1), 0.0);
        assert_eq!(switch(142.5, 150.0, 0.1), 0.0);
        assert!((switch(150.0, 150.0, 0.1) - 0.5).abs() < 1e-6);
        assert_eq!(switch(157.5, 150.0, 0.1), 1.0);
        assert_eq!(switch(500.0, 150.0, 0.1), 1.0);
    }
}
