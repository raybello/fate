//! A debug view of loaded terrain for the clients' `terrain.*` scenes
//! (FATE-26): every LOD 0 chunk meshed with the Phase 0 naive surface nets
//! ([`crate::surface_nets`]) and split into one mesh per material, so the
//! current renderer can colour it without terrain shaders.
//!
//! This is a stand-in. The naive mesher leaves a crack along every chunk's
//! negative faces; FATE-27's mesher replaces it with seamless, blended output.

use std::collections::BTreeMap;

use fate_core::{IVec3, Vec3};

use crate::mesh::MeshData;
use crate::sdf::ChunkSamples;
use crate::surface_nets::surface_nets;
use crate::voxel::{CHUNK, Chunk, ChunkCoord, Material, dequantise, index};
use crate::world_data::WorldData;

/// The material under a point at `local` metres inside chunk `c`: that of
/// the solid sample nearest the surface among the eight around it.
fn material_at(chunk: &Chunk, c: ChunkCoord, local: Vec3) -> Material {
    let g = (local / c.voxel())
        .floor()
        .clamp(Vec3::ZERO, Vec3::splat(CHUNK as f32 - 1.0));
    let (x, y, z) = (g.x as usize, g.y as usize, g.z as usize);
    let mut best = (i8::MIN, 0u8);
    for k in 0..8 {
        let i = index(x + (k & 1), y + ((k >> 1) & 1), z + ((k >> 2) & 1));
        if chunk.sdf[i] < 0 && chunk.sdf[i] > best.0 {
            best = (chunk.sdf[i], chunk.mat[i]);
        }
    }
    Material::from_id(best.1)
}

/// One mesh per material over every loaded LOD 0 chunk, positions relative
/// to LOD 0 chunk `origin`.
pub fn lod0_meshes(world: &WorldData, origin: IVec3) -> Vec<(Material, MeshData)> {
    let mut out: BTreeMap<Material, MeshData> = BTreeMap::new();
    for (c, chunk) in world.chunks().filter(|(c, _)| c.lod == 0) {
        if chunk.is_uniform() {
            continue;
        }
        let rel = c.xyz() - origin.as_i64vec3();
        let samples = ChunkSamples {
            coord: rel.as_ivec3(),
            values: chunk
                .sdf
                .iter()
                .map(|&q| dequantise(q) * c.voxel())
                .collect(),
        };
        let m = surface_nets(&samples);
        let base = samples.origin();
        for t in m.indices.as_chunks::<3>().0 {
            let p = |i: u32| Vec3::from(m.positions[i as usize]);
            let n = |i: u32| Vec3::from(m.normals[i as usize]);
            let centre = (p(t[0]) + p(t[1]) + p(t[2])) / 3.0;
            let normal = (n(t[0]) + n(t[1]) + n(t[2])).normalize_or_zero();
            let mat = material_at(chunk, *c, centre - base - normal * 0.1);
            let dst = out.entry(mat).or_default();
            for &i in t {
                let k = dst.positions.len() as u32;
                dst.positions.push(m.positions[i as usize]);
                dst.normals.push(m.normals[i as usize]);
                dst.uvs.push(m.uvs[i as usize]);
                dst.indices.push(k);
            }
        }
    }
    out.into_iter().collect()
}
