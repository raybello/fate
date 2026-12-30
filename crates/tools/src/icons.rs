//! UI icons (FATE-38, FATE-112): `fate-tools icon-import` and the contact
//! sheets.
//!
//! The image worker delivers each icon as a white glyph on pure black
//! (`<id>.png` plus the prompt it used, `<id>.prompt.md`). Import keys black
//! to transparency (alpha = luminance; the glyph is white, so its anti-aliased
//! edge values are its coverage), area-filters down to the kind's size from
//! `data/icons.ron`, and writes `assets/icons/<kind>/<name>.png` (white plus
//! alpha) with the prompt beside it. It then refreshes the CREDITS rows.
//!
//! docs-gen draws one contact sheet per kind into `docs/assets/icons/`
//! (placeholder tiles for icons not delivered yet), writes the reference
//! table, and generates `crates/client-web/src/icons.rs`, which compiles the
//! delivered icons into the clients. It fails `--check` when any of these is
//! stale.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::docs_gen::{DocsGenError, GENERATED_DIR, GeneratedFile};

/// The icon list.
pub const DATA: &str = "data/icons.ron";
/// Where contact sheets go.
pub const SHEETS: &str = "docs/assets/icons";
/// The generated icon table for the clients.
pub const CLIENT_TABLE: &str = "crates/client-web/src/icons.rs";

/// One kind of icon and its imported size.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KindDef {
    /// `ability`, `weapon`, ...: the id's prefix and the folder name.
    pub kind: String,
    /// Pixels (width, height).
    pub size: (u32, u32),
    /// Section title in the docs.
    pub title: String,
}

/// One requested icon.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IconDef {
    /// `<kind>.<name>`.
    pub id: String,
    /// Where the UI shows it.
    pub usage: String,
}

/// `data/icons.ron`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IconsFile {
    /// Format version (1).
    pub version: u32,
    /// Kinds and their sizes.
    pub kinds: Vec<KindDef>,
    /// Every icon the UI asks for.
    pub icons: Vec<IconDef>,
    /// Full images for the UI (the title's logo and backdrop).
    #[serde(default)]
    pub ui: Vec<UiImageDef>,
}

/// How a delivered UI image becomes an asset.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum Keying {
    /// Coloured art on black (the logo): alpha is the brightest channel,
    /// and the colour is un-premultiplied, so tints such as the cyan
    /// fracture survive (a luminance alpha would wash them out).
    MaxChannel,
    /// A picture (the title backdrop): no transparency, only resized.
    Opaque,
}

/// One full UI image.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiImageDef {
    /// Id: the delivered file's stem and `assets/ui/<id>.png`.
    pub id: String,
    /// Imported size, pixels (the aspect is kept and the image centred).
    pub size: (u32, u32),
    /// How it is keyed.
    pub key: Keying,
    /// Where the UI shows it.
    pub usage: String,
    /// Loaded by the clients on demand instead of compiled in (FATE-119):
    /// listed in the client table's `STREAMED`, and shipped beside the
    /// client by `scripts/copy-streamed-assets.sh`.
    #[serde(default)]
    pub stream: bool,
}

/// `assets/ui/<id>.png` for a UI image.
pub fn ui_path(id: &str) -> String {
    format!("assets/ui/{id}.png")
}

/// Resizes an RGBA image by area averaging, in premultiplied alpha.
fn resize_rgba(img: &Image, w: u32, h: u32) -> Image {
    let n = (img.width * img.height) as usize;
    let mut planes: Vec<Vec<f32>> = vec![vec![0.0; n]; 4];
    for (i, p) in img.rgba.as_chunks::<4>().0.iter().enumerate() {
        let a = f32::from(p[3]) / 255.0;
        for c in 0..3 {
            planes[c][i] = f32::from(p[c]) / 255.0 * a;
        }
        planes[3][i] = a;
    }
    let small: Vec<Vec<f32>> = planes
        .iter()
        .map(|pl| resize_area(pl, img.width, img.height, w, h))
        .collect();
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for i in 0..(w * h) as usize {
        let a = small[3][i];
        for pl in small.iter().take(3) {
            let c = if a > 0.0 { pl[i] / a } else { 0.0 };
            rgba.push((c * 255.0).round().clamp(0.0, 255.0) as u8);
        }
        rgba.push((a * 255.0).round().clamp(0.0, 255.0) as u8);
    }
    Image {
        width: w,
        height: h,
        rgba,
    }
}

/// Turns a delivered UI image into its asset of `size`.
pub fn import_ui_image(src: &Image, size: (u32, u32), key: Keying) -> Image {
    let keyed = match key {
        Keying::Opaque => Image {
            rgba: src
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            ..src.clone()
        },
        Keying::MaxChannel => Image {
            rgba: src
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    // On black, a pixel is its colour times its coverage:
                    // the brightest channel is the coverage, and dividing by
                    // it gives the colour back. Near-black noise keys out.
                    let m = f32::from(p[0].max(p[1]).max(p[2])) / 255.0;
                    let a = ((m - 0.03) / 0.94).clamp(0.0, 1.0);
                    let un = |c: u8| {
                        if m > 0.0 {
                            (f32::from(c) / 255.0 / m * 255.0).round().clamp(0.0, 255.0) as u8
                        } else {
                            0
                        }
                    };
                    [un(p[0]), un(p[1]), un(p[2]), (a * 255.0).round() as u8]
                })
                .collect(),
            ..src.clone()
        },
    };
    let (fw, fh) = fit(src.width, src.height, size.0, size.1);
    let small = resize_rgba(&keyed, fw, fh);
    if (fw, fh) == size {
        return small;
    }
    // Centre in the target, transparent (or black, for opaque) around it.
    let mut out = Image {
        width: size.0,
        height: size.1,
        rgba: [0, 0, 0, if key == Keying::Opaque { 255 } else { 0 }]
            .repeat((size.0 * size.1) as usize),
    };
    let (ox, oy) = ((size.0 - fw) / 2, (size.1 - fh) / 2);
    for y in 0..fh {
        let s = (y * fw * 4) as usize;
        let d = (((y + oy) * size.0 + ox) * 4) as usize;
        out.rgba[d..d + (fw * 4) as usize].copy_from_slice(&small.rgba[s..s + (fw * 4) as usize]);
    }
    out
}

