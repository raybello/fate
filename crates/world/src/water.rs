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
//! **Edits.** The level is the generator's. Digging a bank or the bed
//! changes the ground but not the level, and the grid covers only the
//! columns the generator gave water.

use std::sync::OnceLock;

use serde::Deserialize;

use crate::voxel::{CHUNK, ChunkCoord, SAMPLES};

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
    /// Every kind, one entry each.
    pub types: Vec<WaterType>,
}

impl WaterParams {
    /// Parses `data/water.ron` text.
    pub fn parse(text: &str) -> Result<Self, String> {
        let p: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        // Every kind needs an entry (one kind today; Mission 2's channels add
        // another).
        let kinds = [WaterKind::River];
        if let Some(k) = kinds
            .iter()
            .find(|k| !p.types.iter().any(|t| t.kind == **k))
        {
            return Err(format!("water.ron: no {k:?} entry"));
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
        vid[idx] = m.positions.len() as u32;
        m.positions.push([i as f32 * h, l - y0, k as f32 * h]);
        m.depth.push(l - grid.bed_mm[idx] as f32 / 1000.0);
        m.flow.push(grid.flow[idx].map(|f| f as f32 / FLOW_SCALE));
        m.kind.push(kind[idx]);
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
mod tests {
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
    }
}
