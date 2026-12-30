//! Production surface nets (FATE-27, spec 06b §6): turns a chunk, plus one
//! row of samples from its positive neighbours, into a seamless [`MeshData`]
//! with gradient normals, a material id per vertex and two-material blend
//! data per triangle.
//!
//! **Seams.** A chunk's mesh reads samples `0..=33` on each axis: its own 33
//! and one more from the neighbours on the positive side ([`MeshInput::gather`]).
//! It places a vertex in every surface cell `0..=32` and emits the quad of
//! every sign-changing sample edge it *owns*: edges whose sample lies at
//! `1..=32` on the two axes across the edge and `0..=31` along it. Each edge
//! of the world is owned by exactly one chunk, and the cells on a shared face
//! are computed from the same samples on both sides, so neighbouring meshes
//! meet vertex for vertex with no cracks.
//!
//! **LOD.** An LOD `k` chunk has cells of `0.5·2ᵏ` m and is meshed the same
//! way. Where a neighbour at the same LOD is missing (it is drawn at another
//! LOD), its samples are extrapolated, and a **skirt** hides the gap: every
//! open edge of the mesh is extended into the ground along the vertex normals
//! by two cells.
//!
//! **Materials.** Each vertex takes the material of its cell's solid corner
//! nearest the surface (its [`MeshData::material_ids`] entry), the same rule
//! as `WorldData::sample`. Each triangle then takes the two most
//! common materials of its vertices; triangles whose vertices disagree get
//! their own vertex copies so [`MeshData::blend`] can carry the pair.

use std::collections::HashSet;

use fate_core::Vec3;

use crate::mesh::MeshData;
use crate::voxel::{CHUNK, ChunkCoord, Material, SAMPLES, dequantise, index};
use crate::world_data::WorldData;

/// Samples per axis in a mesh input: the chunk's 33 plus one neighbour row.
pub const INPUT: usize = SAMPLES + 1;
/// Cells per axis that get vertices.
const CELLS: usize = INPUT - 1;

/// Index into a [`MeshInput`] array.
#[inline]
pub const fn input_index(x: usize, y: usize, z: usize) -> usize {
    x + INPUT * (y + INPUT * z)
}

/// Everything a meshing job needs, owned so it can move to a worker.
#[derive(Clone, Debug)]
pub struct MeshInput {
    /// The chunk.
    pub coord: ChunkCoord,
    /// The mesh input version when gathered; see [`input_version`].
    pub version: u32,
    /// 34³ quantised distances, indexed by [`input_index`].
    pub sdf: Vec<i8>,
    /// 34³ material ids.
    pub mat: Vec<u8>,
    /// Which same-LOD neighbours are not loaded, in the order −x, +x, −y,
    /// +y, −z, +z. Missing positive neighbours were extrapolated; skirts go
    /// on every face with a missing neighbour.
    pub missing: [bool; 6],
    /// The chunk's water grid, if it keeps one (FATE-137).
    pub water: Option<Box<crate::water::WaterGrid>>,
}

impl MeshInput {
    /// Copies chunk `c` and the first sample row of its positive neighbours
    /// at the same LOD. Missing neighbours are extrapolated linearly from the
    /// chunk's last two rows. Returns `None` if `c` is not loaded.
    pub fn gather(world: &WorldData, c: ChunkCoord) -> Option<Self> {
        let chunk = world.chunk(c)?;
        let mut sdf = vec![0i8; INPUT * INPUT * INPUT];
        let mut mat = vec![0u8; INPUT * INPUT * INPUT];
        for z in 0..SAMPLES {
            for y in 0..SAMPLES {
                let src = index(0, y, z);
                let dst = input_index(0, y, z);
                sdf[dst..dst + SAMPLES].copy_from_slice(&chunk.sdf[src..src + SAMPLES]);
                mat[dst..dst + SAMPLES].copy_from_slice(&chunk.mat[src..src + SAMPLES]);
            }
        }
        let nb = |dx: i64, dy: i64, dz: i64| {
            world.chunk(ChunkCoord::at_lod(c.x + dx, c.y + dy, c.z + dz, c.lod))
        };
        let missing = [
            nb(-1, 0, 0).is_none(),
            nb(1, 0, 0).is_none(),
            nb(0, -1, 0).is_none(),
            nb(0, 1, 0).is_none(),
            nb(0, 0, -1).is_none(),
            nb(0, 0, 1).is_none(),
        ];
        // Fill the extra row (index 33 on any axis) in a fixed order. A sample
        // at (x, y, z) with some coordinates equal to 33 lives in the
        // neighbour offset by 1 on those axes, at index 1 there.
        for z in 0..INPUT {
            for y in 0..INPUT {
                for x in 0..INPUT {
                    if x < INPUT - 1 && y < INPUT - 1 && z < INPUT - 1 {
                        continue;
                    }
                    let d = [
                        (x == CHUNK + 1) as i64,
                        (y == CHUNK + 1) as i64,
                        (z == CHUNK + 1) as i64,
                    ];
                    let i = input_index(x, y, z);
                    let (sx, sy, sz) = (
                        x - d[0] as usize * CHUNK,
                        y - d[1] as usize * CHUNK,
                        z - d[2] as usize * CHUNK,
                    );
                    if let Some(n) = nb(d[0], d[1], d[2]) {
                        let j = index(sx, sy, sz);
                        sdf[i] = n.sdf[j];
                        mat[i] = n.mat[j];
                    } else {
                        // Linear extrapolation along the missing axes from
                        // samples already filled (lower indices first).
                        let back = |v: usize, on: bool| if on { v - 1 } else { v };
                        let back2 = |v: usize, on: bool| if on { v - 2 } else { v };
                        let (on_x, on_y, on_z) = (d[0] == 1, d[1] == 1, d[2] == 1);
                        let a = input_index(back(x, on_x), back(y, on_y), back(z, on_z));
                        let b = input_index(back2(x, on_x), back2(y, on_y), back2(z, on_z));
                        let v = 2 * sdf[a] as i32 - sdf[b] as i32;
                        sdf[i] = v.clamp(-127, 127) as i8;
                        mat[i] = mat[a];
                    }
                }
            }
        }
        Some(Self {
            coord: c,
            version: input_version(world, c)?,
            sdf,
            mat,
            missing,
            water: chunk.water.clone(),
        })
    }
}