impl IconsFile {
    /// Parses and checks that every id names a known kind.
    pub fn parse(text: &str) -> Result<Self, String> {
        let f: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        for i in &f.icons {
            if f.kind(&i.id).is_none() {
                return Err(format!("icon {:?} has no kind in `kinds`", i.id));
            }
        }
        Ok(f)
    }

    /// The kind of `id` (its prefix before the first dot).
    pub fn kind(&self, id: &str) -> Option<&KindDef> {
        let k = id.split_once('.')?.0;
        self.kinds.iter().find(|d| d.kind == k)
    }

    /// The icons of one kind, in file order.
    pub fn of_kind<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a IconDef> + 'a {
        self.icons
            .iter()
            .filter(move |i| i.id.split_once('.').is_some_and(|(k, _)| k == kind))
    }
}

/// `assets/icons/<kind>/<name>.png` for `id`.
pub fn asset_path(id: &str) -> String {
    let (kind, name) = id.split_once('.').unwrap_or(("misc", id));
    format!("assets/icons/{kind}/{name}.png")
}

fn load(root: &Path) -> Result<IconsFile, DocsGenError> {
    let text = std::fs::read_to_string(root.join(DATA)).map_err(|source| DocsGenError::Io {
        path: root.join(DATA),
        source,
    })?;
    IconsFile::parse(&text).map_err(|message| DocsGenError::Data {
        path: root.join(DATA),
        message,
    })
}

/// A decoded image, straight alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// Pixels.
    pub width: u32,
    /// Pixels.
    pub height: u32,
    /// RGBA8, row-major.
    pub rgba: Vec<u8>,
}

/// Decodes an 8-bit PNG (grey, grey+alpha, RGB or RGBA).
pub fn decode_png(bytes: &[u8]) -> Result<Image, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("png too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let n = (info.width * info.height) as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..n * 4].to_vec(),
        png::ColorType::Rgb => buf[..n * 3]
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf[..n * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Grayscale => buf[..n].iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("indexed png after EXPAND".into()),
    };
    Ok(Image {
        width: info.width,
        height: info.height,
        rgba,
    })
}

/// Encodes RGBA8 as PNG. The output depends only on the pixels, so the
/// docs-gen check can compare bytes.
pub fn encode_png(img: &Image) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::High);
        let mut w = enc.write_header().expect("png header to a Vec");
        w.write_image_data(&img.rgba).expect("png data to a Vec");
    }
    out
}

/// Coverage of a white-on-black glyph: luminance with the bottom and top 3%
/// clipped, so near-black noise keys out and near-white is solid.
pub fn coverage(img: &Image) -> Vec<f32> {
    img.rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let l =
                (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]))
                    / 255.0;
            let a = f32::from(p[3]) / 255.0;
            ((l - 0.03) / 0.94).clamp(0.0, 1.0) * a
        })
        .collect()
}

