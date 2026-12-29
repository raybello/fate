//! Water (FATE-137): where it stands, and the grid the renderer draws.
//!
//! Render only. The generator gives each river column a water level
//! ([`crate::worldgen::Column::water`]); a chunk keeps the levels of its
//! columns on a coarse grid ([`WaterGrid`], every [`WATER_STEP`] samples), and
//! the mesh job turns that into a [`WaterMesh`] beside the terrain mesh. No
//! sim system reads it, so it moves no golden replay.
//!
//! **Which chunk.** A chunk column holds several layers, and its water
//! surface can cross from one into the next along a sloped bank. Every
//! layer of the column works out the same layer for it — the one holding
//! the lowest river bed among its water columns — and only that layer
//! keeps the grid. That layer always holds a surface, so it is always
//! meshed, and the water is drawn once.
//!
//! **Edits.** A river's level is the generator's. Digging a bank or the
//! bed changes the ground but not the level, and the river's grid covers
//! only the columns the generator gave water.
//!
//! **Channels** (Mission 2, [`ChannelWater`]). A dug channel holds water
//! once its source runs: the mesh queue adds it to the grid of each chunk
//! it crosses when it gathers that chunk ([`channel_grid`]), from the
//! terrain as edited, so it follows the digging and a reloaded save.

use std::sync::OnceLock;

use serde::Deserialize;

use fate_core::{Vec2, Vec3, WorldPos};

use crate::voxel::{CHUNK, ChunkCoord, SAMPLES};
use crate::world_data::{WorldData, sample_index};

/// Water sample spacing, in chunk samples: 1 m at LOD 0, 2 m at LOD 1.
pub const WATER_STEP: usize = 2;
/// Water samples along a chunk edge.
pub const WATER_N: usize = (SAMPLES - 1) / WATER_STEP + 1;

/// `data/water.ron`.
pub const WATER_RON: &str = include_str!("../../../data/water.ron");

/// A kind of water, each with its own look.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[repr(u8)]
pub enum WaterKind {
    /// A river, its ford included (the ford is just its shallow part).
    River = 0,
    /// A dug channel with its source running (Mission 2's water channel).
    Channel = 1,
}

/// The wave sum (GPU Gems 1, chapter 1).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
pub struct WaveParams {
    /// First octave's amplitude, m.
    pub amplitude_m: f32,
    /// First octave's wavelength, m.
    pub wavelength_m: f32,
    /// Phase speed, m/s.
    pub speed_mps: f32,
    /// Octaves in the normal (fragment shader).
    pub octaves: u32,
    /// Octaves in the displacement (vertex shader).
    pub vertex_octaves: u32,
    /// Wavelength divisor per octave.
    pub lacunarity: f32,
    /// Amplitude factor per octave.
    pub persistence: f32,
    /// Direction turn per octave, radians.
    pub angle_step_rad: f32,
    /// Downstream drift of the pattern, m/s.
    pub flow_mps: f32,
}

/// One kind of water.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct WaterType {
    /// Which kind.
    pub kind: WaterKind,
    /// Waves.
    pub waves: WaveParams,
    /// Colour of shallow water (linear RGB).
    pub shallow: (f32, f32, f32),
    /// Colour of deep water (linear RGB).
    pub deep: (f32, f32, f32),
    /// Depth over which shallow fades to deep, m.
    pub absorb_m: f32,
    /// How much of each colour (linear RGB) gets through 1 m of this water.
    /// The bed seen through depth `d` is multiplied by `transmit_1m ^ d`:
    /// red goes first, so shallow water tints the bed (FATE-137 PR 3).
    pub transmit_1m: (f32, f32, f32),
    /// Foam shows where the water is shallower than this, m.
    pub foam_depth_m: f32,
    /// GGX roughness of the surface.
    pub roughness: f32,
}

/// `data/water.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct WaterParams {
    /// File version.
    pub version: u32,
    /// A column has water only where it is at least this deep, m.
    pub min_depth_m: f32,
    /// The surface stands this far below the uncut ground, m.
    pub freeboard_m: f32,
    /// Channel water ([`ChannelWater`]).
    pub channel: ChannelFill,
    /// Every kind, one entry each.
    pub types: Vec<WaterType>,
}