/// The version of everything chunk `c`'s mesh reads: its own
/// [`crate::Chunk::version`] plus, for each of its seven positive neighbours
/// at the same LOD, that neighbour's version + 1 if it is loaded. Versions
/// only grow, so this grows whenever an input changes; a mesh or collider
/// built from an older value is stale. `None` if `c` is not loaded.
pub fn input_version(world: &WorldData, c: ChunkCoord) -> Option<u32> {
    let mut v = world.chunk(c)?.version;
    for k in 1..8i64 {
        let n = ChunkCoord::at_lod(
            c.x + (k & 1),
            c.y + ((k >> 1) & 1),
            c.z + ((k >> 2) & 1),
            c.lod,
        );
        if let Some(ch) = world.chunk(n) {
            v = v.wrapping_add(ch.version.wrapping_add(1));
        }
    }
    Some(v)
}

/// Meshing switches.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MeshOptions {
    /// Add skirts along open edges (render meshes yes, colliders no).
    pub skirts: bool,
}

impl Default for MeshOptions {
    fn default() -> Self {
        Self { skirts: true }
    }
}

/// Cube corner offsets, bit 0 = x, bit 1 = y, bit 2 = z.
const CORNERS: [[usize; 3]; 8] = [
    [0, 0, 0],
    [1, 0, 0],
    [0, 1, 0],
    [1, 1, 0],
    [0, 0, 1],
    [1, 0, 1],
    [0, 1, 1],
    [1, 1, 1],
];
/// The 12 cube edges as corner pairs.
const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];
const NONE: u32 = u32::MAX;