/// Resizes a single-channel image by area averaging (a box filter with
/// fractional edges), which is exact for coverage.
pub fn resize_area(src: &[f32], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<f32> {
    fn axis(s: u32, d: u32) -> Vec<Vec<(usize, f32)>> {
        let scale = s as f32 / d as f32;
        (0..d)
            .map(|i| {
                let (a, b) = (i as f32 * scale, (i + 1) as f32 * scale);
                let mut w = Vec::new();
                let mut x = a.floor() as usize;
                while (x as f32) < b && x < s as usize {
                    let lo = a.max(x as f32);
                    let hi = b.min(x as f32 + 1.0);
                    if hi > lo {
                        w.push((x, (hi - lo) / scale));
                    }
                    x += 1;
                }
                w
            })
            .collect()
    }
    let (wx, wy) = (axis(sw, dw), axis(sh, dh));
    // Horizontal pass, then vertical.
    let mut tmp = vec![0.0; (dw * sh) as usize];
    for y in 0..sh as usize {
        let row = &src[y * sw as usize..(y + 1) * sw as usize];
        for (x, ws) in wx.iter().enumerate() {
            tmp[y * dw as usize + x] = ws.iter().map(|&(i, w)| row[i] * w).sum();
        }
    }
    let mut out = vec![0.0; (dw * dh) as usize];
    for (y, ws) in wy.iter().enumerate() {
        for x in 0..dw as usize {
            out[y * dw as usize + x] = ws.iter().map(|&(i, w)| tmp[i * dw as usize + x] * w).sum();
        }
    }
    out
}

/// Fits `(w, h)` inside `(bw, bh)` keeping the aspect ratio.
fn fit(w: u32, h: u32, bw: u32, bh: u32) -> (u32, u32) {
    let k = (bw as f32 / w as f32).min(bh as f32 / h as f32);
    (
        ((w as f32 * k).round() as u32).max(1),
        ((h as f32 * k).round() as u32).max(1),
    )
}

/// Turns a delivered white-on-black image into a white-plus-alpha icon of
/// `size`, keeping the aspect ratio and centring it.
pub fn import_icon(src: &Image, size: (u32, u32)) -> Image {
    let cov = coverage(src);
    let (fw, fh) = fit(src.width, src.height, size.0, size.1);
    let small = resize_area(&cov, src.width, src.height, fw, fh);
    let (ox, oy) = ((size.0 - fw) / 2, (size.1 - fh) / 2);
    let mut rgba = vec![0u8; (size.0 * size.1 * 4) as usize];
    for y in 0..fh {
        for x in 0..fw {
            let a = (small[(y * fw + x) as usize] * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            let i = (((y + oy) * size.0 + x + ox) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&[255, 255, 255, a]);
        }
    }
    Image {
        width: size.0,
        height: size.1,
        rgba,
    }
}

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportReport {
    /// Ids written to `assets/icons/`.
    pub imported: Vec<String>,
    /// Ids imported without a prompt file.
    pub no_prompt: Vec<String>,
    /// Requested ids not in the source folder yet.
    pub missing: Vec<String>,
    /// PNGs in the source folder that `data/icons.ron` does not list.
    pub unknown: Vec<String>,
}

/// Imports every listed icon found in `src` into `root`, then refreshes
/// the CREDITS rows. Run docs-gen afterwards for the sheets and client table.
pub fn import(root: &Path, src: &Path) -> Result<ImportReport, String> {
    let file = load(root).map_err(|e| e.to_string())?;
    let mut rep = ImportReport::default();
    for icon in &file.icons {
        let from = src.join(format!("{}.png", icon.id));
        let Ok(bytes) = std::fs::read(&from) else {
            rep.missing.push(icon.id.clone());
            continue;
        };
        let img = decode_png(&bytes).map_err(|e| format!("{}: {e}", from.display()))?;
        let kind = file.kind(&icon.id).expect("parse checked kinds");
        let out = import_icon(&img, kind.size);
        let dest = root.join(asset_path(&icon.id));
        std::fs::create_dir_all(dest.parent().expect("has a folder")).map_err(|e| e.to_string())?;
        std::fs::write(&dest, encode_png(&out)).map_err(|e| format!("{}: {e}", dest.display()))?;
        let prompt = src.join(format!("{}.prompt.md", icon.id));
        match std::fs::read_to_string(&prompt) {
            Ok(text) => {
                std::fs::write(dest.with_extension("prompt.md"), text).map_err(|e| e.to_string())?
            }
            Err(_) => rep.no_prompt.push(icon.id.clone()),
        }
        rep.imported.push(icon.id.clone());
    }
    for ui in &file.ui {
        let from = src.join(format!("{}.png", ui.id));
        let Ok(bytes) = std::fs::read(&from) else {
            rep.missing.push(ui.id.clone());
            continue;
        };
        let img = decode_png(&bytes).map_err(|e| format!("{}: {e}", from.display()))?;
        let dest = root.join(ui_path(&ui.id));
        std::fs::create_dir_all(dest.parent().expect("has a folder")).map_err(|e| e.to_string())?;
        std::fs::write(&dest, encode_png(&import_ui_image(&img, ui.size, ui.key)))
            .map_err(|e| format!("{}: {e}", dest.display()))?;
        match std::fs::read_to_string(src.join(format!("{}.prompt.md", ui.id))) {
            Ok(text) => {
                std::fs::write(dest.with_extension("prompt.md"), text).map_err(|e| e.to_string())?
            }
            Err(_) => rep.no_prompt.push(ui.id.clone()),
        }
        rep.imported.push(ui.id.clone());
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(src)
        .map_err(|e| format!("{}: {e}", src.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for p in entries {
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(id) = name.strip_suffix(".png")
            && !file.icons.iter().any(|i| i.id == id)
            && !file.ui.iter().any(|u| u.id == id)
        {
            rep.unknown.push(id.to_string());
        }
    }
    update_credits(root, &file)?;
    Ok(rep)
}

/// The image generators and the latest generation date a kind's prompt
/// files name: a prompt that says "Generated with Codex image generation on
/// <date>" (batch 01's last icons, batch 02) is Codex, one "Rendered on
/// <date>" a Blender render of the in-game model (batch 02's guns), any other
/// the image worker's Antigravity (batch 01 rounds 1 to 5, 2026-12-26).
fn provenance(prompts: &[String]) -> (String, String) {
    let mut tools: Vec<&str> = Vec::new();
    let mut date = String::from("2026-12-26");
    for p in prompts {
        // The date after `marker`, if it is later than the latest so far.
        let mut later = |marker: &str| {
            if let Some(d) = p.split(marker).nth(1).and_then(|r| r.get(..10))
                && d > date.as_str()
            {
                date = d.to_string();
            }
        };
        let tool = if p.contains("Codex image generation on ") {
            later("Codex image generation on ");
            "Codex"
        } else if p.contains("Rendered on ") {
            // Batch 02's guns: Codex refused weapons, so they are Blender
            // renders of the in-game models.
            later("Rendered on ");
            "Blender"
        } else {
            "Antigravity"
        };
        if !tools.contains(&tool) {
            tools.push(tool);
        }
    }
    tools.sort_unstable();
    if tools.is_empty() {
        tools.push("Antigravity");
    }
    // Short enough for the credits screen's author column.
    (tools.join(" + "), date)
}

/// Writes the generated icons' credit rows (FATE-134: row files beside the
/// assets, see `fate_core::credits_files`): one
/// `assets/icons/<kind>/<kind>.credit.md` per kind with delivered icons and
/// one `assets/ui/<id>.credit.md` per delivered UI image. A kind with no
/// icons loses its row file.
fn update_credits(root: &Path, file: &IconsFile) -> Result<(), String> {
    let write = |rel: String, row: Option<String>| -> Result<(), String> {
        let path = root.join(&rel);
        match row {
            Some(r) => std::fs::write(&path, r + "\n").map_err(|e| format!("{rel}: {e}")),
            None => match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{rel}: {e}")),
                _ => Ok(()),
            },
        }
    };
    for k in &file.kinds {
        let have: Vec<&str> = file
            .of_kind(&k.kind)
            .filter(|i| root.join(asset_path(&i.id)).exists())
            .map(|i| i.id.split_once('.').map_or(i.id.as_str(), |(_, n)| n))
            .collect();
        let prompts: Vec<String> = file
            .of_kind(&k.kind)
            .filter(|i| root.join(asset_path(&i.id)).exists())
            .filter_map(|i| {
                std::fs::read_to_string(root.join(asset_path(&i.id)).with_extension("prompt.md"))
                    .ok()
            })
            .collect();
        let (tools, date) = provenance(&prompts);
        let row = (!have.is_empty()).then(|| {
            format!(
                "| `assets/icons/{}/*.png` | Fate UI icons: {} ({}) | generated ({}) for Fate | LicenseRef-Fate-Generated | FATE-112 art batch-01; prompts in `assets/icons/{}/*.prompt.md` | {} | cleared | White glyph on black from the image worker, keyed to white plus alpha and resized to {}×{} by `fate-tools icon-import`. |",
                k.kind,
                k.title.to_lowercase(),
                have.join(", "),
                tools,
                k.kind,
                date,
                k.size.0,
                k.size.1
            )
        });
        if row.is_some() || root.join(format!("assets/icons/{}", k.kind)).is_dir() {
            write(format!("assets/icons/{0}/{0}.credit.md", k.kind), row)?;
        }
    }
    for u in &file.ui {
        let row = root.join(ui_path(&u.id)).exists().then(|| {
            format!(
                "| `{}` | Fate UI image: {} | generated (Antigravity) for Fate | LicenseRef-Fate-Generated | FATE-112 art batch-01; prompt in `assets/ui/{}.prompt.md` | 2026-12-26 | cleared | {}, imported at {}×{} by `fate-tools icon-import` ({}). |",
                ui_path(&u.id),
                u.id,
                u.id,
                u.usage,
                u.size.0,
                u.size.1,
                match u.key {
                    Keying::MaxChannel => "keyed: alpha from the brightest channel",
                    Keying::Opaque => "not keyed",
                }
            )
        });
        write(format!("assets/ui/{}.credit.md", u.id), row)?;
    }
    Ok(())
}

/// sRGB colour plus alpha, straight.
type Rgba = [u8; 4];

fn blend(img: &mut Image, x: u32, y: u32, c: Rgba) {
    if x >= img.width || y >= img.height {
        return;
    }
    let i = ((y * img.width + x) * 4) as usize;
    let a = f32::from(c[3]) / 255.0;
    for k in 0..3 {
        let d = f32::from(img.rgba[i + k]);
        img.rgba[i + k] = (d + (f32::from(c[k]) - d) * a).round() as u8;
    }
    img.rgba[i + 3] = 255;
}

fn fill(img: &mut Image, x0: u32, y0: u32, w: u32, h: u32, c: Rgba) {
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            blend(img, x, y, c);
        }
    }
}

/// A 1-pixel rectangle outline, dashed when `dash` > 0.
fn outline(img: &mut Image, x0: u32, y0: u32, w: u32, h: u32, c: Rgba, dash: u32) {
    let on = |t: u32| dash == 0 || (t / dash).is_multiple_of(2);
    for t in 0..w {
        if on(t) {
            blend(img, x0 + t, y0, c);
            blend(img, x0 + t, y0 + h - 1, c);
        }
    }
    for t in 0..h {
        if on(t) {
            blend(img, x0, y0 + t, c);
            blend(img, x0 + w - 1, y0 + t, c);
        }
    }
}

/// Contact-sheet layout: tile height and gaps, pixels.
const TILE_H: u32 = 112;
const PAD: u32 = 14;
const GAP: u32 = 10;
const COLUMNS: u32 = 8;
const SHEET_BG: Rgba = [5, 8, 12, 255];
const TILE_BG: Rgba = [10, 15, 22, 255];
const RULE: Rgba = [63, 230, 255, 70];
const MISSING: Rgba = [143, 163, 176, 150];

/// The contact sheet of one kind: every requested icon in file order, in a
/// grid of dark tiles; tiles for icons not delivered yet show a dashed
/// placeholder.
pub fn contact_sheet(root: &Path, file: &IconsFile, kind: &KindDef) -> Result<Image, String> {
    let icons: Vec<&IconDef> = file.of_kind(&kind.kind).collect();
    let inner_h = TILE_H - 2 * PAD;
    let inner_w = (inner_h as f32 * kind.size.0 as f32 / kind.size.1 as f32).round() as u32;
    let tile_w = inner_w + 2 * PAD;
    let cols = (COLUMNS * TILE_H / tile_w)
        .clamp(1, COLUMNS)
        .min(icons.len().max(1) as u32);
    let rows = (icons.len() as u32).div_ceil(cols).max(1);
    let mut img = Image {
        width: GAP + cols * (tile_w + GAP),
        height: GAP + rows * (TILE_H + GAP),
        rgba: SHEET_BG
            .repeat(((GAP + cols * (tile_w + GAP)) * (GAP + rows * (TILE_H + GAP))) as usize),
    };
    for (n, icon) in icons.iter().enumerate() {
        let (cx, cy) = (n as u32 % cols, n as u32 / cols);
        let (x0, y0) = (GAP + cx * (tile_w + GAP), GAP + cy * (TILE_H + GAP));
        fill(&mut img, x0, y0, tile_w, TILE_H, TILE_BG);
        outline(&mut img, x0, y0, tile_w, TILE_H, RULE, 0);
        let path = root.join(asset_path(&icon.id));
        match std::fs::read(&path) {
            Ok(bytes) => {
                let src = decode_png(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
                let a: Vec<f32> = src
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| f32::from(p[3]) / 255.0)
                    .collect();
                let (fw, fh) = fit(src.width, src.height, inner_w, inner_h);
                let small = resize_area(&a, src.width, src.height, fw, fh);
                let (ox, oy) = (x0 + PAD + (inner_w - fw) / 2, y0 + PAD + (inner_h - fh) / 2);
                for y in 0..fh {
                    for x in 0..fw {
                        let k = (small[(y * fw + x) as usize] * 255.0)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        blend(&mut img, ox + x, oy + y, [255, 255, 255, k]);
                    }
                }
            }
            Err(_) => {
                let s = inner_h * 2 / 3;
                let (w, h) = ((s as f32 * inner_w as f32 / inner_h as f32) as u32, s);
                outline(
                    &mut img,
                    x0 + (tile_w - w) / 2,
                    y0 + (TILE_H - h) / 2,
                    w,
                    h,
                    MISSING,
                    4,
                );
            }
        }
    }
    Ok(img)
}

/// The panel grain texture.
pub const GRAIN: &str = "assets/ui/panel_grain.png";
/// Its size in pixels (square; it tiles).
const GRAIN_SIZE: u32 = 256;

/// A 32-bit integer hash (lowbias32), the grain's only source of noise.
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// The panel grain (FATE-112): a 256² tileable white-plus-alpha texture the
/// UI lays over every panel at low opacity, so the translucent panels read as
/// a material rather than flat fill. Fine per-pixel grain, soft blotches
/// from wrapped value noise, and faint horizontal brushing.
pub fn panel_grain() -> Image {
    let n = GRAIN_SIZE;
    let unit = |v: u32| (hash(v) & 0xffff) as f32 / 65535.0;
    // Value noise on a wrapped lattice of `cells`, smoothstep-interpolated.
    let value = |x: u32, y: u32, cells: u32, seed: u32| {
        let step = n / cells;
        let (cx, cy) = (x / step, y / step);
        let (fx, fy) = (
            (x % step) as f32 / step as f32,
            (y % step) as f32 / step as f32,
        );
        let at = |i: u32, j: u32| unit(seed ^ ((i % cells) * 7919 + (j % cells) * 104_729));
        let s = |t: f32| t * t * (3.0 - 2.0 * t);
        let (sx, sy) = (s(fx), s(fy));
        let top = at(cx, cy) + (at(cx + 1, cy) - at(cx, cy)) * sx;
        let bottom = at(cx, cy + 1) + (at(cx + 1, cy + 1) - at(cx, cy + 1)) * sx;
        top + (bottom - top) * sy
    };
    let mut rgba = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        // One brushing value per row, wrapped so the tile repeats.
        let brush = unit(0x5eed ^ y) * 0.5 + value(0, y, 64, 0xb10c) * 0.5;
        for x in 0..n {
            let fine = unit(x * 92_821 + y * 68_917 + 1);
            let blotch = value(x, y, 8, 0xa11c) * 0.6 + value(x, y, 32, 0xbee5) * 0.4;
            let v = 0.45 * fine + 0.35 * blotch + 0.20 * brush;
            let a = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba.extend_from_slice(&[255, 255, 255, a]);
        }
    }
    Image {
        width: n,
        height: n,
        rgba,
    }
}

/// The generated images as `(path, png bytes)`: the contact sheets and the
/// panel grain. docs-gen writes them and `--check` compares bytes.
pub fn sheets(root: &Path) -> Result<Vec<(String, Vec<u8>)>, DocsGenError> {
    let file = load(root)?;
    let mut out = file
        .kinds
        .iter()
        .map(|k| {
            let img = contact_sheet(root, &file, k).map_err(|message| DocsGenError::Data {
                path: root.join(SHEETS),
                message,
            })?;
            Ok((format!("{SHEETS}/{}.png", k.kind), encode_png(&img)))
        })
        .collect::<Result<Vec<_>, DocsGenError>>()?;
    out.push((GRAIN.to_string(), encode_png(&panel_grain())));
    // A thumbnail of each delivered UI image, on the panel colour.
    for u in &file.ui {
        let Ok(bytes) = std::fs::read(root.join(ui_path(&u.id))) else {
            continue;
        };
        let img = decode_png(&bytes).map_err(|message| DocsGenError::Data {
            path: root.join(ui_path(&u.id)),
            message,
        })?;
        let (w, h) = fit(img.width, img.height, 640, 360);
        let small = resize_rgba(&img, w, h);
        let mut thumb = Image {
            width: w,
            height: h,
            rgba: TILE_BG.repeat((w * h) as usize),
        };
        for (i, p) in small.rgba.as_chunks::<4>().0.iter().enumerate() {
            blend(&mut thumb, i as u32 % w, i as u32 / w, *p);
        }
        out.push((format!("{SHEETS}/ui-{}.png", u.id), encode_png(&thumb)));
    }
    Ok(out)
}

/// The reference table and the clients' icon table.
pub fn generate(root: &Path) -> Result<Vec<GeneratedFile>, DocsGenError> {
    let file = load(root)?;
    let have = |id: &str| root.join(asset_path(id)).exists();
    let delivered = file.icons.iter().filter(|i| have(&i.id)).count();
    let mut md = String::new();
    let _ = writeln!(
        md,
        "<!-- Generated by `fate-tools docs-gen` from {DATA} and assets/icons/. Do not edit. -->\n"
    );
    let _ = writeln!(
        md,
        "**{delivered} of {} icons delivered.** Dashed tiles are still to come from the image worker.\n",
        file.icons.len()
    );
    for k in &file.kinds {
        let icons: Vec<&IconDef> = file.of_kind(&k.kind).collect();
        let n = icons.iter().filter(|i| have(&i.id)).count();
        let _ = writeln!(md, "### {}\n", k.title);
        let _ = writeln!(
            md,
            "{n} of {} delivered, imported at {} × {} px.\n",
            icons.len(),
            k.size.0,
            k.size.1
        );
        let _ = writeln!(
            md,
            "![{} contact sheet](../assets/icons/{}.png)\n",
            k.title, k.kind
        );
        let _ = writeln!(
            md,
            "| # | Id | Status | Used by |\n| ---: | --- | --- | --- |"
        );
        for (i, icon) in icons.iter().enumerate() {
            let status = if have(&icon.id) {
                "delivered"
            } else {
                "placeholder"
            };
            let _ = writeln!(
                md,
                "| {} | `{}` | {status} | {} |",
                i + 1,
                icon.id,
                icon.usage
            );
        }
        md.push('\n');
    }
    if !file.ui.is_empty() {
        let _ = writeln!(md, "### UI images\n");
        let _ = writeln!(
            md,
            "| Id | Status | Size | Used by | Preview |\n| --- | --- | --- | --- | --- |"
        );
        for u in &file.ui {
            let ok = root.join(ui_path(&u.id)).exists();
            let preview = if ok {
                format!("![{}](../assets/icons/ui-{}.png)", u.id, u.id)
            } else {
                "–".to_string()
            };
            let _ = writeln!(
                md,
                "| `{}` | {} | {} × {} | {} | {preview} |",
                u.id,
                if ok { "delivered" } else { "placeholder" },
                u.size.0,
                u.size.1,
                u.usage
            );
        }
        md.push('\n');
    }
    let mut rs = String::new();
    let _ = writeln!(
        rs,
        "//! Generated by `fate-tools docs-gen` from `{DATA}`: the delivered UI"
    );
    let _ = writeln!(
        rs,
        "//! icons, compiled into the clients. Do not edit; run `fate-tools icon-import`"
    );
    let _ = writeln!(rs, "//! and docs-gen instead.\n");
    let _ = writeln!(
        rs,
        "/// `(id, png)` for every delivered icon, in `{DATA}` order."
    );
    // Icons by id, then UI images as `ui.<id>`.
    let mut entries: Vec<(String, String)> = file
        .icons
        .iter()
        .filter(|i| have(&i.id))
        .map(|i| (i.id.clone(), asset_path(&i.id)))
        .collect();
    let delivered = |u: &&UiImageDef| root.join(ui_path(&u.id)).exists();
    entries.extend(
        file.ui
            .iter()
            .filter(delivered)
            .filter(|u| !u.stream)
            .map(|u| (format!("ui.{}", u.id), ui_path(&u.id))),
    );
    let streamed: Vec<(String, String)> = file
        .ui
        .iter()
        .filter(delivered)
        .filter(|u| u.stream)
        .map(|u| (format!("ui.{}", u.id), ui_path(&u.id)))
        .collect();
    if entries.is_empty() {
        let _ = writeln!(rs, "pub const ALL: &[(&str, &[u8])] = &[];");
    } else {
        let _ = writeln!(rs, "pub const ALL: &[(&str, &[u8])] = &[");
        for (id, path) in &entries {
            let _ = writeln!(
                rs,
                // The layout rustfmt gives, so `cargo fmt` leaves it alone.
                "    (\n        \"{id}\",\n        include_bytes!(\"../../../{path}\"),\n    ),"
            );
        }
        let _ = writeln!(rs, "];");
    }
    let _ = writeln!(
        rs,
        "\n/// `(id, repo path)` for the UI images the clients load on demand\n/// (`stream: true`, FATE-119)."
    );
    // The layout rustfmt gives: one line when it fits in 100 columns.
    let items: Vec<String> = streamed
        .iter()
        .map(|(id, path)| format!("(\"{id}\", \"{path}\")"))
        .collect();
    let one_line = format!(
        "pub const STREAMED: &[(&str, &str)] = &[{}];",
        items.join(", ")
    );
    if one_line.len() <= 100 {
        let _ = writeln!(rs, "{one_line}");
    } else {
        let _ = writeln!(rs, "pub const STREAMED: &[(&str, &str)] = &[");
        for item in &items {
            let _ = writeln!(rs, "    {item},");
        }
        let _ = writeln!(rs, "];");
    }
    Ok(vec![
        GeneratedFile {
            path: format!("{GENERATED_DIR}/icons.md"),
            contents: md,
        },
        GeneratedFile {
            path: CLIENT_TABLE.into(),
            contents: rs,
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn the_icon_list_parses_with_a_kind_for_every_id() {
        let f = load(&root()).expect("parses");
        for id in ["hud.wreck", "role.digger", "role.hauler", "role.guard"] {
            assert!(f.icons.iter().any(|icon| icon.id == id), "missing {id}");
            assert_eq!(f.kind(id).map(|kind| kind.size), Some((64, 64)));
        }
        assert_eq!(f.kind("map.camp").map(|k| k.size), Some((48, 48)));
        assert_eq!(f.ui.len(), 2);
        assert_eq!(
            f.kind("weapon.autocannon").map(|k| k.size),
            Some((256, 128))
        );
        assert!(
            IconsFile::parse("(version: 1, kinds: [], icons: [(id: \"x.y\", usage: \"\")])")
                .is_err()
        );
    }

    /// Every material icon reaches the inventory: some material in
    /// `data/materials_items.ron` names it. The inventory once built
    /// `material.<id>` from `mat.stone`, `mat.iron_ore`, … and never found
    /// `material.rock` or `material.ore_iron`.
    #[test]
    fn every_material_icon_is_named_by_a_material() {
        let f = load(&root()).expect("parses");
        let mats = fate_game::items::MaterialDefs::builtin();
        for i in f.of_kind("material") {
            assert!(
                mats.materials.iter().any(|m| m.icon == i.id),
                "{} is not the icon of any material",
                i.id
            );
        }
        for m in &mats.materials {
            assert!(
                m.icon.starts_with("material."),
                "{}: icon {:?}",
                m.id,
                m.icon
            );
        }
    }

    #[test]
    fn the_regions_mask_holds_only_table_colours() {
        #[derive(Deserialize)]
        struct Region {
            node: String,
            color: String,
        }
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Regions {
            version: u32,
            image: String,
            size: (u32, u32),
            regions: Vec<Region>,
        }
        let r = root();
        let t: Regions = ron::from_str(
            &std::fs::read_to_string(r.join("assets/ui/vehicle_topdown_pickup_regions.ron"))
                .expect("reads"),
        )
        .expect("parses");
        let img = decode_png(&std::fs::read(r.join(&t.image)).expect("reads")).expect("decodes");
        assert_eq!((img.width, img.height), t.size);
        let hex = |p: &[u8]| format!("#{:02X}{:02X}{:02X}", p[0], p[1], p[2]);
        let mut seen = std::collections::BTreeMap::<String, usize>::new();
        for p in img.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0) {
            assert_eq!(p[3], 255, "the mask has no partial alpha");
            *seen.entry(hex(p)).or_default() += 1;
        }
        for c in seen.keys() {
            assert!(t.regions.iter().any(|g| &g.color == c), "stray colour {c}");
        }
        // The big parts seen from above all cover pixels.
        for node in ["bed", "panel_hood", "panel_roof", "frame"] {
            let c = &t
                .regions
                .iter()
                .find(|g| g.node == node)
                .expect("listed")
                .color;
            assert!(
                seen.get(c).copied().unwrap_or(0) > 1000,
                "{node} covers too little"
            );
        }
        // Front at the top, the vehicle's left on the image's left.
        let centre = |node: &str| {
            let c = &t
                .regions
                .iter()
                .find(|g| g.node == node)
                .expect("listed")
                .color;
            let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
            for (i, p) in img.rgba.as_chunks::<4>().0.iter().enumerate() {
                if p[3] > 0 && &hex(p) == c {
                    sx += (i as u32 % img.width) as f32;
                    sy += (i as u32 / img.width) as f32;
                    n += 1.0;
                }
            }
            (sx / n, sy / n)
        };
        assert!(centre("panel_hood").1 < centre("bed").1, "front at the top");
        assert!(
            centre("panel_door_l").0 < centre("panel_door_r").0,
            "left on the left"
        );
    }

    /// Every vehicle's damage silhouette mask (`tools/blender/topdown_all.sh`):
    /// only table colours, at the table's size, mostly covered, with the
    /// front wheels above the rear ones (front at the top).
    #[test]
    fn every_vehicle_silhouette_mask_holds_only_table_colours() {
        #[derive(Deserialize)]
        struct Region {
            node: String,
            color: String,
        }
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Regions {
            version: u32,
            image: String,
            size: (u32, u32),
            regions: Vec<Region>,
        }
        let r = root();
        let mut rons: Vec<_> = std::fs::read_dir(r.join("assets/ui"))
            .expect("assets/ui")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("vehicle_topdown_") && n.ends_with("_regions.ron"))
            .collect();
        rons.sort();
        assert_eq!(rons.len(), 12, "{rons:?}");
        let hex = |p: &[u8]| format!("#{:02X}{:02X}{:02X}", p[0], p[1], p[2]);
        for name in rons {
            let t: Regions =
                ron::from_str(&std::fs::read_to_string(r.join("assets/ui").join(&name)).unwrap())
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
            let img = decode_png(&std::fs::read(r.join(&t.image)).expect("reads")).expect("png");
            assert_eq!((img.width, img.height), t.size, "{name}");
            let mut seen = std::collections::BTreeMap::<String, usize>::new();
            for p in img.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0) {
                assert_eq!(p[3], 255, "{name}: partial alpha");
                *seen.entry(hex(p)).or_default() += 1;
            }
            for c in seen.keys() {
                assert!(t.regions.iter().any(|g| &g.color == c), "{name}: stray {c}");
            }
            let covered: usize = seen.values().sum();
            assert!(covered > 20_000, "{name}: only {covered} pixels");
            let centre_y = |prefix: &str| {
                let cols: Vec<&String> = t
                    .regions
                    .iter()
                    .filter(|g| g.node.starts_with(prefix))
                    .map(|g| &g.color)
                    .collect();
                let (mut sy, mut n) = (0.0, 0.0);
                for (i, p) in img.rgba.as_chunks::<4>().0.iter().enumerate() {
                    if p[3] > 0 && cols.contains(&&hex(p)) {
                        sy += (i as u32 / img.width) as f32;
                        n += 1.0;
                    }
                }
                (n > 0.0).then(|| sy / n)
            };
            if let (Some(f), Some(r)) = (centre_y("wheel_f"), centre_y("wheel_r")) {
                assert!(f < r, "{name}: front not at the top");
            }
        }
    }

    #[test]
    fn the_panel_grain_tiles_and_varies() {
        let g = panel_grain();
        let a = |x: u32, y: u32| f32::from(g.rgba[((y * g.width + x) * 4 + 3) as usize]);
        let mean = (0..g.width * g.height)
            .map(|i| a(i % g.width, i / g.width))
            .sum::<f32>()
            / (g.width * g.height) as f32;
        assert!((80.0..180.0).contains(&mean), "mean alpha {mean}");
        // Opposite edges differ about as much as neighbours do, so the tile
        // has no visible seam.
        let seam: f32 = (0..g.height)
            .map(|y| (a(0, y) - a(g.width - 1, y)).abs())
            .sum::<f32>()
            / g.height as f32;
        let inner: f32 = (0..g.height)
            .map(|y| (a(100, y) - a(101, y)).abs())
            .sum::<f32>()
            / g.height as f32;
        assert!(seam < inner * 1.5, "seam {seam} vs neighbours {inner}");
        assert_eq!(encode_png(&g), encode_png(&panel_grain()), "deterministic");
    }

    #[test]
    fn the_logo_keying_keeps_its_cyan() {
        // Full and half-covered cyan, and black, on a 3×1 image.
        let img = Image {
            width: 3,
            height: 1,
            rgba: vec![63, 230, 255, 255, 32, 115, 128, 255, 0, 0, 0, 255],
        };
        let out = import_ui_image(&img, (3, 1), Keying::MaxChannel);
        let px = |i: usize| &out.rgba[i * 4..i * 4 + 4];
        assert_eq!(px(0), &[63, 230, 255, 255]);
        let half = px(1);
        assert!((i32::from(half[3]) - 128).abs() <= 6, "{half:?}");
        assert!(
            (i32::from(half[1]) - 230).abs() <= 3 && half[2] == 255,
            "{half:?}"
        );
        assert_eq!(px(2)[3], 0);
        // Opaque stays opaque.
        let o = import_ui_image(&img, (3, 1), Keying::Opaque);
        assert!(o.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn area_resize_keeps_coverage() {
        // A 1024² half-covered image (left half white) stays half covered at
        // every target size, including non-integer ratios.
        let src: Vec<f32> = (0..1024 * 1024)
            .map(|i| if i % 1024 < 512 { 1.0 } else { 0.0 })
            .collect();
        for d in [256, 128, 96, 64] {
            let out = resize_area(&src, 1024, 1024, d, d);
            let mean: f32 = out.iter().sum::<f32>() / out.len() as f32;
            assert!((mean - 0.5).abs() < 1e-3, "{d}: {mean}");
        }
    }

    /// Art batch 01 round 3 delivers white line art on transparency
    /// (corner RGBA 255,255,255,0); rounds 1 and 2 are white on opaque
    /// black. Coverage is luminance times alpha, so both import alike.
    #[test]
    fn true_alpha_and_black_backgrounds_import_alike() {
        // An 8×8 ring with soft edges, in both delivery formats.
        let level = |x: u32, y: u32| -> u8 {
            let d = ((x as f32 - 3.5).powi(2) + (y as f32 - 3.5).powi(2)).sqrt();
            ((1.0 - ((d - 2.5).abs() - 0.5).clamp(0.0, 1.0)) * 255.0).round() as u8
        };
        let (mut black, mut clear) = (Vec::new(), Vec::new());
        for y in 0..8 {
            for x in 0..8 {
                let v = level(x, y);
                black.extend_from_slice(&[v, v, v, 255]);
                clear.extend_from_slice(&[255, 255, 255, v]);
            }
        }
        let img = |rgba| Image {
            width: 8,
            height: 8,
            rgba,
        };
        let (a, b) = (
            import_icon(&img(black), (4, 4)),
            import_icon(&img(clear), (4, 4)),
        );
        let alpha = |i: &Image| {
            i.rgba
                .iter()
                .skip(3)
                .step_by(4)
                .map(|v| i32::from(*v))
                .collect::<Vec<_>>()
        };
        let (aa, ab) = (alpha(&a), alpha(&b));
        assert!(aa.iter().any(|v| *v > 100), "the ring survives: {aa:?}");
        // The black-background path clips the bottom and top 3 % of
        // luminance; the alpha path does not. Within that, they match.
        for (x, y) in aa.iter().zip(&ab) {
            assert!((x - y).abs() <= 10, "{aa:?} vs {ab:?}");
        }
    }

    #[test]
    fn import_keys_black_and_keeps_the_aspect() {
        // 4×2 white-on-black: the left column white.
        let mut rgba = Vec::new();
        for _y in 0..2 {
            for x in 0..4 {
                let v = if x == 0 { 255 } else { 0 };
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let img = Image {
            width: 4,
            height: 2,
            rgba,
        };
        let out = import_icon(&img, (8, 8));
        // Fitted to 8×4, centred vertically: rows 2..6.
        let a = |x: u32, y: u32| out.rgba[((y * 8 + x) * 4 + 3) as usize];
        assert_eq!((a(0, 2), a(1, 5), a(2, 3), a(0, 0)), (255, 255, 0, 0));
        assert!(
            out.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[..3] == [255, 255, 255] || p[3] == 0)
        );
        let round = decode_png(&encode_png(&out)).expect("decodes");
        assert_eq!(round, out);
    }
}