/// How a dug channel fills (`data/water.ron` `channel`).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
pub struct ChannelFill {
    /// The surface stands this share of the dug depth above the bed, 0 to 1.
    pub fill: f32,
    /// A cross-section holds water once its centre is dug this deep, m.
    pub min_dug_m: f32,
    /// Columns this far past the channel's half width can hold water too
    /// (the bucket cuts wider than the plan), m.
    pub bank_m: f32,
}

impl WaterParams {
    /// Parses `data/water.ron` text.
    pub fn parse(text: &str) -> Result<Self, String> {
        let p: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        // Every kind needs an entry.
        let kinds = [WaterKind::River, WaterKind::Channel];
        if let Some(k) = kinds
            .iter()
            .find(|k| !p.types.iter().any(|t| t.kind == **k))
        {
            return Err(format!("water.ron: no {k:?} entry"));
        }
        let c = p.channel;
        if !(0.0..=1.0).contains(&c.fill) || c.min_dug_m <= 0.0 || c.bank_m < 0.0 {
            return Err(
                "water.ron: channel needs fill in 0..=1, min_dug_m > 0, bank_m >= 0".into(),
            );
        }
        Ok(p)
    }

    /// The compiled-in `data/water.ron`.
    pub fn builtin() -> &'static Self {
        static P: OnceLock<WaterParams> = OnceLock::new();
        P.get_or_init(|| Self::parse(WATER_RON).expect("data/water.ron parses"))
    }

    /// The entry for `kind`.
    pub fn get(&self, kind: WaterKind) -> &WaterType {
        self.types
            .iter()
            .find(|t| t.kind == kind)
            .expect("every kind has an entry (checked on parse)")
    }
}

/// The water of one column: its surface and kind.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ColumnWater {
    /// Surface height, m.
    pub level: f32,
    /// What kind of water.
    pub kind: WaterKind,
}

/// No water at this sample.
pub const NO_WATER: i32 = i32::MIN;

/// A chunk's water on a [`WATER_N`]² grid, in millimetres (so a chunk stays
/// `Eq`). Sample `(i, k)` is chunk sample `(i * WATER_STEP, k * WATER_STEP)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaterGrid {
    /// Water surface height, mm, or [`NO_WATER`].
    pub level_mm: [i32; WATER_N * WATER_N],
    /// Ground height under it, mm (set at every sample).
    pub bed_mm: [i32; WATER_N * WATER_N],
    /// [`WaterKind`] as `u8`.
    pub kind: [u8; WATER_N * WATER_N],
    /// Downhill along the uncut ground, slope × [`FLOW_SCALE`]. From the
    /// generator's columns on both sides of each sample, so neighbouring
    /// chunks agree on their shared edge.
    pub flow: [[i32; 2]; WATER_N * WATER_N],
}

/// The grid's flow units per unit of slope.
pub const FLOW_SCALE: f32 = 1e5;

/// Metres to the grid's millimetres.
pub fn mm(m: f32) -> i32 {
    (m * 1000.0).round() as i32
}

impl WaterGrid {
    /// The grid for chunk `c` from its columns: `col(i, k)` gives the bed
    /// height, the water and the downhill slope of chunk sample column
    /// `(i, k)`, for `i` and `k` in `0..SAMPLES`. `None` unless `c` is the
    /// layer its chunk column's water belongs to (see the module docs) and
    /// some column has water.
    pub fn build(
        c: ChunkCoord,
        mut col: impl FnMut(usize, usize) -> (f32, Option<ColumnWater>, [f32; 2]),
    ) -> Option<Box<Self>> {
        let mut g = Box::new(Self {
            level_mm: [NO_WATER; WATER_N * WATER_N],
            bed_mm: [0; WATER_N * WATER_N],
            kind: [0; WATER_N * WATER_N],
            flow: [[0; 2]; WATER_N * WATER_N],
        });
        let mut lowest = f32::MAX;
        for k in 0..WATER_N {
            for i in 0..WATER_N {
                let (bed, water, flow) = col(i * WATER_STEP, k * WATER_STEP);
                let n = k * WATER_N + i;
                g.bed_mm[n] = mm(bed);
                g.flow[n] = flow.map(|f| (f * FLOW_SCALE).round() as i32);
                if let Some(w) = water {
                    g.level_mm[n] = mm(w.level);
                    g.kind[n] = w.kind as u8;
                    lowest = lowest.min(bed);
                }
            }
        }
        if lowest == f32::MAX {
            return None;
        }
        let layer = libm::floorf(lowest / (CHUNK as f32 * c.voxel())) as i64;
        (layer == c.y).then_some(g)
    }