/// Meshes one chunk. Positions are metres relative to the chunk's minimum
/// corner; place the mesh at the chunk origin.
///
/// Most of a chunk is all solid or all air (FATE-131: a dig remeshes four
/// whole chunks), so each row of samples along x is first packed into a
/// sign mask, bit x set where the sample is solid. A cell straddles the
/// surface only where the four rows around it disagree, and an edge crosses
/// it only where its two samples' bits differ, so only those cells and edges
/// are visited, in the same order as a cell-by-cell walk: the mesh is the
/// same, triangle for triangle.
pub fn surface_nets(input: &MeshInput, opts: MeshOptions) -> MeshData {
    let h = input.coord.voxel();
    let dist = |i: usize| dequantise(input.sdf[i]);
    let mut rows = vec![0u64; INPUT * INPUT];
    for z in 0..INPUT {
        for y in 0..INPUT {
            let base = input_index(0, y, z);
            let mut m = 0u64;
            for (x, &q) in input.sdf[base..base + INPUT].iter().enumerate() {
                if q < 0 {
                    m |= 1 << x;
                }
            }
            rows[y + INPUT * z] = m;
        }
    }
    let row = |y: usize, z: usize| rows[y + INPUT * z];
    let cells_x: u64 = (1u64 << CELLS) - 1;
    let mut cell_vertex = vec![NONE; CELLS * CELLS * CELLS];
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut vmat: Vec<u8> = Vec::new();

    for z in 0..CELLS {
        for y in 0..CELLS {
            let r = [row(y, z), row(y + 1, z), row(y, z + 1), row(y + 1, z + 1)];
            let any = r[0] | r[1] | r[2] | r[3];
            let all = r[0] & r[1] & r[2] & r[3];
            // A cell at x uses samples x and x + 1 of each row: mixed when
            // some are solid and some are not.
            let mut mixed = (any | any >> 1) & !(all & all >> 1) & cells_x;
            while mixed != 0 {
                let x = mixed.trailing_zeros() as usize;
                mixed &= mixed - 1;
                let base = input_index(x, y, z);
                let mut neg = 0u8;
                for (k, c) in CORNERS.iter().enumerate() {
                    if input.sdf[base + c[0] + INPUT * (c[1] + INPUT * c[2])] < 0 {
                        neg |= 1 << k;
                    }
                }
                if neg == 0 || neg == 0xff {
                    continue;
                }
                let mut d = [0f32; 8];
                for (k, c) in CORNERS.iter().enumerate() {
                    d[k] = dist(base + c[0] + INPUT * (c[1] + INPUT * c[2]));
                }
                let (mut sum, mut count) = (Vec3::ZERO, 0.0f32);
                for (a, b) in EDGES {
                    if (neg >> a & 1) == (neg >> b & 1) {
                        continue;
                    }
                    let t = d[a] / (d[a] - d[b]);
                    let pa = Vec3::new(
                        CORNERS[a][0] as f32,
                        CORNERS[a][1] as f32,
                        CORNERS[a][2] as f32,
                    );
                    let pb = Vec3::new(
                        CORNERS[b][0] as f32,
                        CORNERS[b][1] as f32,
                        CORNERS[b][2] as f32,
                    );
                    sum += pa + (pb - pa) * t;
                    count += 1.0;
                }
                let f = sum / count;
                // Gradient of the trilinear interpolant at f.
                let (fx, fy, fz) = (f.x, f.y, f.z);
                let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
                let gx = lerp(
                    lerp(d[1] - d[0], d[3] - d[2], fy),
                    lerp(d[5] - d[4], d[7] - d[6], fy),
                    fz,
                );
                let gy = lerp(
                    lerp(d[2] - d[0], d[3] - d[1], fx),
                    lerp(d[6] - d[4], d[7] - d[5], fx),
                    fz,
                );
                let gz = lerp(
                    lerp(d[4] - d[0], d[5] - d[1], fx),
                    lerp(d[6] - d[2], d[7] - d[3], fx),
                    fy,
                );
                let n = Vec3::new(gx, gy, gz).try_normalize().unwrap_or(Vec3::Y);
                // Material: the solid corner nearest the surface (the same
                // rule as `WorldData::sample`), ties to the nearer corner.
                let mut best = (i8::MIN, -1.0f32, 0u8);
                for (k, c) in CORNERS.iter().enumerate() {
                    if neg >> k & 1 == 0 {
                        continue;
                    }
                    let i = base + c[0] + INPUT * (c[1] + INPUT * c[2]);
                    let w = (if c[0] == 1 { fx } else { 1.0 - fx })
                        * (if c[1] == 1 { fy } else { 1.0 - fy })
                        * (if c[2] == 1 { fz } else { 1.0 - fz });
                    let q = input.sdf[i];
                    // Extrapolated samples past a missing neighbour can be
                    // solid with no material; skip them.
                    if input.mat[i] != Material::Air as u8
                        && (q > best.0 || (q == best.0 && w > best.1))
                    {
                        best = (q, w, input.mat[i]);
                    }
                }
                let best = if best.2 == Material::Air as u8 {
                    Material::Dirt as u8
                } else {
                    best.2
                };
                cell_vertex[x + CELLS * (y + CELLS * z)] = positions.len() as u32;
                positions.push(((Vec3::new(x as f32, y as f32, z as f32) + f) * h).to_array());
                normals.push(n.to_array());
                vmat.push(best);
            }
        }
    }

    // Quads for owned edges.
    let mut tris: Vec<[u32; 3]> = Vec::new();
    let cell = |c: [usize; 3]| cell_vertex[c[0] + CELLS * (c[1] + CELLS * c[2])];
    for z in 0..INPUT - 1 {
        for y in 0..INPUT - 1 {
            // Edges from (x, y, z) that change sign, along x, y and z.
            let here = row(y, z);
            let edges = (here ^ here >> 1) | (here ^ row(y + 1, z)) | (here ^ row(y, z + 1));
            let mut todo = edges & ((1u64 << (INPUT - 1)) - 1);
            while todo != 0 {
                let x = todo.trailing_zeros() as usize;
                todo &= todo - 1;
                let p = [x, y, z];
                let inside = input.sdf[input_index(x, y, z)] < 0;
                for axis in 0..3 {
                    let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
                    if p[axis] > CHUNK - 1 || p[b] == 0 || p[c] == 0 {
                        continue;
                    }
                    let mut q = p;
                    q[axis] += 1;
                    if (input.sdf[input_index(q[0], q[1], q[2])] < 0) == inside {
                        continue;
                    }
                    let shift = |db: usize, dc: usize| {
                        let mut r = p;
                        r[b] -= db;
                        r[c] -= dc;
                        cell(r)
                    };
                    let (v0, v1, v2, v3) = (shift(1, 1), shift(0, 1), shift(0, 0), shift(1, 0));
                    if [v0, v1, v2, v3].contains(&NONE) {
                        continue;
                    }
                    if inside {
                        tris.push([v0, v1, v2]);
                        tris.push([v0, v2, v3]);
                    } else {
                        tris.push([v0, v2, v1]);
                        tris.push([v0, v3, v2]);
                    }
                }
            }
        }
    }

    if opts.skirts {
        add_skirts(
            &mut positions,
            &mut normals,
            &mut vmat,
            &mut tris,
            h,
            input.missing,
        );
    }
    split_materials(positions, normals, vmat, tris)
}

/// Closes the gaps to neighbours drawn at another LOD (or not loaded).
///
/// An open edge is a directed edge whose reverse no triangle uses. Each open
/// edge lying on a face whose neighbour is `missing` is extended by a strip
/// down to a copy of its vertices moved two cells into the ground (against the
/// normal) and one cell outward across that face. The outward step matters:
/// the coarser chunk's surface starts up to a cell inside its own face, so a
/// vertical curtain alone would leave a gap seen from above.
fn add_skirts(
    positions: &mut Vec<[f32; 3]>,
    normals: &mut Vec<[f32; 3]>,
    vmat: &mut Vec<u8>,
    tris: &mut Vec<[u32; 3]>,
    h: f32,
    missing: [bool; 6],
) {
    if !missing.contains(&true) {
        return;
    }
    // Per vertex: a bit per face (2·axis + side) whose border cell it is in,
    // limited to missing faces.
    let faces = |p: [f32; 3]| {
        let mut f = 0u8;
        for k in 0..3 {
            if p[k] < h && missing[2 * k] {
                f |= 1 << (2 * k);
            }
            if p[k] >= CHUNK as f32 * h && missing[2 * k + 1] {
                f |= 1 << (2 * k + 1);
            }
        }
        f
    };
    let mut dropped = vec![NONE; positions.len()];
    let mut lower =
        |v: u32, positions: &mut Vec<[f32; 3]>, normals: &mut Vec<[f32; 3]>, vmat: &mut Vec<u8>| {
            if dropped[v as usize] == NONE {
                let p = Vec3::from(positions[v as usize]);
                let n = Vec3::from(normals[v as usize]);
                let f = faces(positions[v as usize]);
                let mut out = Vec3::ZERO;
                for k in 0..3 {
                    if f >> (2 * k) & 1 == 1 {
                        out[k] -= h;
                    }
                    if f >> (2 * k + 1) & 1 == 1 {
                        out[k] += h;
                    }
                }
                dropped[v as usize] = positions.len() as u32;
                positions.push((p - n * (2.0 * h) + out).to_array());
                normals.push(n.to_array());
                vmat.push(vmat[v as usize]);
            }
            dropped[v as usize]
        };
    // Only triangles with two vertices on a missing face can have an open
    // edge there, and any triangle sharing that edge has the same two
    // vertices, so the edge set needs only them (FATE-131: hashing every
    // edge was most of a dig's remesh, for chunks whose surface never
    // reaches the missing face).
    let on_face: Vec<u8> = positions.iter().map(|p| faces(*p)).collect();
    let candidates: Vec<usize> = (0..tris.len())
        .filter(|&i| {
            tris[i]
                .iter()
                .filter(|&&v| on_face[v as usize] != 0)
                .count()
                >= 2
        })
        .collect();
    let edges: HashSet<(u32, u32)> = candidates
        .iter()
        .flat_map(|&i| {
            let t = tris[i];
            [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
        })
        .collect();
    for i in candidates {
        let t = tris[i];
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if edges.contains(&(b, a)) || on_face[a as usize] & on_face[b as usize] == 0 {
                continue;
            }
            let a2 = lower(a, positions, normals, vmat);
            let b2 = lower(b, positions, normals, vmat);
            // The triangle runs a→b; the skirt continues it past the edge
            // with the same facing.
            tris.push([b, a, a2]);
            tris.push([b, a2, b2]);
        }
    }
}

/// Builds the final mesh: shared vertices for single-material triangles,
/// private copies with blend weights for mixed ones.
fn split_materials(
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    vmat: Vec<u8>,
    tris: Vec<[u32; 3]>,
) -> MeshData {
    let mut m = MeshData {
        uvs: positions
            .iter()
            .map(|p| [p[0] * 0.25, p[2] * 0.25])
            .collect(),
        blend: Some(vmat.iter().map(|&a| [a, a, 0, 0]).collect()),
        material_ids: Some(vmat.clone()),
        positions,
        normals,
        indices: Vec::with_capacity(tris.len() * 3),
        lods: Vec::new(),
    };
    for t in tris {
        let ms = t.map(|v| vmat[v as usize]);
        if ms[0] == ms[1] && ms[1] == ms[2] {
            m.indices.extend_from_slice(&t);
            continue;
        }
        // The pair: the most common material, then the next.
        let a = if ms[0] == ms[1] || ms[0] == ms[2] {
            ms[0]
        } else if ms[1] == ms[2] {
            ms[1]
        } else {
            ms[0].min(ms[1]).min(ms[2])
        };
        let b = ms.iter().copied().filter(|&x| x != a).min().unwrap_or(a);
        for (k, &v) in t.iter().enumerate() {
            let i = m.positions.len() as u32;
            let w = if ms[k] == b { 255 } else { 0 };
            m.positions.push(m.positions[v as usize]);
            m.normals.push(m.normals[v as usize]);
            m.uvs.push(m.uvs[v as usize]);
            if let Some(ids) = m.material_ids.as_mut() {
                ids.push(ms[k]);
            }
            if let Some(bl) = m.blend.as_mut() {
                bl.push([a, b, w, 0]);
            }
            m.indices.push(i);
        }
    }
    m
}