    /// True if any sample has water.
    pub fn any(&self) -> bool {
        self.level_mm.iter().any(|&l| l != NO_WATER)
    }
}

/// A dug channel whose source runs (FATE-137, Mission 2): render only.
///
/// Its water stands flat across the channel, at [`ChannelFill::fill`] of
/// the depth dug at the centre line above the centre's bed, and follows
/// the centre line between samples. A cross-section dug less than
/// [`ChannelFill::min_dug_m`] stays dry.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelWater {
    /// The centre line, absolute m, each sample on the untouched ground.
    pub samples: Vec<Vec3>,
    /// Half the planned width, m.
    pub half_width_m: f32,
    /// The planned depth, m: the bed is looked for down to this and a metre
    /// more below the untouched ground.
    pub depth_m: f32,
}

impl ChannelWater {
    /// How far from the centre line a column can hold water, m.
    fn reach(&self) -> f32 {
        self.half_width_m + WaterParams::builtin().channel.bank_m
    }

    /// Whether chunk `c`'s columns (with one water sample of margin) come
    /// within reach of the centre line.
    pub fn touches(&self, c: ChunkCoord) -> bool {
        let lo = c.min_lod0().as_vec3() * fate_core::CHUNK_SIZE;
        let pad = self.reach() + WATER_STEP as f32 * c.voxel();
        let (min, max) = (
            Vec2::new(lo.x, lo.z) - pad,
            Vec2::new(lo.x, lo.z) + c.size() + pad,
        );
        self.samples.windows(2).any(|w| {
            let (a, b) = (Vec2::new(w[0].x, w[0].z), Vec2::new(w[1].x, w[1].z));
            a.min(b).cmple(max).all() && a.max(b).cmpge(min).all()
        })
    }
}

/// Bisection steps for a bed: about 1 mm over the 2.5 m searched.
const BED_STEPS: u32 = 12;