/// The material a vertex of `m` shows, for debug views: `a` or `b` of its
/// blend entry, whichever weighs more.
pub fn shown_material(m: &MeshData, v: usize) -> Material {
    match m.blend.as_ref().map(|b| b[v]) {
        Some([a, b, w, _]) => Material::from_id(if w >= 128 { b } else { a }),
        None => Material::Air,
    }
}

/// The mesher before FATE-131's row masks, cell by cell: the reference
/// the masked [`surface_nets`] must match exactly.
#[cfg(test)]
fn surface_nets_reference(input: &MeshInput, opts: MeshOptions) -> MeshData {
    let h = input.coord.voxel();
    let dist: Vec<f32> = input.sdf.iter().map(|&q| dequantise(q)).collect();
    let mut cell_vertex = vec![NONE; CELLS * CELLS * CELLS];
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut vmat: Vec<u8> = Vec::new();

    for z in 0..CELLS {
        for y in 0..CELLS {
            for x in 0..CELLS {
                let base = input_index(x, y, z);
                let mut neg = 0u8;
                for (k, c) in CORNERS.iter().enumerate() {
                    if input.sdf[base + c[0] + INPUT * (c[1] + INPUT * c[2])] < 0 {
                        neg |= 1 << k;
                    }
                }
                if neg == 0 || neg == 0xff {
                    continue;
                }
                let mut d = [0f32; 8];
                for (k, c) in CORNERS.iter().enumerate() {
                    d[k] = dist[base + c[0] + INPUT * (c[1] + INPUT * c[2])];
                }
                let (mut sum, mut count) = (Vec3::ZERO, 0.0f32);
                for (a, b) in EDGES {
                    if (neg >> a & 1) == (neg >> b & 1) {
                        continue;
                    }
                    let t = d[a] / (d[a] - d[b]);
                    let pa = Vec3::new(
                        CORNERS[a][0] as f32,
                        CORNERS[a][1] as f32,
                        CORNERS[a][2] as f32,
                    );
                    let pb = Vec3::new(
                        CORNERS[b][0] as f32,
                        CORNERS[b][1] as f32,
                        CORNERS[b][2] as f32,
                    );
                    sum += pa + (pb - pa) * t;
                    count += 1.0;
                }
                let f = sum / count;
                // Gradient of the trilinear interpolant at f.
                let (fx, fy, fz) = (f.x, f.y, f.z);
                let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
                let gx = lerp(
                    lerp(d[1] - d[0], d[3] - d[2], fy),
                    lerp(d[5] - d[4], d[7] - d[6], fy),
                    fz,
                );
                let gy = lerp(
                    lerp(d[2] - d[0], d[3] - d[1], fx),
                    lerp(d[6] - d[4], d[7] - d[5], fx),
                    fz,
                );
                let gz = lerp(
                    lerp(d[4] - d[0], d[5] - d[1], fx),
                    lerp(d[6] - d[2], d[7] - d[3], fx),
                    fy,
                );
                let n = Vec3::new(gx, gy, gz).try_normalize().unwrap_or(Vec3::Y);
                // Material: the solid corner nearest the surface (the same
                // rule as `WorldData::sample`), ties to the nearer corner.
                let mut best = (i8::MIN, -1.0f32, 0u8);
                for (k, c) in CORNERS.iter().enumerate() {
                    if neg >> k & 1 == 0 {
                        continue;
                    }
                    let i = base + c[0] + INPUT * (c[1] + INPUT * c[2]);
                    let w = (if c[0] == 1 { fx } else { 1.0 - fx })
                        * (if c[1] == 1 { fy } else { 1.0 - fy })
                        * (if c[2] == 1 { fz } else { 1.0 - fz });
                    let q = input.sdf[i];
                    // Extrapolated samples past a missing neighbour can be
                    // solid with no material; skip them.
                    if input.mat[i] != Material::Air as u8
                        && (q > best.0 || (q == best.0 && w > best.1))
                    {
                        best = (q, w, input.mat[i]);
                    }
                }
                let best = if best.2 == Material::Air as u8 {
                    Material::Dirt as u8
                } else {
                    best.2
                };
                cell_vertex[x + CELLS * (y + CELLS * z)] = positions.len() as u32;
                positions.push(((Vec3::new(x as f32, y as f32, z as f32) + f) * h).to_array());
                normals.push(n.to_array());
                vmat.push(best);
            }
        }
    }

    // Quads for owned edges.
    let mut tris: Vec<[u32; 3]> = Vec::new();
    let cell = |c: [usize; 3]| cell_vertex[c[0] + CELLS * (c[1] + CELLS * c[2])];
    for z in 0..INPUT - 1 {
        for y in 0..INPUT - 1 {
            for x in 0..INPUT - 1 {
                let p = [x, y, z];
                let inside = input.sdf[input_index(x, y, z)] < 0;
                for axis in 0..3 {
                    let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
                    if p[axis] > CHUNK - 1 || p[b] == 0 || p[c] == 0 {
                        continue;
                    }
                    let mut q = p;
                    q[axis] += 1;
                    if (input.sdf[input_index(q[0], q[1], q[2])] < 0) == inside {
                        continue;
                    }
                    let shift = |db: usize, dc: usize| {
                        let mut r = p;
                        r[b] -= db;
                        r[c] -= dc;
                        cell(r)
                    };
                    let (v0, v1, v2, v3) = (shift(1, 1), shift(0, 1), shift(0, 0), shift(1, 0));
                    if [v0, v1, v2, v3].contains(&NONE) {
                        continue;
                    }
                    if inside {
                        tris.push([v0, v1, v2]);
                        tris.push([v0, v2, v3]);
                    } else {
                        tris.push([v0, v2, v1]);
                        tris.push([v0, v3, v2]);
                    }
                }
            }
        }
    }

    if opts.skirts {
        add_skirts_reference(
            &mut positions,
            &mut normals,
            &mut vmat,
            &mut tris,
            h,
            input.missing,
        );
    }
    split_materials(positions, normals, vmat, tris)
}