/// The ground under column `(x, z)` between `lo` (ground) and `hi` (air),
/// from the terrain as edited, or `None` if `lo` is not ground there (dug
/// deeper than searched, or not loaded, which reads as air).
fn bed_at(world: &WorldData, x: f32, z: f32, mut lo: f32, mut hi: f32) -> Option<f32> {
    let air = |y: f32| {
        world
            .sample(WorldPos::new(
                fate_core::math::I64Vec3::ZERO,
                Vec3::new(x, y, z),
            ))
            .0
            > 0.0
    };
    if air(lo) {
        return None;
    }
    if !air(hi) {
        return Some(hi);
    }
    for _ in 0..BED_STEPS {
        let mid = 0.5 * (lo + hi);
        if air(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some(0.5 * (lo + hi))
}

/// The water `channels` give chunk `c`, from the terrain as edited in
/// `world`: `None` unless `c` is the layer that keeps it (as for a river,
/// see the module docs) and some column has water.
pub fn channel_grid(
    world: &WorldData,
    c: ChunkCoord,
    channels: &[ChannelWater],
) -> Option<Box<WaterGrid>> {
    let near: Vec<&ChannelWater> = channels
        .iter()
        .filter(|ch| ch.samples.len() >= 2 && ch.touches(c))
        .collect();
    if near.is_empty() {
        return None;
    }
    let p = WaterParams::builtin();
    let fill = p.channel;
    // Each channel's centre beds, found as they are needed.
    let mut centre: Vec<Vec<Option<Option<f32>>>> =
        near.iter().map(|ch| vec![None; ch.samples.len()]).collect();
    let mut centre_bed = |n: usize, i: usize| -> Option<f32> {
        *centre[n][i].get_or_insert_with(|| {
            let ch = near[n];
            let s = ch.samples[i];
            bed_at(world, s.x, s.z, s.y - ch.depth_m - 1.0, s.y + 0.5)
        })
    };
    let h = c.voxel();
    WaterGrid::build(c, |i, k| {
        let g = sample_index(c, i, 0, k);
        let at = Vec2::new(g.x as f32 * h, g.z as f32 * h);
        // The nearest point of any channel's centre line.
        let mut best: Option<(f32, usize, usize, f32)> = None;
        for (n, ch) in near.iter().enumerate() {
            for (j, w) in ch.samples.windows(2).enumerate() {
                let (a, b) = (Vec2::new(w[0].x, w[0].z), Vec2::new(w[1].x, w[1].z));
                let ab = b - a;
                let t = ((at - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
                let d = at.distance(a + ab * t);
                if best.is_none_or(|(bd, ..)| d < bd) {
                    best = Some((d, n, j, t));
                }
            }
        }
        let Some((d, n, j, t)) = best else {
            return (0.0, None, [0.0; 2]);
        };
        let ch = near[n];
        let (sa, sb) = (ch.samples[j], ch.samples[j + 1]);
        let ground = sa.y + (sb.y - sa.y) * t;
        let pad = WATER_STEP as f32 * h;
        if d > ch.reach() + pad {
            // Far from every channel: dry, its bed never read.
            return (ground, None, [0.0; 2]);
        }
        let bed = bed_at(world, at.x, at.y, ground - ch.depth_m - 1.0, ground + 0.5);
        let level_of = |bed_c: Option<f32>, s: Vec3| {
            let bed_c = bed_c?;
            let dug = s.y - bed_c;
            (dug >= fill.min_dug_m).then_some(bed_c + fill.fill * dug)
        };
        let la = level_of(centre_bed(n, j), sa);
        let lb = level_of(centre_bed(n, j + 1), sb);
        // A dug sample next to an undug one (a bucket's pit) fills its own
        // half of the segment.
        let (la, lb) = match (la, lb) {
            (Some(a), Some(b)) => (Some(a), Some(b)),
            (Some(a), None) if t <= 0.5 => (Some(a), Some(a)),
            (None, Some(b)) if t >= 0.5 => (Some(b), Some(b)),
            _ => (None, None),
        };
        let (Some(bed), Some(la), Some(lb)) = (bed, la, lb) else {
            return (bed.unwrap_or(ground), None, [0.0; 2]);
        };
        let level = la + (lb - la) * t;
        // Downhill along the centre line, as the river's flow.
        let ab = Vec2::new(sb.x - sa.x, sb.z - sa.z);
        let len = ab.length().max(1e-6);
        let flow = ab / len * ((la - lb) / len);
        let water = (d <= ch.reach() && level - bed >= p.min_depth_m).then_some(ColumnWater {
            level,
            kind: WaterKind::Channel,
        });
        (bed, water, flow.to_array())
    })
}

/// `over`'s water added to `base`'s where `base` is dry.
pub fn merge(base: Option<Box<WaterGrid>>, over: Option<Box<WaterGrid>>) -> Option<Box<WaterGrid>> {
    match (base, over) {
        (Some(mut b), Some(o)) => {
            for n in 0..WATER_N * WATER_N {
                if b.level_mm[n] == NO_WATER && o.level_mm[n] != NO_WATER {
                    b.level_mm[n] = o.level_mm[n];
                    b.bed_mm[n] = o.bed_mm[n];
                    b.kind[n] = o.kind[n];
                    b.flow[n] = o.flow[n];
                }
            }
            Some(b)
        }
        (b, o) => b.or(o),
    }
}

/// The water surface of one chunk, relative to its minimum corner.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WaterMesh {
    /// Vertex positions, m.
    pub positions: Vec<[f32; 3]>,
    /// Water depth at each vertex: surface minus bed, m. Negative on the
    /// bank just past the waterline (the shader fades the edge there).
    pub depth: Vec<f32>,
    /// Downstream direction scaled by the surface slope (m per m).
    pub flow: Vec<[f32; 2]>,
    /// [`WaterKind`] as `u8`.
    pub kind: Vec<u8>,
    /// How steeply the bed falls away under each vertex, m per m. Foam
    /// gathers where it is steep and the water shallow: the edges of the
    /// ford and the banks.
    pub slope: Vec<f32>,
    /// Triangles.
    pub indices: Vec<u32>,
}

/// The surface of `grid` in chunk `c`. Samples next to water but dry take
/// the mean level of their wet neighbours, so the surface reaches past the
/// waterline and the bank hides its edge; quads with no wet corner are
/// left out.
pub fn mesh(grid: &WaterGrid, c: ChunkCoord) -> Option<WaterMesh> {
    let n = WATER_N;
    let wet = |i: usize, k: usize| grid.level_mm[k * n + i] != NO_WATER;
    let mut level = [f32::NAN; WATER_N * WATER_N];
    let mut kind = [0u8; WATER_N * WATER_N];
    for k in 0..n {
        for i in 0..n {
            let idx = k * n + i;
            if wet(i, k) {
                level[idx] = grid.level_mm[idx] as f32 / 1000.0;
                kind[idx] = grid.kind[idx];
                continue;
            }
            let (mut sum, mut count, mut kd) = (0.0, 0, 0u8);
            for dk in -1i64..=1 {
                for di in -1i64..=1 {
                    let (ii, kk) = (i as i64 + di, k as i64 + dk);
                    if (0..n as i64).contains(&ii) && (0..n as i64).contains(&kk) {
                        let j = kk as usize * n + ii as usize;
                        if grid.level_mm[j] != NO_WATER {
                            sum += grid.level_mm[j] as f32 / 1000.0;
                            count += 1;
                            kd = grid.kind[j];
                        }
                    }
                }
            }
            if count > 0 {
                level[idx] = sum / count as f32;
                kind[idx] = kd;
            }
        }
    }
    let h = c.voxel() * WATER_STEP as f32;
    let y0 = c.y as f32 * CHUNK as f32 * c.voxel();
    let mut m = WaterMesh::default();
    let mut vid = [u32::MAX; WATER_N * WATER_N];
    let mut vertex = |i: usize, k: usize, m: &mut WaterMesh| -> u32 {
        let idx = k * n + i;
        if vid[idx] != u32::MAX {
            return vid[idx];
        }
        let l = level[idx];
        let bed = |ii: usize, kk: usize| grid.bed_mm[kk * n + ii] as f32 / 1000.0;
        let (il, ir) = (i.saturating_sub(1), (i + 1).min(n - 1));
        let (kl, kr) = (k.saturating_sub(1), (k + 1).min(n - 1));
        let sx = (bed(ir, k) - bed(il, k)) / (h * (ir - il) as f32);
        let sz = (bed(i, kr) - bed(i, kl)) / (h * (kr - kl) as f32);
        vid[idx] = m.positions.len() as u32;
        m.positions.push([i as f32 * h, l - y0, k as f32 * h]);
        m.depth.push(l - grid.bed_mm[idx] as f32 / 1000.0);
        m.flow.push(grid.flow[idx].map(|f| f as f32 / FLOW_SCALE));
        m.kind.push(kind[idx]);
        m.slope.push((sx * sx + sz * sz).sqrt());
        vid[idx]
    };
    for k in 0..n - 1 {
        for i in 0..n - 1 {
            let corners = [(i, k), (i + 1, k), (i + 1, k + 1), (i, k + 1)];
            if corners.iter().any(|&(a, b)| level[b * n + a].is_nan())
                || !corners.iter().any(|&(a, b)| wet(a, b))
            {
                continue;
            }
            let v = corners.map(|(a, b)| vertex(a, b, &mut m));
            m.indices
                .extend_from_slice(&[v[0], v[2], v[1], v[0], v[3], v[2]]);
        }
    }
    (!m.indices.is_empty()).then_some(m)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_water_file_parses_with_every_kind() {
        let p = WaterParams::builtin();
        assert_eq!(p.version, 1);
        assert!(p.freeboard_m > 0.0 && p.freeboard_m < 0.5);
        for t in &p.types {
            let w = t.waves;
            assert!(
                w.vertex_octaves <= w.octaves && w.octaves <= 8,
                "{:?}",
                t.kind
            );
            assert!(w.persistence < 1.0 && w.lacunarity > 1.0, "{:?}", t.kind);
        }
    }

    /// A flat channel: water in the middle columns, dry banks.
    fn channel(c: ChunkCoord) -> Option<Box<WaterGrid>> {
        WaterGrid::build(c, |i, _| {
            let wet = (10..=22).contains(&i);
            let bed = if wet { -2.0 } else { -0.2 };
            (
                bed,
                wet.then_some(ColumnWater {
                    level: -0.75,
                    kind: WaterKind::River,
                }),
                [0.0, 0.001],
            )
        })
    }

    #[test]
    fn only_the_layer_of_the_lowest_bed_keeps_the_grid() {
        // Bed at −2 m: LOD 0 layers are 16 m, so layer −1 keeps it.
        assert!(channel(ChunkCoord::at_lod(0, -1, 0, 0)).is_some());
        assert!(channel(ChunkCoord::at_lod(0, 0, 0, 0)).is_none());
        assert!(channel(ChunkCoord::at_lod(0, -2, 0, 0)).is_none());
    }

    #[test]
    fn the_mesh_is_flat_reaches_past_the_waterline_and_runs_edge_to_edge() {
        let c = ChunkCoord::at_lod(0, -1, 0, 0);
        let g = channel(c).unwrap();
        let m = mesh(&g, c).unwrap();
        // Level −0.75 m in layer −1 (y0 = −16 m).
        assert!(m.positions.iter().all(|p| (p[1] - 15.25).abs() < 1e-3));
        // Wet columns 10..=22 are water samples 5..=11; the mesh spans one
        // sample more on each side (the filled bank).
        let xs: Vec<f32> = m.positions.iter().map(|p| p[0]).collect();
        let (lo, hi) = (
            xs.iter().copied().fold(f32::MAX, f32::min),
            xs.iter().copied().fold(f32::MIN, f32::max),
        );
        assert_eq!((lo, hi), (4.0, 12.0));
        // Along z the river crosses the whole chunk, so it meets the next.
        let zs: Vec<f32> = m.positions.iter().map(|p| p[2]).collect();
        assert_eq!(zs.iter().copied().fold(f32::MIN, f32::max), 16.0);
        // Deep in the middle, negative past the waterline.
        assert!(m.depth.iter().any(|&d| (d - 1.25).abs() < 1e-3));
        assert!(m.depth.iter().any(|&d| d < 0.0));
        assert_eq!(m.indices.len() % 3, 0);
        // The bed is flat mid-channel and falls away steeply at the banks.
        assert_eq!(m.slope.len(), m.positions.len());
        assert!(m.slope.iter().any(|&s| s < 1e-3));
        assert!(m.slope.iter().any(|&s| s > 0.5));
    }

    /// A flat world 2 m high with a ditch dug along z at x = 8, `dug` m deep
    /// for z in 0..=`len`.
    pub(crate) fn ditch(dug: f32, len: i32) -> WorldData {
        use crate::source::LayeredFlatSource;
        use crate::{Edit, EditOp, Material};
        let mut w = WorldData::new(
            3,
            Box::new(LayeredFlatSource {
                height: 2.0,
                top: Material::Dirt,
                top_depth: 0.5,
                below: Material::Rock,
            }),
        );
        for x in -1..=1 {
            for y in -1..=0 {
                for z in -1..=2 {
                    w.load(ChunkCoord::new(x, y, z));
                }
            }
        }
        for k in 0..=len * 2 {
            if dug <= 0.0 {
                break;
            }
            let z = k as f32 * 0.5;
            let mut e = Edit::sphere(
                WorldPos::new(fate_core::math::I64Vec3::ZERO, Vec3::new(8.0, 2.0, z)),
                1.0,
                EditOp::Remove,
                Material::Air,
            );
            e.brush = crate::Brush::Box;
            e.size = Vec3::new(0.6, dug, 0.5);
            w.apply(&e);
        }
        w
    }

    pub(crate) fn plan(len: f32) -> ChannelWater {
        ChannelWater {
            samples: (0..=len as i32)
                .map(|z| Vec3::new(8.0, 2.0, z as f32))
                .collect(),
            half_width_m: 0.6,
            depth_m: 1.0,
        }
    }

    #[test]
    fn a_dug_channel_fills_to_its_share_of_the_dug_depth() {
        let w = ditch(1.0, 30);
        let c = ChunkCoord::new(0, 0, 0);
        let g = channel_grid(&w, c, &[plan(30.0)]).expect("water");
        let fill = WaterParams::builtin().channel.fill;
        // Bed at 1 m (2 m ground, dug 1 m): the surface at 1 + fill.
        let want = mm(1.0 + fill * 1.0);
        let wet: Vec<usize> = (0..WATER_N * WATER_N)
            .filter(|&n| g.level_mm[n] != NO_WATER)
            .collect();
        assert!(!wet.is_empty());
        for &n in &wet {
            assert!(
                (g.level_mm[n] - want).abs() <= 20,
                "{} vs {want}",
                g.level_mm[n]
            );
            assert_eq!(g.kind[n], WaterKind::Channel as u8);
            // Only the ditch's columns, x = 8 m within its half width.
            let x = (n % WATER_N) as f32 * WATER_STEP as f32 * c.voxel();
            assert!((x - 8.0).abs() <= 1.0, "{x}");
        }
        // Flat: no flow.
        assert!(wet.iter().all(|&n| g.flow[n] == [0, 0]));
        // The chunk below and the chunks off the channel keep nothing.
        assert!(channel_grid(&w, ChunkCoord::new(0, -1, 0), &[plan(30.0)]).is_none());
        assert!(channel_grid(&w, ChunkCoord::new(-1, 0, 0), &[plan(30.0)]).is_none());
    }

    #[test]
    fn an_undug_or_shallow_channel_stays_dry() {
        let c = ChunkCoord::new(0, 0, 0);
        // Not dug.
        let w = ditch(0.0, 0);
        assert!(channel_grid(&w, c, &[plan(30.0)]).is_none());
        // Dug 0.2 m, under min_dug_m.
        let w = ditch(0.2, 30);
        assert!(WaterParams::builtin().channel.min_dug_m > 0.2);
        assert!(channel_grid(&w, c, &[plan(30.0)]).is_none());
        // Dug only the first 6 m: water only there.
        let w = ditch(1.0, 6);
        let g = channel_grid(&w, c, &[plan(30.0)]).expect("water");
        for (n, &l) in g.level_mm.iter().enumerate() {
            if l != NO_WATER {
                let z = (n / WATER_N) as f32 * WATER_STEP as f32 * c.voxel();
                assert!(z <= 7.0, "{z}");
            }
        }
    }

    #[test]
    fn channel_water_merges_where_the_river_is_dry() {
        let c = ChunkCoord::at_lod(0, -1, 0, 0);
        let river = channel(c);
        let mut over = channel(c).unwrap();
        over.level_mm = [NO_WATER; WATER_N * WATER_N];
        over.level_mm[0] = 123;
        over.kind[0] = WaterKind::Channel as u8;
        over.level_mm[5 + WATER_N] = 456;
        let m = merge(river.clone(), Some(over)).unwrap();
        assert_eq!(m.level_mm[0], 123);
        assert_eq!(m.kind[0], WaterKind::Channel as u8);
        // The river's own wet sample stays the river's.
        assert_eq!(
            m.level_mm[5 + WATER_N],
            river.as_ref().unwrap().level_mm[5 + WATER_N]
        );
        assert!(merge(None, None).is_none());
    }
}