/// [`add_skirts`] before FATE-131 hashed only the border triangles: the
/// reference it must match.
#[cfg(test)]
///
/// An open edge is a directed edge whose reverse no triangle uses. Each open
/// edge lying on a face whose neighbour is `missing` is extended by a strip
/// down to a copy of its vertices moved two cells into the ground (against the
/// normal) and one cell outward across that face. The outward step matters:
/// the coarser chunk's surface starts up to a cell inside its own face, so a
/// vertical curtain alone would leave a gap seen from above.
fn add_skirts_reference(
    positions: &mut Vec<[f32; 3]>,
    normals: &mut Vec<[f32; 3]>,
    vmat: &mut Vec<u8>,
    tris: &mut Vec<[u32; 3]>,
    h: f32,
    missing: [bool; 6],
) {
    if !missing.contains(&true) {
        return;
    }
    let edges: HashSet<(u32, u32)> = tris
        .iter()
        .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
        .collect();
    // Per vertex: a bit per face (2·axis + side) whose border cell it is in,
    // limited to missing faces.
    let faces = |p: [f32; 3]| {
        let mut f = 0u8;
        for k in 0..3 {
            if p[k] < h && missing[2 * k] {
                f |= 1 << (2 * k);
            }
            if p[k] >= CHUNK as f32 * h && missing[2 * k + 1] {
                f |= 1 << (2 * k + 1);
            }
        }
        f
    };
    let mut dropped = vec![NONE; positions.len()];
    let mut lower =
        |v: u32, positions: &mut Vec<[f32; 3]>, normals: &mut Vec<[f32; 3]>, vmat: &mut Vec<u8>| {
            if dropped[v as usize] == NONE {
                let p = Vec3::from(positions[v as usize]);
                let n = Vec3::from(normals[v as usize]);
                let f = faces(positions[v as usize]);
                let mut out = Vec3::ZERO;
                for k in 0..3 {
                    if f >> (2 * k) & 1 == 1 {
                        out[k] -= h;
                    }
                    if f >> (2 * k + 1) & 1 == 1 {
                        out[k] += h;
                    }
                }
                dropped[v as usize] = positions.len() as u32;
                positions.push((p - n * (2.0 * h) + out).to_array());
                normals.push(n.to_array());
                vmat.push(vmat[v as usize]);
            }
            dropped[v as usize]
        };
    let n_tris = tris.len();
    for i in 0..n_tris {
        let t = tris[i];
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if edges.contains(&(b, a))
                || faces(positions[a as usize]) & faces(positions[b as usize]) == 0
            {
                continue;
            }
            let a2 = lower(a, positions, normals, vmat);
            let b2 = lower(b, positions, normals, vmat);
            // The triangle runs a→b; the skirt continues it past the edge
            // with the same facing.
            tris.push([b, a, a2]);
            tris.push([b, a2, b2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{Edit, EditOp};
    use crate::source::{FlatSource, TestTerrain};
    use crate::voxel::I64Vec3;
    use fate_core::WorldPos;
    use std::collections::HashMap;

    fn world(seed: u64) -> WorldData {
        WorldData::new(seed, Box::new(TestTerrain::new(seed)))
    }

    /// Mesh of chunk `c`, with positions in world metres (near the origin).
    fn mesh_world(w: &WorldData, c: ChunkCoord, opts: MeshOptions) -> MeshData {
        let mut m = surface_nets(&MeshInput::gather(w, c).expect("loaded"), opts);
        let o = (c.min_lod0().as_vec3()) * 16.0;
        for p in &mut m.positions {
            *p = (Vec3::from(*p) + o).to_array();
        }
        m
    }

    fn key(p: [f32; 3]) -> (i64, i64, i64) {
        let q = |v: f32| (v * 1000.0).round() as i64;
        (q(p[0]), q(p[1]), q(p[2]))
    }

    #[test]
    fn neighbouring_chunks_are_watertight() {
        let mut w = world(4);
        // A 3 × 2 × 3 block straddling the surface, with a dig across the
        // middle borders so the seam crosses edited geometry too.
        for z in 0..3 {
            for y in -1..1 {
                for x in 0..3 {
                    w.load(ChunkCoord::new(x, y, z));
                }
            }
        }
        let centre = WorldPos::new(I64Vec3::ZERO, Vec3::new(16.0, 0.0, 16.0));
        w.apply(&Edit::sphere(
            centre,
            4.0,
            EditOp::Remove,
            crate::Material::Air,
        ));
        let no_skirt = MeshOptions { skirts: false };
        // Weld every mesh of the inner chunks (x, z in 0..2) by position and
        // count directed edges; every edge strictly inside the union must
        // have its reverse.
        type Key = (i64, i64, i64);
        let mut edges: HashMap<(Key, Key), u32> = HashMap::new();
        let mut tris = 0;
        for z in 0..2 {
            for y in -1..1 {
                for x in 0..2 {
                    let m = mesh_world(&w, ChunkCoord::new(x, y, z), no_skirt);
                    tris += m.triangle_count();
                    for t in m.indices.chunks(3) {
                        let k = |i: u32| key(m.positions[i as usize]);
                        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                            *edges.entry((k(a), k(b))).or_default() += 1;
                        }
                    }
                }
            }
        }
        assert!(tris > 2000, "{tris}");
        // The union covers x, z in [0, 32]; its own outer border (the first
        // and last cells) and the y faces of the block may stay open.
        let interior = |p: (i64, i64, i64)| {
            p.0 > 600 && p.0 < 32_000 && p.2 > 600 && p.2 < 32_000 && p.1 > -15_500 && p.1 < 15_500
        };
        // Edges whose reverse is not found by grid key: the same vertex
        // computed from two chunk origins can differ by ~1e-6 m and land on
        // either side of a grid line, so pair the leftovers by distance.
        let unmatched: Vec<_> = edges
            .keys()
            .filter(|(a, b)| interior(*a) && interior(*b) && !edges.contains_key(&(*b, *a)))
            .copied()
            .collect();
        let close = |p: (i64, i64, i64), q: (i64, i64, i64)| {
            (p.0 - q.0).abs() <= 1 && (p.1 - q.1).abs() <= 1 && (p.2 - q.2).abs() <= 1
        };
        let open: Vec<_> = unmatched
            .iter()
            .filter(|(a, b)| !edges.keys().any(|(c, d)| close(*c, *b) && close(*d, *a)))
            .collect();
        assert!(open.is_empty(), "open edges inside the union: {open:?}");
    }

    #[test]
    fn border_vertices_match_exactly_on_both_sides() {
        let mut w = world(9);
        let (a, b) = (ChunkCoord::new(0, 0, 0), ChunkCoord::new(1, 0, 0));
        w.load(a);
        w.load(b);
        w.load(ChunkCoord::new(0, -1, 0));
        w.load(ChunkCoord::new(1, -1, 0));
        let ma = mesh_world(&w, a, MeshOptions { skirts: false });
        let mb = mesh_world(&w, b, MeshOptions { skirts: false });
        // Vertices of a's last cell column (x in [16, 16.5)) are b's first.
        let pick = |m: &MeshData| {
            // z < 15.5: the last z cells read extrapolated samples (no +z
            // neighbour is loaded), which each side extrapolates alone.
            let mut v: Vec<_> = m
                .positions
                .iter()
                .filter(|p| p[0] >= 16.0 && p[0] < 16.5 && p[2] < 15.5)
                .map(|p| key(*p))
                .collect();
            v.sort();
            v.dedup();
            v
        };
        let (va, vb) = (pick(&ma), pick(&mb));
        assert!(va.len() > 20);
        assert_eq!(va, vb);
    }

    /// Möller–Trumbore, both faces.
    fn ray_hits(o: Vec3, d: Vec3, m: &MeshData) -> bool {
        m.indices.chunks(3).any(|t| {
            let p = |i: u32| Vec3::from(m.positions[i as usize]);
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let (e1, e2) = (b - a, c - a);
            let h = d.cross(e2);
            let det = e1.dot(h);
            if det.abs() < 1e-9 {
                return false;
            }
            let s = o - a;
            let u = s.dot(h) / det;
            let q = s.cross(e1);
            let v = d.dot(q) / det;
            let t = e2.dot(q) / det;
            (0.0..=1.0).contains(&u) && v >= 0.0 && u + v <= 1.0 && t > 0.0
        })
    }

    #[test]
    fn skirts_close_lod_seams() {
        // LOD 0 chunks at x in [0, 32] and an LOD 1 chunk at x in [32, 64]:
        // the LOD 0 chunk at x = 16..32 has no LOD 0 neighbour at +x.
        let mut w = WorldData::new(1, Box::new(TestTerrain::new(11)));
        let fine = [ChunkCoord::new(1, 0, 0), ChunkCoord::new(1, -1, 0)];
        let coarse = [
            ChunkCoord::at_lod(1, 0, 0, 1),
            ChunkCoord::at_lod(1, -1, 0, 1),
        ];
        for c in fine.iter().chain(&coarse) {
            w.load(*c);
        }
        let rays = |opts: MeshOptions| {
            let meshes: Vec<MeshData> = fine
                .iter()
                .chain(&coarse)
                .map(|c| mesh_world(&w, *c, opts))
                .collect();
            let mut missed = 0;
            for i in 0..40 {
                for j in 0..24 {
                    let o = Vec3::new(30.0 + i as f32 * 0.1, 60.0, 1.0 + j as f32 * 0.6);
                    if !meshes.iter().any(|m| ray_hits(o, Vec3::NEG_Y, m)) {
                        missed += 1;
                    }
                }
            }
            missed
        };
        assert_eq!(
            rays(MeshOptions { skirts: true }),
            0,
            "rays through the seam with skirts"
        );
        // And the test can fail: without skirts some rays fall through.
        assert!(
            rays(MeshOptions { skirts: false }) > 0,
            "expected a gap without skirts"
        );
    }

    #[test]
    fn blend_pairs_are_constant_per_triangle_and_normals_point_up() {
        let mut w = world(2);
        let c = ChunkCoord::new(0, 0, 2); // the road crosses z = 40
        w.load(c);
        w.load(ChunkCoord::new(0, -1, 2));
        let m = surface_nets(
            &MeshInput::gather(&w, c).unwrap(),
            MeshOptions { skirts: false },
        );
        let blend = m.blend.as_ref().unwrap();
        let mut mixed = 0;
        for t in m.indices.chunks(3) {
            let (a, b) = (blend[t[0] as usize], blend[t[1] as usize]);
            let c2 = blend[t[2] as usize];
            assert_eq!((a[0], a[1]), (b[0], b[1]));
            assert_eq!((a[0], a[1]), (c2[0], c2[1]));
            if a[0] != a[1] {
                mixed += 1;
            }
        }
        assert!(mixed > 0, "the road edge should blend");
        let up = m.normals.iter().filter(|n| n[1] > 0.5).count();
        assert!(
            up * 10 > m.normals.len() * 9,
            "mostly upward normals on hills"
        );
        assert_eq!(m.material_ids.as_ref().unwrap().len(), m.vertex_count());
    }

    #[test]
    fn typical_chunks_stay_under_8k_triangles() {
        let mut w = world(5);
        let mut worst = 0;
        for z in -3..3 {
            for x in -3..3 {
                for y in -1..1 {
                    w.load(ChunkCoord::new(x, y, z));
                }
            }
        }
        for z in -2..2 {
            for x in -2..2 {
                for y in -1..1 {
                    let m = surface_nets(
                        &MeshInput::gather(&w, ChunkCoord::new(x, y, z)).unwrap(),
                        MeshOptions::default(),
                    );
                    worst = worst.max(m.triangle_count());
                }
            }
        }
        assert!(
            worst > 1000 && worst < 8000,
            "worst chunk {worst} triangles"
        );
    }

    #[test]
    fn missing_neighbours_extrapolate_a_plane_exactly() {
        let mut w = WorldData::new(
            1,
            Box::new(FlatSource {
                height: 5.3,
                material: crate::Material::Dirt,
            }),
        );
        let c = ChunkCoord::new(0, 0, 0);
        w.load(c);
        let input = MeshInput::gather(&w, c).unwrap();
        assert_eq!(input.missing, [true; 6]);
        let with = {
            let mut w2 = WorldData::new(
                1,
                Box::new(FlatSource {
                    height: 5.3,
                    material: crate::Material::Dirt,
                }),
            );
            for z in 0..2 {
                for y in 0..2 {
                    for x in 0..2 {
                        w2.load(ChunkCoord::new(x, y, z));
                    }
                }
            }
            MeshInput::gather(&w2, c).unwrap()
        };
        assert_eq!(
            &with.missing[1..6]
                .iter()
                .step_by(2)
                .copied()
                .collect::<Vec<_>>(),
            &[false, false, false]
        );
        // A plane is linear, so extrapolation matches the real neighbours.
        assert_eq!(input.sdf, with.sdf);
    }

    #[test]
    fn the_row_masked_mesher_matches_the_cell_by_cell_one() {
        // Test terrain (hills), flat ground, a cave-like hollow and fresh
        // digs, at LOD 0 and coarser, with skirts on and off.
        let mut w = world(3);
        let mut chunks = Vec::new();
        for z in -2..2 {
            for x in -2..2 {
                for y in -1..2 {
                    let c = ChunkCoord::new(x, y, z);
                    w.load(c);
                    chunks.push(c);
                }
            }
        }
        for k in 0..12 {
            let p = WorldPos::new(
                I64Vec3::ZERO,
                fate_core::Vec3::new(
                    k as f32 * 2.7 - 14.0,
                    (k % 5) as f32 * 3.0 - 4.0,
                    (k % 3) as f32 * 4.0 - 4.0,
                ),
            );
            w.apply(&Edit::sphere(
                p,
                1.0 + (k % 3) as f32,
                EditOp::Remove,
                Material::Air,
            ));
        }
        let mut checked = 0;
        for c in &chunks {
            let Some(input) = MeshInput::gather(&w, *c) else {
                continue;
            };
            for skirts in [false, true] {
                let opts = MeshOptions { skirts };
                let (a, b) = (
                    surface_nets(&input, opts),
                    surface_nets_reference(&input, opts),
                );
                assert_eq!(a.positions, b.positions, "{c:?}");
                assert_eq!(a.indices, b.indices, "{c:?}");
                assert_eq!(a.normals, b.normals, "{c:?}");
                checked += 1;
            }
        }
        assert!(checked > 40, "{checked}");
    }
}
